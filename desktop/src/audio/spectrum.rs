//! Lock-free, lazy-allocated real-time audio spectrum analyzer for Now Playing.
//!
//! Design guardrails:
//! - Enabled by default in Full Experience and disabled in Ultra-Lite Mode.
//! - Automatically disabled whenever the window is hidden to tray, minimized,
//!   unfocused, paused, or Now Playing is closed: when `enabled == false`,
//!   [`SpectrumSource`] drops its internal [`AnalyzerState`] (`Option::None` =
//!   0 bytes of analysis buffers, 0 trig calls), passes samples through bit-exact
//!   at ~0% CPU, and clears all published band atomics to `0.0`.
//! - When active, uses a 256-sample mono Hann window and a 24-band log-spaced
//!   Goertzel filter bank (`45 Hz .. 14 kHz`) updated every 256 frames (~5.8 ms).

use std::f32::consts::TAU;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

/// Number of visual frequency bands exported to the UI.
pub const SPECTRUM_BANDS: usize = 24;
const WINDOW_SIZE: usize = 256;

/// Log-spaced center frequencies from sub-bass (45 Hz) to crisp air (14 kHz).
const BAND_FREQS_HZ: [f32; SPECTRUM_BANDS] = [
    45.0, 62.0, 82.0, 110.0, 145.0, 190.0, 250.0, 325.0, 420.0, 540.0, 700.0, 900.0, 1_160.0,
    1_500.0, 1_940.0, 2_500.0, 3_220.0, 4_150.0, 5_350.0, 6_900.0, 8_900.0, 11_000.0, 12_600.0,
    14_000.0,
];

/// Lock-free shared spectrum state between the active audio source (single writer) and UI thread (reader).
pub struct SpectrumTap {
    enabled: AtomicBool,
    next_source_id: AtomicU64,
    active_source: AtomicU64,
    bands: [AtomicU32; SPECTRUM_BANDS],
    energy: AtomicU32,
}

impl Default for SpectrumTap {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumTap {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            next_source_id: AtomicU64::new(1),
            active_source: AtomicU64::new(0),
            bands: std::array::from_fn(|_| AtomicU32::new(0)),
            energy: AtomicU32::new(0),
        }
    }

    /// Assigns a monotonically increasing source ID and marks it as the sole active writer
    /// so any previous fading-out crossfade source immediately stops publishing.
    fn claim_active_source(&self) -> u64 {
        let id = self.next_source_id.fetch_add(1, Ordering::Relaxed);
        self.active_source.store(id, Ordering::Release);
        id
    }

    #[inline]
    fn is_active_source(&self, id: u64) -> bool {
        self.active_source.load(Ordering::Acquire) == id
    }

    /// Enables or disables real-time analysis. Disabling immediately zeroes all bands.
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            self.clear();
        }
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Resets all published bands and overall energy to zero.
    pub fn clear(&self) {
        for slot in &self.bands {
            slot.store(0, Ordering::Relaxed);
        }
        self.energy.store(0, Ordering::Relaxed);
    }

    /// Reads the latest smoothed `[0.0..=1.0]` band levels and returns overall energy `[0.0..=1.0]`.
    pub fn snapshot(&self, out: &mut [f32; SPECTRUM_BANDS]) -> f32 {
        if !self.is_enabled() {
            out.fill(0.0);
            return 0.0;
        }
        for (dst, src) in out.iter_mut().zip(self.bands.iter()) {
            let v = f32::from_bits(src.load(Ordering::Relaxed));
            *dst = if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        let e = f32::from_bits(self.energy.load(Ordering::Relaxed));
        if e.is_finite() {
            e.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    #[inline]
    fn publish(&self, source_id: u64, levels: &[f32; SPECTRUM_BANDS], energy: f32) {
        if !self.is_enabled() || !self.is_active_source(source_id) {
            return;
        }
        for (dst, &val) in self.bands.iter().zip(levels.iter()) {
            dst.store(val.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
        self.energy
            .store(energy.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

struct AnalyzerState {
    channel_idx: usize,
    frame_accum: f32,
    window: [f32; WINDOW_SIZE],
    window_pos: usize,
    hann: [f32; WINDOW_SIZE],
    goertzel_coeff: [f32; SPECTRUM_BANDS],
    smoothed: [f32; SPECTRUM_BANDS],
    smoothed_energy: f32,
}

impl AnalyzerState {
    fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(8_000) as f32;
        let mut hann = [0.0f32; WINDOW_SIZE];
        let denom = (WINDOW_SIZE - 1) as f32;
        for (i, slot) in hann.iter_mut().enumerate() {
            *slot = 0.5 * (1.0 - (TAU * i as f32 / denom).cos());
        }

        let mut goertzel_coeff = [0.0f32; SPECTRUM_BANDS];
        let nyquist = sr * 0.48;
        for (slot, &freq) in goertzel_coeff.iter_mut().zip(BAND_FREQS_HZ.iter()) {
            let f = freq.min(nyquist);
            let omega = TAU * f / sr;
            *slot = 2.0 * omega.cos();
        }

        Self {
            channel_idx: 0,
            frame_accum: 0.0,
            window: [0.0; WINDOW_SIZE],
            window_pos: 0,
            hann,
            goertzel_coeff,
            smoothed: [0.0; SPECTRUM_BANDS],
            smoothed_energy: 0.0,
        }
    }

    fn reset_window(&mut self) {
        self.window_pos = 0;
        self.channel_idx = 0;
        self.frame_accum = 0.0;
    }

    fn analyze_window(&mut self, tap: &SpectrumTap, source_id: u64) {
        let mut sum_sq = 0.0f32;
        for &s in &self.window {
            sum_sq += s * s;
        }
        let rms = (sum_sq / WINDOW_SIZE as f32).sqrt();
        let target_energy = ((rms * 3.2).powf(0.75)).clamp(0.0, 1.0);
        let e_alpha = if target_energy > self.smoothed_energy {
            0.35
        } else {
            0.12
        };
        self.smoothed_energy += e_alpha * (target_energy - self.smoothed_energy);

        let inv_n = 2.0 / WINDOW_SIZE as f32;
        for b in 0..SPECTRUM_BANDS {
            let coeff = self.goertzel_coeff[b];
            let mut s1 = 0.0f32;
            let mut s2 = 0.0f32;
            for i in 0..WINDOW_SIZE {
                let x = self.window[i] * self.hann[i];
                let s0 = x + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
            let mag = power.sqrt() * inv_n;
            let tilt = 1.0 + (b as f32 / SPECTRUM_BANDS as f32) * 1.4;
            let db = 20.0 * (mag * tilt + 1e-6).log10();
            let norm = ((db + 56.0) / 50.0).clamp(0.0, 1.0);
            let alpha = if norm > self.smoothed[b] { 0.42 } else { 0.14 };
            self.smoothed[b] += alpha * (norm - self.smoothed[b]);
        }

        tap.publish(source_id, &self.smoothed, self.smoothed_energy);
    }
}

/// Real-time `rodio::Source` wrapper that lazily allocates analysis state only while enabled
/// and drops it immediately (`0 bytes`, bit-exact passthrough) whenever disabled, hidden,
/// or superseded by a newer crossfade track.
pub struct SpectrumSource<S: Source> {
    inner: S,
    tap: Arc<SpectrumTap>,
    source_id: u64,
    channels: usize,
    sample_rate: u32,
    analyzer: Option<Box<AnalyzerState>>,
    cached_enabled: bool,
    check_counter: u8,
}

impl<S: Source> SpectrumSource<S> {
    pub fn new(inner: S, tap: Arc<SpectrumTap>) -> Self {
        let channels = inner.channels().get().max(1) as usize;
        let sample_rate = inner.sample_rate().get().max(8_000);
        let source_id = tap.claim_active_source();
        let cached_enabled = tap.is_enabled();
        Self {
            inner,
            tap,
            source_id,
            channels,
            sample_rate,
            analyzer: None,
            cached_enabled,
            check_counter: 0,
        }
    }
}

impl<S: Source> Iterator for SpectrumSource<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;

        if self.check_counter == 0 {
            let now_enabled = self.tap.is_enabled() && self.tap.is_active_source(self.source_id);
            if !now_enabled && self.analyzer.is_some() {
                self.analyzer = None;
            }
            self.cached_enabled = now_enabled;
        }
        self.check_counter = self.check_counter.wrapping_add(1) & 63;

        if !self.cached_enabled {
            return Some(s);
        }

        let sr = self.sample_rate;
        let state = self
            .analyzer
            .get_or_insert_with(|| Box::new(AnalyzerState::new(sr)));

        let clean = if s.is_finite() { s } else { 0.0 };
        state.frame_accum += clean;
        state.channel_idx += 1;
        if state.channel_idx >= self.channels {
            let mono = state.frame_accum / self.channels as f32;
            state.frame_accum = 0.0;
            state.channel_idx = 0;
            state.window[state.window_pos] = mono;
            state.window_pos += 1;
            if state.window_pos >= WINDOW_SIZE {
                state.window_pos = 0;
                state.analyze_window(&self.tap, self.source_id);
            }
        }

        Some(s)
    }
}

impl<S: Source> Source for SpectrumSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> NonZero<u16> {
        self.inner.channels()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        if let Some(ref mut state) = self.analyzer {
            state.reset_window();
        }
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SineSource {
        freq_hz: f32,
        sample_rate: u32,
        remaining: usize,
        idx: usize,
    }

    impl SineSource {
        fn new(freq_hz: f32, sample_rate: u32, frames: usize) -> Self {
            Self {
                freq_hz,
                sample_rate,
                remaining: frames,
                idx: 0,
            }
        }
    }

    impl Iterator for SineSource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            let t = self.idx as f32 / self.sample_rate as f32;
            self.idx += 1;
            Some(0.5 * (TAU * self.freq_hz * t).sin())
        }
    }

    impl Source for SineSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> NonZero<u16> {
            NonZero::new(1).unwrap()
        }
        fn sample_rate(&self) -> NonZero<u32> {
            NonZero::new(self.sample_rate).unwrap()
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn disabled_spectrum_is_bit_exact_passthrough_with_zero_allocation() {
        let tap = Arc::new(SpectrumTap::new());
        assert!(!tap.is_enabled());

        let expected: Vec<f32> = SineSource::new(440.0, 44_100, 1024).collect();
        let mut src = SpectrumSource::new(SineSource::new(440.0, 44_100, 1024), tap.clone());
        assert!(src.analyzer.is_none());
        let actual: Vec<f32> = src.by_ref().collect();
        assert!(
            src.analyzer.is_none(),
            "disabled source must never allocate analyzer"
        );
        assert_eq!(actual, expected);

        let mut bands = [1.0f32; SPECTRUM_BANDS];
        let energy = tap.snapshot(&mut bands);
        assert_eq!(energy, 0.0);
        assert!(bands.iter().all(|&b| b == 0.0));
    }

    #[test]
    fn enabled_spectrum_distinguishes_bass_from_treble_and_drops_state_on_disable() {
        let tap = Arc::new(SpectrumTap::new());
        tap.set_enabled(true);

        let mut bass_src = SpectrumSource::new(SineSource::new(110.0, 44_100, 4096), tap.clone());
        for _ in bass_src.by_ref().take(3072) {}
        assert!(bass_src.analyzer.is_some());

        let mut bass_bands = [0.0f32; SPECTRUM_BANDS];
        let bass_energy = tap.snapshot(&mut bass_bands);
        let low_avg: f32 = bass_bands[0..6].iter().sum::<f32>() / 6.0;
        let high_avg: f32 = bass_bands[16..24].iter().sum::<f32>() / 8.0;
        assert!(
            bass_energy > 0.2,
            "expected non-zero bass energy, got {bass_energy}"
        );
        assert!(
            low_avg > high_avg + 0.25,
            "expected bass bands ({low_avg}) > high bands ({high_avg})"
        );

        // Disabling drops the analyzer state on the next check interval and clears published bands
        tap.set_enabled(false);
        for _ in bass_src.by_ref().take(128) {}
        assert!(
            bass_src.analyzer.is_none(),
            "disabling must free AnalyzerState immediately"
        );
        let energy_after = tap.snapshot(&mut bass_bands);
        assert_eq!(energy_after, 0.0);
        assert!(bass_bands.iter().all(|&b| b == 0.0));

        // High 6900 Hz sine (exact center of band 19) should strongly energize band 19
        tap.set_enabled(true);
        let treble_src = SpectrumSource::new(SineSource::new(6_900.0, 44_100, 4096), tap.clone());
        for _ in treble_src {}
        let mut treble_bands = [0.0f32; SPECTRUM_BANDS];
        let _ = tap.snapshot(&mut treble_bands);
        let t_low: f32 = treble_bands[0..5].iter().sum::<f32>() / 5.0;
        let peak_6900 = treble_bands[19];
        assert!(
            peak_6900 > 0.7 && peak_6900 > t_low + 0.5,
            "expected 6.9 kHz band ({peak_6900}) >> low bands ({t_low})"
        );
    }

    #[test]
    fn newer_crossfade_source_supersedes_older_writer_and_frees_its_analyzer() {
        let tap = Arc::new(SpectrumTap::new());
        tap.set_enabled(true);

        let mut old_bass = SpectrumSource::new(SineSource::new(110.0, 44_100, 4096), tap.clone());
        for _ in old_bass.by_ref().take(1024) {}
        assert!(old_bass.analyzer.is_some());

        // Incoming crossfade track claims ownership of the tap
        let mut new_treble =
            SpectrumSource::new(SineSource::new(6_900.0, 44_100, 4096), tap.clone());
        for _ in new_treble.by_ref().take(2048) {}

        // Advancing old_bass must drop its analyzer and never overwrite new_treble's bands
        for _ in old_bass.by_ref().take(1024) {}
        assert!(
            old_bass.analyzer.is_none(),
            "superseded crossfade source must drop AnalyzerState"
        );
        let mut bands = [0.0f32; SPECTRUM_BANDS];
        let _ = tap.snapshot(&mut bands);
        assert!(
            bands[19] > 0.7,
            "new track's 6.9 kHz band must remain intact (got {})",
            bands[19]
        );
    }
}
