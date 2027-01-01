// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Real-time safe Per-Deck DJ Strip (`PerDeckDjStrip`), off-RT pre-allocated stereo
//! ping-pong `EchoOutBuffer` (`<= 40 KiB`), and multi-channel stereo normalization
//! (`DownmixToStereoIfMulti`) ensuring every deck enters the mixer at 2ch stereo @ `out_sr`.

use std::num::NonZero;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

use crate::audio::biquad::{one_pole_coeff, Lr4Crossover3Band, ResonantSweepFilter};

/// Hard ceiling on echo-out delay time (`420 ms` -> `20,160` mono `i16` samples at 48 kHz
/// = `~39.4 KiB` heap, strictly pre-allocated off the real-time audio callback thread).
pub const MAX_ECHO_DELAY_SECS: f32 = 0.42;

/// Maximum ring-out tail duration after outgoing dry input finishes (`3.5 s`).
pub const MAX_ECHO_TAIL_SECS: f32 = 3.5;

/// Linear peak threshold (`-60 dB`) below which an echo tail is considered finished.
const ECHO_SILENCE_THRESHOLD: f32 = 0.001;

/// Q14 fixed-point scale (`±2.0` full-scale headroom, ~90 dB SNR) so quiet tracks boosted up
/// to +6 dB by LUFS `static_gain` + resonant SVF stay clean inside the echo feedback ring.
const Q14_SCALE: f32 = 16_383.5;
const Q14_INV: f32 = 1.0 / 16_383.5;

/// Off-RT pre-allocated mono-bus Q14 ping-pong echo delay buffer (`<= 40 KiB` @ 48 kHz).
///
/// Allocated strictly off the real-time audio callback thread ONLY for transitions with
/// `lut.out_echo_active == true`, transferred in via `DeckCmd`, and transferred out via
/// the off-RT reclaimer channel so `Iterator::next()` performs **zero** heap allocations
/// and **zero** `free()` calls.
pub struct EchoOutBuffer {
    ring: Vec<i16>,
    write_pos: usize,
    delay_l: usize,
    delay_r: usize,
    feedback: f32,
    lp_state: f32,
    hp_prev_x: f32,
    hp_prev_y: f32,
    lp_alpha: f32,
    hp_r: f32,
    tail_peak: f32,
    tail_peak_decay: f32,
    tail_frames_elapsed: u32,
    max_tail_frames: u32,
    /// Frames elapsed since the last sample above threshold was written into `ring`.
    /// Whenever `frames_since_loud_write <= delay_l`, at least one audible repeat is still
    /// queued inside the ring awaiting playback even if `tail_peak` has decayed between repeats.
    frames_since_loud_write: u32,
    has_energy: bool,
}

impl EchoOutBuffer {
    /// Pre-allocates the Q15 delay ring off the RT thread for `sample_rate` and `delay_secs`.
    pub fn preallocate(sample_rate: u32, delay_secs: f32, feedback: f32) -> Box<Self> {
        let sr = sample_rate.clamp(8_000, 192_000);
        // Cap effective ring storage to <= 20,480 i16 samples (~40 KiB) even at 96/192 kHz.
        let max_frames = ((sr as f32 * MAX_ECHO_DELAY_SECS).round() as usize).clamp(1024, 20_480);
        let req_frames = ((sr as f32 * delay_secs.clamp(0.10, MAX_ECHO_DELAY_SECS)).round()
            as usize)
            .clamp(512, max_frames.saturating_sub(1).max(512));
        let len = (req_frames + 1).min(max_frames);
        let delay_l = req_frames.clamp(1, len - 1);
        let delay_r = ((delay_l * 3) / 4).clamp(1, len - 1);

        let sr_f = f64::from(sr);
        let lp_alpha = one_pole_coeff(1.0 / (2.0 * std::f64::consts::PI * 3_200.0), sr_f) as f32;
        let hp_r = (1.0 - (2.0 * std::f64::consts::PI * 140.0 / sr_f)).clamp(0.90, 0.999) as f32;
        let tail_peak_decay = (-1.0 / (0.08 * sr_f)).exp() as f32;
        let max_tail_frames = (MAX_ECHO_TAIL_SECS * sr as f32).round() as u32;

        Box::new(Self {
            ring: vec![0i16; len],
            write_pos: 0,
            delay_l,
            delay_r,
            feedback: feedback.clamp(0.0, 0.72),
            lp_state: 0.0,
            hp_prev_x: 0.0,
            hp_prev_y: 0.0,
            lp_alpha,
            hp_r,
            tail_peak: 0.0,
            tail_peak_decay,
            tail_frames_elapsed: 0,
            max_tail_frames,
            frames_since_loud_write: u32::MAX,
            has_energy: false,
        })
    }

    #[cfg(test)]
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.ring.len() * std::mem::size_of::<i16>()
    }

    /// Clears buffer state cleanly (called on Stop/Seek/Manual Next if reused).
    pub fn clear(&mut self) {
        self.ring.fill(0);
        self.write_pos = 0;
        self.lp_state = 0.0;
        self.hp_prev_x = 0.0;
        self.hp_prev_y = 0.0;
        self.tail_peak = 0.0;
        self.tail_frames_elapsed = 0;
        self.frames_since_loud_write = u32::MAX;
        self.has_energy = false;
    }

    /// Processes one stereo frame into the dub-echo delay line, returning wet `(echo_l, echo_r)`.
    ///
    /// When `input_active` is `false` (outgoing dry track finished / past `t = 1.0`), stops
    /// feeding new dry audio while letting the damped stereo ping-pong tail ring out naturally.
    #[inline]
    pub fn process_stereo(
        &mut self,
        in_l: f32,
        in_r: f32,
        send: f32,
        input_active: bool,
    ) -> (f32, f32) {
        let len = self.ring.len();
        if len < 2 {
            return (0.0, 0.0);
        }
        let rd_l = if self.write_pos >= self.delay_l {
            self.write_pos - self.delay_l
        } else {
            self.write_pos + len - self.delay_l
        };
        let rd_r = if self.write_pos >= self.delay_r {
            self.write_pos - self.delay_r
        } else {
            self.write_pos + len - self.delay_r
        };
        let wet_l = f32::from(self.ring[rd_l]) * Q14_INV;
        let wet_r = f32::from(self.ring[rd_r]) * Q14_INV;

        let dry_mono = if input_active && send > 0.001 {
            0.5 * (in_l + in_r) * send.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Warm club tape path: 140 Hz HPF -> ±2.0 headroom soft saturator -> 3.2 kHz LPF.
        // Placing tape saturation BEFORE the 3.2 kHz LPF naturally rolls off any odd harmonics
        // generated on +6 dB LUFS-boosted tracks so echo repeats stay silky and buzz-free.
        let fb_in = dry_mono + wet_l * self.feedback;
        let hp = self.hp_r * (self.hp_prev_y + fb_in - self.hp_prev_x);
        self.hp_prev_x = fb_in;
        self.hp_prev_y = if hp.abs() < 1e-18 { 0.0 } else { hp };

        let u = (self.hp_prev_y * 0.5).clamp(-3.0, 3.0);
        let u2 = u * u;
        let sat = 2.0 * (u * (27.0 + u2) / (27.0 + 9.0 * u2)) * 0.99;

        self.lp_state += (sat - self.lp_state) * self.lp_alpha;
        if self.lp_state.abs() < 1e-18 {
            self.lp_state = 0.0;
        }

        let stored = (self.lp_state.clamp(-1.999, 1.999) * Q14_SCALE).round() as i16;
        self.ring[self.write_pos] = stored;
        self.write_pos += 1;
        if self.write_pos >= len {
            self.write_pos = 0;
        }

        let stored_abs = f32::from(stored).abs() * Q14_INV;
        let peak = wet_l.abs().max(wet_r.abs());
        self.tail_peak = peak.max(self.tail_peak * self.tail_peak_decay);
        if stored_abs >= ECHO_SILENCE_THRESHOLD * 0.5 || peak >= ECHO_SILENCE_THRESHOLD {
            self.frames_since_loud_write = 0;
        } else {
            self.frames_since_loud_write = self.frames_since_loud_write.saturating_add(1);
        }
        if dry_mono.abs() > ECHO_SILENCE_THRESHOLD
            || stored_abs > ECHO_SILENCE_THRESHOLD
            || peak > ECHO_SILENCE_THRESHOLD
        {
            self.has_energy = true;
        }
        if !input_active {
            self.tail_frames_elapsed = self.tail_frames_elapsed.saturating_add(1);
        }

        // Normalized opposite-channel width blend (`sum = 0.94 <= 1.0`) preserves wide stereo
        // ping-pong spaciousness without overloading the dual-deck summer.
        (wet_l * 0.72 + wet_r * 0.22, wet_r * 0.72 + wet_l * 0.22)
    }

    #[inline]
    pub fn is_tail_active(&self) -> bool {
        self.has_energy
            && self.tail_frames_elapsed < self.max_tail_frames
            && (self.frames_since_loud_write <= self.delay_l as u32
                || self.tail_peak >= ECHO_SILENCE_THRESHOLD)
    }
}

/// Instantaneous per-deck DSP targets for a single stereo frame.
#[derive(Debug, Clone, Copy)]
pub struct DeckStripControl {
    pub volume: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub filter_knob: f32,
    pub echo_send: f32,
    pub eq_active: bool,
    pub filter_active: bool,
    pub static_gain: f32,
}

impl Default for DeckStripControl {
    fn default() -> Self {
        Self {
            volume: 1.0,
            low: 1.0,
            mid: 1.0,
            high: 1.0,
            filter_knob: 0.0,
            echo_send: 0.0,
            eq_active: false,
            filter_active: false,
            static_gain: 1.0,
        }
    }
}

/// Real-time zero-allocation Per-Deck DJ Strip (3-band LR4 isolator, resonant HPF/LPF
/// sweep, smoothed gain, and optional off-RT pre-allocated `EchoOutBuffer`).
pub struct PerDeckDjStrip {
    eq: Lr4Crossover3Band,
    filter: ResonantSweepFilter,
    echo: Option<Box<EchoOutBuffer>>,
    cur_vol: f32,
    vol_alpha: f32,
    /// Short ~4 ms wet/dry crossfade (`0.0..=1.0`) when `eq_active` toggles so the LR4
    /// all-pass phase shift never introduces an entry/exit click, while preserving bit-exact
    /// dry bypass once `eq_wet == 0.0`.
    eq_wet: f32,
    eq_wet_step: f32,
}

impl PerDeckDjStrip {
    pub fn new(sample_rate: u32, initial_vol: f32) -> Self {
        let sr = sample_rate.max(8_000);
        let vol_alpha = one_pole_coeff(0.004, f64::from(sr)) as f32;
        let eq_wet_step = (1.0 / (0.004 * sr as f32)).clamp(1e-4, 0.05);
        Self {
            eq: Lr4Crossover3Band::new(
                sr,
                Lr4Crossover3Band::DEFAULT_LOW_MID_HZ,
                Lr4Crossover3Band::DEFAULT_MID_HIGH_HZ,
            ),
            filter: ResonantSweepFilter::new(sr),
            echo: None,
            cur_vol: initial_vol.clamp(0.0, 2.5),
            vol_alpha,
            eq_wet: 0.0,
            eq_wet_step,
        }
    }

    pub fn attach_echo(&mut self, echo: Option<Box<EchoOutBuffer>>) -> Option<Box<EchoOutBuffer>> {
        std::mem::replace(&mut self.echo, echo)
    }

    pub fn take_echo(&mut self) -> Option<Box<EchoOutBuffer>> {
        self.echo.take()
    }

    pub fn reset(&mut self, initial_vol: f32) {
        self.eq.reset();
        self.eq_wet = 0.0;
        self.filter.reset();
        if let Some(ref mut e) = self.echo {
            e.clear();
        }
        self.cur_vol = initial_vol.clamp(0.0, 2.5);
    }

    #[inline]
    pub fn echo_tail_active(&self) -> bool {
        self.echo.as_ref().is_some_and(|e| e.is_tail_active())
    }

    /// Processes a guaranteed-stereo frame through EQ -> Filter -> Volume + Echo-Out.
    ///
    /// Bit-exact passthrough (0 filter math) when `eq_active == false`, `filter_active == false`,
    /// `echo.is_none()`, and `volume * static_gain == 1.0`.
    #[inline]
    pub fn process_stereo(
        &mut self,
        in_l: f32,
        in_r: f32,
        ctrl: &DeckStripControl,
        input_active: bool,
    ) -> (f32, f32) {
        let target_vol = if input_active {
            (ctrl.volume * ctrl.static_gain).clamp(0.0, 2.5)
        } else {
            0.0
        };
        let vol_diff = (target_vol - self.cur_vol).abs();
        if vol_diff > 1e-5 {
            self.cur_vol += (target_vol - self.cur_vol) * self.vol_alpha;
        } else {
            self.cur_vol = target_vol;
        }

        let clean_l = if in_l.is_finite() { in_l } else { 0.0 };
        let clean_r = if in_r.is_finite() { in_r } else { 0.0 };

        // Fast passthrough when no DJ transition DSP is engaged (covers both unity gain and
        // steady LUFS-normalized `static_gain != 1.0` playback after AutoMix transitions).
        if input_active
            && !ctrl.eq_active
            && self.eq_wet <= 0.0
            && !ctrl.filter_active
            && self.filter.is_bypassed(0.0)
            && self.echo.is_none()
        {
            return if (self.cur_vol - 1.0).abs() <= 1e-5 {
                (clean_l, clean_r)
            } else {
                (clean_l * self.cur_vol, clean_r * self.cur_vol)
            };
        }

        let (mut l, mut r) = if input_active {
            (clean_l, clean_r)
        } else {
            (0.0, 0.0)
        };

        let want_eq = input_active && ctrl.eq_active;
        if want_eq {
            if self.eq_wet <= 0.0 {
                self.eq.reset();
            }
            self.eq_wet = (self.eq_wet + self.eq_wet_step).min(1.0);
        } else if self.eq_wet > 0.0 {
            self.eq_wet = (self.eq_wet - self.eq_wet_step).max(0.0);
            if self.eq_wet <= 0.0 {
                self.eq.reset();
            }
        }

        if input_active && self.eq_wet > 0.0 {
            let (el, er) = self.eq.process_stereo(l, r, ctrl.low, ctrl.mid, ctrl.high);
            if self.eq_wet >= 0.9999 {
                l = el;
                r = er;
            } else {
                l += (el - l) * self.eq_wet;
                r += (er - r) * self.eq_wet;
            }
        }
        if input_active && (ctrl.filter_active || !self.filter.is_bypassed(ctrl.filter_knob)) {
            (l, r) = self.filter.process_stereo(l, r, ctrl.filter_knob);
        }

        let dry_l = l * self.cur_vol;
        let dry_r = r * self.cur_vol;

        if let Some(ref mut echo) = self.echo {
            let static_g = ctrl.static_gain.clamp(0.0, 2.5);
            let (el, er) =
                echo.process_stereo(l * static_g, r * static_g, ctrl.echo_send, input_active);
            (dry_l + el, dry_r + er)
        } else {
            (dry_l, dry_r)
        }
    }
}

/// Zero-allocation multi-channel downmixer placed **before** `SincResamplerSource`:
/// - `1ch` (mono) & `2ch` (stereo): bit-exact passthrough (mono stays 1ch through the
///   resampler for 2x CPU savings and expands `(s, s)` right before `PerDeckDjStrip`).
/// - `> 2ch` (e.g. 5.1/7.1 FLAC): cleanly folds surround channels into 2ch stereo so
///   `SincResamplerSource` never hits its `channels > 2` bypass and always delivers exact `out_sr`.
pub struct DownmixToStereoIfMulti<S: Source<Item = f32>> {
    inner: S,
    in_channels: usize,
    span_remaining: Option<usize>,
    pending_r: Option<f32>,
}

impl<S: Source<Item = f32>> DownmixToStereoIfMulti<S> {
    pub fn new(inner: S) -> Self {
        let in_channels = inner.channels().get().max(1) as usize;
        let span_remaining = inner.current_span_len();
        Self {
            inner,
            in_channels,
            span_remaining,
            pending_r: None,
        }
    }

    #[inline]
    fn refresh_span_if_boundary(&mut self) {
        if self.span_remaining == Some(0) {
            self.in_channels = self.inner.channels().get().max(1) as usize;
            self.span_remaining = self.inner.current_span_len();
        }
    }

    #[inline]
    fn consume_inner_samples(&mut self, n: usize) {
        if let Some(ref mut rem) = self.span_remaining {
            *rem = rem.saturating_sub(n);
        }
    }
}

impl<S: Source<Item = f32>> Iterator for DownmixToStereoIfMulti<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.pending_r.take() {
            return Some(r);
        }
        self.refresh_span_if_boundary();
        if self.in_channels <= 2 {
            let s = self.inner.next()?;
            self.consume_inner_samples(1);
            return Some(s);
        }
        // Standard SMPTE channel order fold: FL(0), FR(1), FC(2), LFE(3), RL(4), RR(5), ...
        let fl = self.inner.next()?;
        let mut consumed = 1usize;
        let fr = match self.inner.next() {
            Some(v) => {
                consumed += 1;
                v
            }
            None => fl,
        };
        let mut l = fl;
        let mut r = fr;
        for ch_idx in 2..self.in_channels {
            let s = match self.inner.next() {
                Some(v) => {
                    consumed += 1;
                    v
                }
                None => 0.0,
            };
            match ch_idx {
                2 => {
                    // Center channel split equally with -3 dB power law
                    l += s * 0.707_106_77;
                    r += s * 0.707_106_77;
                }
                3 => {
                    // LFE attenuated gently so sub doesn't clip stereo fold
                    l += s * 0.35;
                    r += s * 0.35;
                }
                _ if ch_idx.is_multiple_of(2) => l += s * 0.5,
                _ => r += s * 0.5,
            }
        }
        self.consume_inner_samples(consumed);
        // Conservative normalization preventing overload on dense 5.1/7.1 masters.
        let norm = 1.0 / (1.0 + 0.35 * ((self.in_channels - 2) as f32).sqrt());
        self.pending_r = Some((r * norm).clamp(-1.0, 1.0));
        Some((l * norm).clamp(-1.0, 1.0))
    }
}

impl<S: Source<Item = f32>> Source for DownmixToStereoIfMulti<S> {
    fn current_span_len(&self) -> Option<usize> {
        if self.in_channels <= 2 {
            self.span_remaining
        } else {
            self.span_remaining
                .map(|rem| (rem / self.in_channels) * 2 + usize::from(self.pending_r.is_some()))
        }
    }

    fn channels(&self) -> NonZero<u16> {
        if self.in_channels <= 2 {
            NonZero::new(self.in_channels as u16).unwrap()
        } else {
            NonZero::new(2).unwrap()
        }
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.pending_r = None;
        let res = self.inner.try_seek(pos);
        self.in_channels = self.inner.channels().get().max(1) as usize;
        self.span_remaining = self.inner.current_span_len();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_out_buffer_stays_within_40kib_and_decays_cleanly() {
        let mut echo = EchoOutBuffer::preallocate(48_000, 0.42, 0.55);
        assert!(
            echo.byte_len() <= 40_960,
            "EchoOutBuffer exceeded 40 KiB budget: {} bytes",
            echo.byte_len()
        );

        // Feed 0.3s burst of dry audio with echo send = 0.7 (in-phase stereo so mono send has full energy)
        for i in 0..(48_000 * 3 / 10) {
            let s = (i as f32 * 0.08).sin() * 0.6;
            let _ = echo.process_stereo(s, s, 0.7, true);
        }
        assert!(echo.is_tail_active());

        // Stop dry input and let tail ring out; must terminate cleanly within MAX_ECHO_TAIL_SECS
        let mut max_wet = 0.0f32;
        let mut tail_frames = 0usize;
        while echo.is_tail_active() && tail_frames < 48_000 * 5 {
            let (el, er) = echo.process_stereo(0.0, 0.0, 0.7, false);
            assert!(el.is_finite() && er.is_finite());
            max_wet = max_wet.max(el.abs()).max(er.abs());
            tail_frames += 1;
        }
        assert!(max_wet > 0.05, "Echo tail should emit audible wet audio");
        assert!(!echo.is_tail_active(), "Echo tail should decay and stop");
        assert!(tail_frames <= (MAX_ECHO_TAIL_SECS * 48_000.0) as usize + 2);
    }

    #[test]
    fn echo_out_keeps_tail_alive_for_quiet_pending_repeats() {
        let mut echo = EchoOutBuffer::preallocate(48_000, 0.42, 0.55);
        for i in 0..480 {
            let s = (i as f32 * 0.08).sin() * 0.03;
            let _ = echo.process_stereo(s, s, 0.7, true);
        }
        assert!(echo.is_tail_active());
        let mut tail_frames = 0usize;
        let mut saw_second_repeat = false;
        while echo.is_tail_active() && tail_frames < 48_000 * 5 {
            let (el, er) = echo.process_stereo(0.0, 0.0, 0.7, false);
            if tail_frames > 32_000 && el.abs().max(er.abs()) > ECHO_SILENCE_THRESHOLD {
                saw_second_repeat = true;
            }
            tail_frames += 1;
        }
        assert!(
            saw_second_repeat,
            "Echo tail ended prematurely at frame {tail_frames} before queued second repeat"
        );
    }

    #[test]
    fn per_deck_strip_ramps_eq_entry_and_restores_bit_exact_bypass() {
        let mut strip = PerDeckDjStrip::new(48_000, 1.0);
        let mut ctrl = DeckStripControl::default();
        assert_eq!(strip.process_stereo(0.5, 0.5, &ctrl, true), (0.5, 0.5));

        // First frame with eq_active = true must not jump abruptly from 0.5 to ~0.228.
        ctrl.eq_active = true;
        let (first_l, _) = strip.process_stereo(0.5, 0.5, &ctrl, true);
        assert!(
            (first_l - 0.5).abs() < 0.05,
            "EQ entry should ramp smoothly without click, got {first_l}"
        );
        for _ in 0..300 {
            let _ = strip.process_stereo(0.5, 0.5, &ctrl, true);
        }
        // Disable EQ and let 4 ms exit ramp finish -> returns to bit-exact passthrough.
        ctrl.eq_active = false;
        for _ in 0..300 {
            let _ = strip.process_stereo(0.5, 0.5, &ctrl, true);
        }
        assert_eq!(
            strip.process_stereo(0.37, -0.81, &ctrl, true),
            (0.37, -0.81)
        );
    }

    #[test]
    fn per_deck_strip_is_bit_exact_when_idle_and_flushes_echo_on_reset() {
        let mut strip = PerDeckDjStrip::new(48_000, 1.0);
        let ctrl = DeckStripControl::default();
        assert_eq!(
            strip.process_stereo(0.37, -0.81, &ctrl, true),
            (0.37, -0.81)
        );

        let echo = EchoOutBuffer::preallocate(48_000, 0.25, 0.5);
        strip.attach_echo(Some(echo));
        let mut echo_ctrl = ctrl;
        echo_ctrl.echo_send = 0.6;
        for _ in 0..4800 {
            let _ = strip.process_stereo(0.5, 0.5, &echo_ctrl, true);
        }
        assert!(strip.echo_tail_active());
        strip.reset(1.0);
        assert!(!strip.echo_tail_active());
    }

    #[test]
    fn downmix_folds_6ch_to_stereo_and_passes_mono_stereo_through() {
        let mono = rodio::buffer::SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(48_000).unwrap(),
            vec![0.25_f32, -0.5],
        );
        let dm_mono = DownmixToStereoIfMulti::new(mono);
        assert_eq!(dm_mono.channels().get(), 1);
        let out: Vec<f32> = dm_mono.collect();
        assert_eq!(out, vec![0.25, -0.5]);

        // 6-channel surround frame -> 2 stereo samples
        let surround = rodio::buffer::SamplesBuffer::new(
            NonZero::new(6).unwrap(),
            NonZero::new(48_000).unwrap(),
            vec![0.8_f32, 0.2, 0.4, 0.1, 0.0, 0.0],
        );
        let dm_6ch = DownmixToStereoIfMulti::new(surround);
        assert_eq!(dm_6ch.channels().get(), 2);
        let out6: Vec<f32> = dm_6ch.collect();
        assert_eq!(out6.len(), 2);
        assert!(out6[0] > out6[1], "FL bias should preserve left dominance");
        assert!(out6[0].abs() <= 1.0 && out6[1].abs() <= 1.0);
    }
}
