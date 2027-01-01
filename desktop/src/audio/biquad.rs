// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-heap double-precision (`f64`) biquad filters, phase-aligned 3-band Linkwitz-Riley
//! crossover (`LR4`), resonant DJ filter sweep, and ITU-R BS.1770 K-weighting filters shared
//! across `bass_boost`, `dj_mix::strip`, and `dj_mix::analyzer`.

use std::f64::consts::{PI, SQRT_2};

pub const DENORMAL_GUARD: f64 = 1e-20;

/// Direct Form II Transposed biquad coefficients normalized by `a0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoefs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

pub const IDENTITY: BiquadCoefs = BiquadCoefs {
    b0: 1.0,
    b1: 0.0,
    b2: 0.0,
    a1: 0.0,
    a2: 0.0,
};

/// Direct Form II Transposed biquad delay state (16 bytes, zero heap).
#[derive(Debug, Clone, Copy, Default)]
pub struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline]
    pub fn process(&mut self, x: f64, c: &BiquadCoefs) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }

    #[inline]
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    #[inline]
    pub fn flush_denormals(&mut self) {
        if self.z1.abs() < DENORMAL_GUARD {
            self.z1 = 0.0;
        }
        if self.z2.abs() < DENORMAL_GUARD {
            self.z2 = 0.0;
        }
    }
}

/// 2nd-order RBJ low-pass filter.
pub fn design_lowpass(freq_hz: f64, q: f64, rate: f64) -> BiquadCoefs {
    let safe_rate = rate.max(8_000.0);
    let fc = freq_hz.clamp(20.0, safe_rate * 0.45);
    let safe_q = q.clamp(0.1, 12.0);
    let w0 = 2.0 * PI * fc / safe_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * safe_q);
    let a0 = 1.0 + alpha;
    let b1 = 1.0 - cos;
    BiquadCoefs {
        b0: (b1 * 0.5) / a0,
        b1: b1 / a0,
        b2: (b1 * 0.5) / a0,
        a1: (-2.0 * cos) / a0,
        a2: (1.0 - alpha) / a0,
    }
}

/// 2nd-order RBJ high-pass filter.
pub fn design_highpass(freq_hz: f64, q: f64, rate: f64) -> BiquadCoefs {
    let safe_rate = rate.max(8_000.0);
    let fc = freq_hz.clamp(15.0, safe_rate * 0.45);
    let safe_q = q.clamp(0.1, 12.0);
    let w0 = 2.0 * PI * fc / safe_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * safe_q);
    let a0 = 1.0 + alpha;
    let b0 = (1.0 + cos) * 0.5;
    BiquadCoefs {
        b0: b0 / a0,
        b1: -(1.0 + cos) / a0,
        b2: b0 / a0,
        a1: (-2.0 * cos) / a0,
        a2: (1.0 - alpha) / a0,
    }
}

/// 2nd-order RBJ all-pass filter (used to phase-align the Low band of a 3-band LR4 crossover).
pub fn design_allpass(freq_hz: f64, q: f64, rate: f64) -> BiquadCoefs {
    let safe_rate = rate.max(8_000.0);
    let fc = freq_hz.clamp(20.0, safe_rate * 0.45);
    let safe_q = q.clamp(0.1, 12.0);
    let w0 = 2.0 * PI * fc / safe_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * safe_q);
    let a0 = 1.0 + alpha;
    BiquadCoefs {
        b0: (1.0 - alpha) / a0,
        b1: (-2.0 * cos) / a0,
        b2: (1.0 + alpha) / a0,
        a1: (-2.0 * cos) / a0,
        a2: (1.0 - alpha) / a0,
    }
}

/// 2nd-order RBJ peaking EQ filter.
pub fn design_peaking(freq_hz: f64, q: f64, gain_db: f64, rate: f64) -> BiquadCoefs {
    if gain_db.abs() < 0.005 {
        return IDENTITY;
    }
    let safe_rate = rate.max(8_000.0);
    let fc = freq_hz.clamp(20.0, safe_rate * 0.42);
    let safe_q = q.clamp(0.1, 12.0);
    let a = 10.0_f64.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * fc / safe_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * safe_q);
    let a0 = 1.0 + alpha / a;
    BiquadCoefs {
        b0: (1.0 + alpha * a) / a0,
        b1: (-2.0 * cos) / a0,
        b2: (1.0 - alpha * a) / a0,
        a1: (-2.0 * cos) / a0,
        a2: (1.0 - alpha / a) / a0,
    }
}

/// Constant-0-dB-peak 2nd-order bandpass filter.
pub fn design_bandpass_peak(freq_hz: f64, q: f64, rate: f64) -> BiquadCoefs {
    let safe_rate = rate.max(8_000.0);
    let fc = freq_hz.clamp(35.0, safe_rate * 0.42);
    let safe_q = q.clamp(0.1, 12.0);
    let w0 = 2.0 * PI * fc / safe_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * safe_q);
    let a0 = 1.0 + alpha;
    BiquadCoefs {
        b0: alpha / a0,
        b1: 0.0,
        b2: -alpha / a0,
        a1: (-2.0 * cos) / a0,
        a2: (1.0 - alpha) / a0,
    }
}

/// 2nd-order RBJ high-shelf filter (used for ITU-R BS.1770 K-weighting pre-filter).
pub fn design_high_shelf(freq_hz: f64, q: f64, gain_db: f64, rate: f64) -> BiquadCoefs {
    if gain_db.abs() < 0.005 {
        return IDENTITY;
    }
    let safe_rate = rate.max(8_000.0);
    let fc = freq_hz.clamp(20.0, safe_rate * 0.42);
    let safe_q = q.clamp(0.1, 12.0);
    let a = 10.0_f64.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * fc / safe_rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin / (2.0 * safe_q);
    let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
    let a0 = (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha;
    BiquadCoefs {
        b0: (a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha)) / a0,
        b1: (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos)) / a0,
        b2: (a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha)) / a0,
        a1: (2.0 * ((a - 1.0) - (a + 1.0) * cos)) / a0,
        a2: ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha) / a0,
    }
}

/// Exponential smoothing coefficient for a 1-pole filter with time constant `time_secs`.
#[inline]
pub fn one_pole_coeff(time_secs: f64, rate: f64) -> f64 {
    (1.0 - (-1.0 / (time_secs * rate).max(1.0)).exp()).clamp(1e-6, 1.0)
}

#[derive(Clone, Copy, Default)]
struct Lr4ChannelState {
    lp1_a: BiquadState,
    lp1_b: BiquadState,
    low_ap2: BiquadState,
    hp1_a: BiquadState,
    hp1_b: BiquadState,
    lp2_a: BiquadState,
    lp2_b: BiquadState,
    hp2_a: BiquadState,
    hp2_b: BiquadState,
}

impl Lr4ChannelState {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn flush_denormals(&mut self) {
        self.lp1_a.flush_denormals();
        self.lp1_b.flush_denormals();
        self.low_ap2.flush_denormals();
        self.hp1_a.flush_denormals();
        self.hp1_b.flush_denormals();
        self.lp2_a.flush_denormals();
        self.lp2_b.flush_denormals();
        self.hp2_a.flush_denormals();
        self.hp2_b.flush_denormals();
    }
}

/// Phase-aligned 3-band 4th-order Linkwitz-Riley (24 dB/oct) stereo DJ isolator crossover.
///
/// Splits stereo input into `(low, mid, high)` around `low_mid_hz` (default `200 Hz`) and
/// `mid_high_hz` (default `4000 Hz`). An all-pass stage matched to `mid_high_hz` aligns the
/// low band so `low + mid + high` sums to unity magnitude (`0.0 dB`) across the full spectrum.
pub struct Lr4Crossover3Band {
    lp1: BiquadCoefs,
    hp1: BiquadCoefs,
    lp2: BiquadCoefs,
    hp2: BiquadCoefs,
    ap2: BiquadCoefs,
    ch: [Lr4ChannelState; 2],
    frame_counter: u32,
}

impl Lr4Crossover3Band {
    pub const DEFAULT_LOW_MID_HZ: f64 = 200.0;
    pub const DEFAULT_MID_HIGH_HZ: f64 = 4_000.0;

    pub fn new(sample_rate: u32, low_mid_hz: f64, mid_high_hz: f64) -> Self {
        let rate = sample_rate.max(8_000) as f64;
        let bw_q = 1.0 / SQRT_2;
        let fc1 = low_mid_hz.clamp(60.0, (rate * 0.15).max(80.0));
        let fc2 = mid_high_hz.clamp(fc1 * 2.5, (rate * 0.35).max(fc1 * 2.5));
        Self {
            lp1: design_lowpass(fc1, bw_q, rate),
            hp1: design_highpass(fc1, bw_q, rate),
            lp2: design_lowpass(fc2, bw_q, rate),
            hp2: design_highpass(fc2, bw_q, rate),
            ap2: design_allpass(fc2, bw_q, rate),
            ch: [Lr4ChannelState::default(); 2],
            frame_counter: 0,
        }
    }

    pub fn reset(&mut self) {
        self.ch[0].reset();
        self.ch[1].reset();
        self.frame_counter = 0;
    }

    #[inline]
    fn split_channel(&mut self, idx: usize, x: f64) -> (f64, f64, f64) {
        let st = &mut self.ch[idx];
        let low_raw = st.lp1_b.process(st.lp1_a.process(x, &self.lp1), &self.lp1);
        let low = st.low_ap2.process(low_raw, &self.ap2);

        let upper = st.hp1_b.process(st.hp1_a.process(x, &self.hp1), &self.hp1);
        let mid = st
            .lp2_b
            .process(st.lp2_a.process(upper, &self.lp2), &self.lp2);
        let high = st
            .hp2_b
            .process(st.hp2_a.process(upper, &self.hp2), &self.hp2);
        (low, mid, high)
    }

    /// Splits a stereo frame and recombines with `(g_low, g_mid, g_high)` isolator gains.
    #[inline]
    pub fn process_stereo(
        &mut self,
        in_l: f32,
        in_r: f32,
        g_low: f32,
        g_mid: f32,
        g_high: f32,
    ) -> (f32, f32) {
        if !in_l.is_finite() || !in_r.is_finite() {
            self.reset();
            return (0.0, 0.0);
        }
        let (ll, ml, hl) = self.split_channel(0, f64::from(in_l));
        let (lr, mr, hr) = self.split_channel(1, f64::from(in_r));

        let gl = f64::from(g_low);
        let gm = f64::from(g_mid);
        let gh = f64::from(g_high);

        self.frame_counter = self.frame_counter.wrapping_add(1);
        if self.frame_counter.is_multiple_of(256) {
            self.ch[0].flush_denormals();
            self.ch[1].flush_denormals();
        }

        (
            (ll * gl + ml * gm + hl * gh) as f32,
            (lr * gl + mr * gm + hr * gh) as f32,
        )
    }
}

/// Stereo bipolar resonant DJ filter sweep (`knob in [-1.0, +1.0]`).
///
/// - `knob < 0`: logarithmic resonant LPF sweep (`18 kHz -> 140 Hz`)
/// - `knob > 0`: logarithmic resonant HPF sweep (`25 Hz -> 6.5 kHz`)
/// - `knob == 0`: smooth wet-mix ramp down to zero-cost bit-exact bypass.
pub struct ResonantSweepFilter {
    rate: f64,
    coefs: BiquadCoefs,
    state: [BiquadState; 2],
    cur_knob: f32,
    last_coef_knob: f32,
    wet_mix: f32,
    mix_step: f32,
    knob_alpha: f32,
    last_mode_hpf: Option<bool>,
    frame_counter: u32,
}

impl ResonantSweepFilter {
    const BYPASS_EPS: f32 = 0.004;
    const COEF_BLOCK_FRAMES: u32 = 16;

    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(8_000) as f64;
        let mix_step = (1.0 / (0.012 * rate as f32)).clamp(1e-5, 0.05);
        let knob_alpha = one_pole_coeff(0.010, rate) as f32;
        Self {
            rate,
            coefs: IDENTITY,
            state: [BiquadState::default(); 2],
            cur_knob: 0.0,
            last_coef_knob: f32::NAN,
            wet_mix: 0.0,
            mix_step,
            knob_alpha,
            last_mode_hpf: None,
            frame_counter: 0,
        }
    }

    pub fn reset(&mut self) {
        self.state[0].reset();
        self.state[1].reset();
        self.cur_knob = 0.0;
        self.last_coef_knob = f32::NAN;
        self.wet_mix = 0.0;
        self.last_mode_hpf = None;
        self.coefs = IDENTITY;
        self.frame_counter = 0;
    }

    #[inline]
    pub fn is_bypassed(&self, target_knob: f32) -> bool {
        target_knob.abs() < Self::BYPASS_EPS
            && self.cur_knob.abs() < Self::BYPASS_EPS
            && self.wet_mix <= 0.0
    }

    fn update_coefs(&mut self) {
        let k = self.cur_knob;
        let mag = k.abs();
        if mag < Self::BYPASS_EPS {
            return;
        }
        if (k - self.last_coef_knob).abs() < 1e-4 {
            return;
        }
        self.last_coef_knob = k;
        let is_hpf = k > 0.0;
        if self.last_mode_hpf.is_some_and(|prev| prev != is_hpf) {
            self.state[0].reset();
            self.state[1].reset();
            // Glide smoothly back in over 12 ms when crossing LPF <-> HPF across 0.0.
            self.wet_mix = 0.0;
        }
        self.last_mode_hpf = Some(is_hpf);

        // Musical club Color-FX resonance (`Q <= 1.157`, peak <= +1.9 dB) avoids clipping hot masters.
        let q = (1.0 / SQRT_2) + 0.45 * f64::from(mag);
        let nyq_cap = (self.rate * 0.43).min(18_000.0);
        if is_hpf {
            // 25 Hz -> 6.5 kHz exponential sweep
            let max_hp = 6_500.0_f64.min(nyq_cap);
            let fc = 25.0 * (max_hp / 25.0).powf(f64::from(mag));
            self.coefs = design_highpass(fc, q, self.rate);
        } else {
            // 18 kHz -> 140 Hz exponential sweep
            let min_lp = 140.0;
            let fc = nyq_cap * (min_lp / nyq_cap).powf(f64::from(mag));
            self.coefs = design_lowpass(fc, q, self.rate);
        }
    }

    #[inline]
    pub fn process_stereo(&mut self, in_l: f32, in_r: f32, target_knob: f32) -> (f32, f32) {
        if !in_l.is_finite() || !in_r.is_finite() {
            self.reset();
            return (0.0, 0.0);
        }
        let clean_target = if target_knob.is_finite() {
            target_knob.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        if self.is_bypassed(clean_target) {
            return (in_l, in_r);
        }

        // Entering active sweep from full bypass: snap `cur_knob` directly to the initial target
        // while `wet_mix` fades in over 12 ms so FilterSweep/Rise entries never zip across 18 kHz.
        if self.wet_mix <= 0.0 && clean_target.abs() >= Self::BYPASS_EPS {
            self.cur_knob = clean_target;
            self.update_coefs();
            self.frame_counter = 0;
        } else {
            self.cur_knob += (clean_target - self.cur_knob) * self.knob_alpha;
        }
        let want_wet =
            clean_target.abs() >= Self::BYPASS_EPS || self.cur_knob.abs() >= Self::BYPASS_EPS;
        if want_wet {
            self.wet_mix = (self.wet_mix + self.mix_step).min(1.0);
        } else {
            self.wet_mix = (self.wet_mix - self.mix_step).max(0.0);
            if self.wet_mix <= 0.0 {
                self.reset();
                return (in_l, in_r);
            }
        }

        if self.frame_counter.is_multiple_of(Self::COEF_BLOCK_FRAMES) {
            self.update_coefs();
            if self.frame_counter.is_multiple_of(256) {
                self.state[0].flush_denormals();
                self.state[1].flush_denormals();
            }
        }
        self.frame_counter = self.frame_counter.wrapping_add(1);

        let wl = self.state[0].process(f64::from(in_l), &self.coefs) as f32;
        let wr = self.state[1].process(f64::from(in_r), &self.coefs) as f32;
        let m = self.wet_mix;
        (in_l + (wl - in_l) * m, in_r + (wr - in_r) * m)
    }
}

/// ITU-R BS.1770 2-stage K-weighting stereo filter (zero-heap, 64 B state) for
/// integrated loudness proxy (`LUFS`) measurement across arbitrary sample rates.
pub struct KWeightingFilter {
    pre_shelf: BiquadCoefs,
    rlb_hp: BiquadCoefs,
    pre_st: [BiquadState; 2],
    rlb_st: [BiquadState; 2],
}

impl KWeightingFilter {
    pub fn new(sample_rate: u32) -> Self {
        let rate = sample_rate.max(8_000) as f64;
        Self {
            pre_shelf: design_high_shelf(1_681.974_450_955_533, 0.707_175_236_955_419_6, 4.0, rate),
            rlb_hp: design_highpass(38.135_470_876_024_44, 0.500_327_037_323_877_3, rate),
            pre_st: [BiquadState::default(); 2],
            rlb_st: [BiquadState::default(); 2],
        }
    }

    pub fn reset(&mut self) {
        self.pre_st[0].reset();
        self.pre_st[1].reset();
        self.rlb_st[0].reset();
        self.rlb_st[1].reset();
    }

    pub fn flush_denormals(&mut self) {
        self.pre_st[0].flush_denormals();
        self.pre_st[1].flush_denormals();
        self.rlb_st[0].flush_denormals();
        self.rlb_st[1].flush_denormals();
    }

    #[inline]
    pub fn process_stereo(&mut self, l: f32, r: f32) -> (f64, f64) {
        let yl = self.rlb_st[0].process(
            self.pre_st[0].process(f64::from(l), &self.pre_shelf),
            &self.rlb_hp,
        );
        let yr = self.rlb_st[1].process(
            self.pre_st[1].process(f64::from(r), &self.pre_shelf),
            &self.rlb_hp,
        );
        (yl, yr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn sine_rms_ratio(freq_hz: f64, sr: u32, mut f: impl FnMut(f32) -> f32) -> f64 {
        let n = sr as usize;
        let skip = n / 4;
        let mut in_sq = 0.0_f64;
        let mut out_sq = 0.0_f64;
        for i in 0..n {
            let x = (TAU * freq_hz * i as f64 / sr as f64).sin() as f32;
            let y = f(x);
            if i >= skip {
                in_sq += f64::from(x) * f64::from(x);
                out_sq += f64::from(y) * f64::from(y);
            }
        }
        (out_sq / in_sq.max(1e-18)).sqrt()
    }

    #[test]
    fn lr4_3band_unity_sum_is_flat_across_spectrum() {
        let sr = 48_000;
        for freq in [80.0, 250.0, 1_000.0, 4_000.0, 10_000.0] {
            let mut xover = Lr4Crossover3Band::new(
                sr,
                Lr4Crossover3Band::DEFAULT_LOW_MID_HZ,
                Lr4Crossover3Band::DEFAULT_MID_HIGH_HZ,
            );
            let ratio = sine_rms_ratio(freq, sr, |s| xover.process_stereo(s, s, 1.0, 1.0, 1.0).0);
            assert!(
                (ratio - 1.0).abs() < 0.01,
                "LR4 unity sum deviated at {freq} Hz: ratio={ratio}"
            );
        }
    }

    #[test]
    fn lr4_3band_low_kill_attenuates_sub_and_preserves_high() {
        let sr = 48_000;
        let mut xover_low = Lr4Crossover3Band::new(sr, 250.0, 4_000.0);
        let sub_ratio = sine_rms_ratio(60.0, sr, |s| {
            xover_low.process_stereo(s, s, 0.0, 1.0, 1.0).0
        });
        assert!(
            sub_ratio < 0.02,
            "Low kill should silence 60 Hz, got {sub_ratio}"
        );

        let mut xover_hi = Lr4Crossover3Band::new(sr, 250.0, 4_000.0);
        let hi_ratio = sine_rms_ratio(8_000.0, sr, |s| {
            xover_hi.process_stereo(s, s, 0.0, 1.0, 1.0).0
        });
        assert!(
            (hi_ratio - 1.0).abs() < 0.02,
            "Low kill should preserve 8 kHz, got {hi_ratio}"
        );
    }

    #[test]
    fn resonant_sweep_filter_bypasses_and_sweeps_lpf_hpf_safely() {
        let sr = 48_000;
        let mut flt = ResonantSweepFilter::new(sr);
        assert_eq!(flt.process_stereo(0.42, -0.31, 0.0), (0.42, -0.31));

        // LPF sweep attenuates 8 kHz strongly
        let mut lpf = ResonantSweepFilter::new(sr);
        let lpf_hi = sine_rms_ratio(8_000.0, sr, |s| lpf.process_stereo(s, s, -0.85).0);
        assert!(
            lpf_hi < 0.05,
            "LPF sweep failed to attenuate 8 kHz: {lpf_hi}"
        );

        // HPF sweep attenuates 80 Hz strongly
        let mut hpf = ResonantSweepFilter::new(sr);
        let hpf_lo = sine_rms_ratio(80.0, sr, |s| hpf.process_stereo(s, s, 0.85).0);
        assert!(
            hpf_lo < 0.05,
            "HPF sweep failed to attenuate 80 Hz: {hpf_lo}"
        );

        // Rapid flip + NaN never produces non-finite samples
        let (a, b) = hpf.process_stereo(0.5, -0.5, f32::NAN);
        assert!(a.is_finite() && b.is_finite());
    }

    #[test]
    fn k_weighting_boosts_high_shelf_and_rolls_off_subsonic() {
        let sr = 48_000;
        let mut kw_lo = KWeightingFilter::new(sr);
        let r_lo = sine_rms_ratio(20.0, sr, |s| kw_lo.process_stereo(s, s).0 as f32);
        let mut kw_mid = KWeightingFilter::new(sr);
        let r_mid = sine_rms_ratio(500.0, sr, |s| kw_mid.process_stereo(s, s).0 as f32);
        let mut kw_hi = KWeightingFilter::new(sr);
        let r_hi = sine_rms_ratio(5_000.0, sr, |s| kw_hi.process_stereo(s, s).0 as f32);
        assert!(r_lo < 0.5, "RLB should roll off 20 Hz, got {r_lo}");
        assert!(
            (r_mid - 1.0).abs() < 0.15,
            "Mid should stay near unity, got {r_mid}"
        );
        assert!(
            r_hi > 1.45,
            "Pre-filter should boost 5 kHz by ~+4 dB, got {r_hi}"
        );
    }
}
