// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Number of samples in each precompiled automation LUT (`t = i / 64.0`, `i in 0..=64`).
pub const LUT_POINTS: usize = 65;

/// Maximum control points per user-editable automation curve.
pub const MAX_CURVE_POINTS: usize = 8;

/// Maximum transition overlap duration supported by the DSP engine (seconds).
pub const MAX_OVERLAP_SECS: f32 = 16.0;
pub const MIN_OVERLAP_SECS: f32 = 0.25;

/// Standard DJ Camelot Wheel notation (`1A`..`12B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CamelotKey {
    /// Wheel number in `1..=12`.
    pub number: u8,
    /// `true` = Major (`B`), `false` = Minor (`A`).
    pub is_major: bool,
}

impl CamelotKey {
    /// Constructs a validated Camelot key (`number` clamped into `1..=12`).
    #[allow(dead_code)] // PR 2 Edit DJ Mix UI & persistence
    pub fn new(number: u8, is_major: bool) -> Self {
        let n = if number == 0 {
            12
        } else {
            ((number - 1) % 12) + 1
        };
        Self {
            number: n,
            is_major,
        }
    }

    /// Maps musical pitch class (`0 = C, 1 = C#/Db, ..., 11 = B`) and mode to Camelot notation.
    ///
    /// Verified circle of fifths:
    /// - Major (`B`): C=8B, G=9B, D=10B, A=11B, E=12B, B=1B, F#=2B, Db=3B, Ab=4B, Eb=5B, Bb=6B, F=7B
    /// - Minor (`A`): A=8A, E=9A, B=10A, F#=11A, C#=12A, Ab=1A, Eb=2A, Bb=3A, F=4A, C=5A, G=6A, D=7A
    pub fn from_pitch_class(pitch_class: u8, is_major: bool) -> Self {
        const MAJOR_WHEEL: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
        const MINOR_WHEEL: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
        let pc = (pitch_class % 12) as usize;
        let number = if is_major {
            MAJOR_WHEEL[pc]
        } else {
            MINOR_WHEEL[pc]
        };
        Self { number, is_major }
    }

    /// Formats compact DJ label (`"8A"`, `"11B"`).
    #[allow(dead_code)] // PR 2 Edit DJ Mix UI
    pub fn label(self) -> String {
        format!("{}{}", self.number, if self.is_major { 'B' } else { 'A' })
    }

    /// Harmonic transition distance (`0` = identical, `1` = perfect Camelot step / relative Maj-Min,
    /// `2` = energy boost / diagonal, `3..=6` = increasing harmonic clash).
    pub fn harmonic_distance(self, other: Self) -> u8 {
        if self == other {
            return 0;
        }
        let a = self.number.clamp(1, 12) as i16;
        let b = other.number.clamp(1, 12) as i16;
        let raw = (a - b).abs();
        let wheel_dist = raw.min(12 - raw) as u8;
        if self.is_major == other.is_major {
            wheel_dist
        } else if wheel_dist == 0 {
            1
        } else {
            (wheel_dist + 1).min(6)
        }
    }

    /// `true` when two keys mix cleanly without dissonance (`distance <= 1`).
    #[allow(dead_code)] // PR 2 Edit DJ Mix UI
    pub fn is_compatible(self, other: Self) -> bool {
        self.harmonic_distance(other) <= 1
    }
}

/// Built-in DJ transition presets (aligned with Spotify Mix vocabulary + club DJ tools).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MixPreset {
    #[default]
    Auto,
    Fade,
    Rise,
    Blend,
    FilterSweep,
    EchoOut,
    JumpCut,
}

impl MixPreset {
    #[allow(dead_code)] // PR 2 Edit DJ Mix preset picker UI
    pub const ALL: [Self; 7] = [
        Self::Auto,
        Self::Fade,
        Self::Rise,
        Self::Blend,
        Self::FilterSweep,
        Self::EchoOut,
        Self::JumpCut,
    ];
}

/// Tempo-synced delay subdivision for the outgoing Echo-Out tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EchoBeatDivision {
    Quarter,
    #[default]
    Half,
    ThreeQuarters,
}

impl EchoBeatDivision {
    /// Computes delay time in seconds clamped inside `[0.12, 0.42]` s so the off-RT
    /// mono-bus Q15 echo buffer never exceeds `~40 KiB` at 48 kHz.
    pub fn delay_secs(self, bpm: Option<f32>) -> f32 {
        let beat_secs = bpm
            .filter(|b| b.is_finite() && *b >= 55.0 && *b <= 210.0)
            .map(|b| 60.0 / b)
            .unwrap_or(0.5); // 120 BPM fallback
        let mult = match self {
            Self::Quarter => 0.25,
            Self::Half => 0.5,
            Self::ThreeQuarters => 0.75,
        };
        (beat_secs * mult).clamp(0.12, 0.42)
    }
}

/// Single control node on a normalized transition curve (`t in [0.0, 1.0]`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub t: f32,
    pub v: f32,
}

impl CurvePoint {
    pub const fn new(t: f32, v: f32) -> Self {
        Self { t, v }
    }
}

/// Piecewise smooth automation curve evaluated at normalized transition progress `t in [0, 1]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutomationCurve {
    pub points: Vec<CurvePoint>,
}

impl AutomationCurve {
    pub fn constant(v: f32) -> Self {
        Self {
            points: vec![CurvePoint::new(0.0, v), CurvePoint::new(1.0, v)],
        }
    }

    pub fn from_points(mut points: Vec<CurvePoint>, min_v: f32, max_v: f32) -> Self {
        for p in &mut points {
            p.t = if p.t.is_finite() {
                p.t.clamp(0.0, 1.0)
            } else {
                0.0
            };
            p.v = if p.v.is_finite() {
                p.v.clamp(min_v, max_v)
            } else {
                min_v
            };
        }
        points.sort_by(|a, b| a.t.total_cmp(&b.t));
        points.truncate(MAX_CURVE_POINTS);
        if points.is_empty() {
            points.push(CurvePoint::new(0.0, min_v));
            points.push(CurvePoint::new(1.0, min_v));
        }
        Self { points }
    }

    /// Evaluates the curve at `t in [0.0, 1.0]` using smooth Hermite interpolation between knots.
    pub fn eval(&self, t: f32, min_v: f32, max_v: f32) -> f32 {
        let tc = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let Some(first) = self.points.first() else {
            return min_v;
        };
        if tc <= first.t || self.points.len() == 1 {
            return first.v.clamp(min_v, max_v);
        }
        for pair in self.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if tc <= b.t {
                let span = (b.t - a.t).max(1e-6);
                let u = ((tc - a.t) / span).clamp(0.0, 1.0);
                // Smoothstep Hermite blend prevents audible corner discontinuities.
                let s = u * u * (3.0 - 2.0 * u);
                return (a.v + (b.v - a.v) * s).clamp(min_v, max_v);
            }
        }
        self.points
            .last()
            .map_or(min_v, |last| last.v.clamp(min_v, max_v))
    }
}

/// Complete customizable DJ transition specification between two adjacent tracks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionSpec {
    #[serde(default)]
    pub preset: MixPreset,
    #[serde(default)]
    pub out_cut_secs: Option<f64>,
    #[serde(default)]
    pub in_cut_secs: Option<f64>,
    #[serde(default = "default_overlap_secs")]
    pub overlap_secs: f32,
    #[serde(default)]
    pub overlap_bars: Option<u8>,
    #[serde(default)]
    pub key_lock: Option<bool>,
    #[serde(default)]
    pub echo_division: EchoBeatDivision,
    pub out_volume: AutomationCurve,
    pub in_volume: AutomationCurve,
    pub out_low: AutomationCurve,
    pub out_mid: AutomationCurve,
    pub out_high: AutomationCurve,
    pub in_low: AutomationCurve,
    pub in_mid: AutomationCurve,
    pub in_high: AutomationCurve,
    pub out_filter: AutomationCurve,
    pub in_filter: AutomationCurve,
    pub out_echo: AutomationCurve,
}

fn default_overlap_secs() -> f32 {
    5.0
}

impl Default for TransitionSpec {
    fn default() -> Self {
        Self::for_preset(MixPreset::Auto, 5.0)
    }
}

impl TransitionSpec {
    /// Builds canonical DJ curves for a given preset and overlap duration.
    pub fn for_preset(preset: MixPreset, overlap_secs: f32) -> Self {
        let overlap = if overlap_secs.is_finite() {
            overlap_secs.clamp(MIN_OVERLAP_SECS, MAX_OVERLAP_SECS)
        } else {
            5.0
        };
        let flat1 = || AutomationCurve::constant(1.0);
        let flat0 = || AutomationCurve::constant(0.0);

        match preset {
            MixPreset::Auto | MixPreset::Fade => Self {
                preset,
                out_cut_secs: None,
                in_cut_secs: None,
                overlap_secs: overlap,
                overlap_bars: None,
                key_lock: None,
                echo_division: EchoBeatDivision::Half,
                out_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.5, std::f32::consts::FRAC_1_SQRT_2),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.0,
                ),
                in_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.5, std::f32::consts::FRAC_1_SQRT_2),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.0,
                ),
                out_low: flat1(),
                out_mid: flat1(),
                out_high: flat1(),
                in_low: flat1(),
                in_mid: flat1(),
                in_high: flat1(),
                out_filter: flat0(),
                in_filter: flat0(),
                out_echo: flat0(),
            },
            MixPreset::Blend => Self {
                // Classic DJ Bass Swap: balanced equal-power mid/high blend prevents vocal/hat
                // buildup while Low swaps tightly across [0.45 .. 0.55] with punchy bass continuity.
                preset,
                out_cut_secs: None,
                in_cut_secs: None,
                overlap_secs: overlap.max(3.0),
                overlap_bars: Some(4),
                key_lock: None,
                echo_division: EchoBeatDivision::Half,
                out_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.50, 0.78),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.0,
                ),
                in_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.50, 0.78),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.0,
                ),
                out_low: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.45, 0.96),
                        CurvePoint::new(0.50, 0.68),
                        CurvePoint::new(0.55, 0.0),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.2,
                ),
                out_mid: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.50, 0.75),
                        CurvePoint::new(1.0, 0.25),
                    ],
                    0.0,
                    1.2,
                ),
                out_high: flat1(),
                in_low: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.45, 0.0),
                        CurvePoint::new(0.50, 0.68),
                        CurvePoint::new(0.55, 1.0),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.2,
                ),
                in_mid: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.30),
                        CurvePoint::new(0.50, 0.75),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.2,
                ),
                in_high: flat1(),
                out_filter: flat0(),
                in_filter: flat0(),
                out_echo: flat0(),
            },
            MixPreset::Rise => Self {
                // Builds upward momentum: outgoing HPF rises into a short echo wash while
                // incoming track opens up from a warm LPF into full impact at t=0.8.
                preset,
                out_cut_secs: None,
                in_cut_secs: None,
                overlap_secs: overlap.max(2.5),
                overlap_bars: Some(4),
                key_lock: None,
                echo_division: EchoBeatDivision::Half,
                out_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.75, 0.55),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.0,
                ),
                in_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.35, 0.65),
                        CurvePoint::new(0.80, 1.0),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.0,
                ),
                out_low: flat1(),
                out_mid: flat1(),
                out_high: flat1(),
                in_low: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.15),
                        CurvePoint::new(0.68, 0.25),
                        CurvePoint::new(0.82, 1.0),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.2,
                ),
                in_mid: flat1(),
                in_high: flat1(),
                out_filter: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.75, 0.58),
                        CurvePoint::new(1.0, 0.78),
                    ],
                    -1.0,
                    1.0,
                ),
                in_filter: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, -0.55),
                        CurvePoint::new(0.70, -0.15),
                        CurvePoint::new(0.85, 0.0),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    -1.0,
                    1.0,
                ),
                out_echo: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.55, 0.0),
                        CurvePoint::new(0.90, 0.42),
                        CurvePoint::new(1.0, 0.50),
                    ],
                    0.0,
                    1.0,
                ),
            },
            MixPreset::FilterSweep => Self {
                // Ideal for tempo-matched tracks with clashing keys: HPF sweeps outgoing track
                // cleanly out while incoming track glides in from mild LPF with zero bass clash.
                preset,
                out_cut_secs: None,
                in_cut_secs: None,
                overlap_secs: overlap.max(2.5),
                overlap_bars: Some(4),
                key_lock: None,
                echo_division: EchoBeatDivision::Half,
                out_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.60, 0.78),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.0,
                ),
                in_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.45, 0.80),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.0,
                ),
                out_low: flat1(),
                out_mid: flat1(),
                out_high: flat1(),
                in_low: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.25, 0.12),
                        CurvePoint::new(0.48, 1.0),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.2,
                ),
                in_mid: flat1(),
                in_high: flat1(),
                out_filter: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.28, 0.42),
                        CurvePoint::new(0.60, 0.64),
                        CurvePoint::new(1.0, 0.85),
                    ],
                    -1.0,
                    1.0,
                ),
                in_filter: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, -0.62),
                        CurvePoint::new(0.65, -0.10),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    -1.0,
                    1.0,
                ),
                out_echo: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.65, 0.25),
                        CurvePoint::new(1.0, 0.35),
                    ],
                    0.0,
                    1.0,
                ),
            },
            MixPreset::EchoOut => Self {
                // Club echo-out wash for large BPM gaps or vocal endings: outgoing dips dry
                // quickly into a warm tempo-synced stereo echo tail while incoming starts clean.
                preset,
                out_cut_secs: None,
                in_cut_secs: None,
                overlap_secs: overlap.clamp(1.8, 6.0),
                overlap_bars: None,
                key_lock: Some(false),
                echo_division: EchoBeatDivision::ThreeQuarters,
                out_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.45, 0.55),
                        CurvePoint::new(0.82, 0.0),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.0,
                ),
                in_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.35, 0.60),
                        CurvePoint::new(0.80, 1.0),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.0,
                ),
                out_low: flat1(),
                out_mid: flat1(),
                out_high: flat1(),
                in_low: flat1(),
                in_mid: flat1(),
                in_high: flat1(),
                out_filter: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.70, 0.38),
                        CurvePoint::new(1.0, 0.55),
                    ],
                    -1.0,
                    1.0,
                ),
                in_filter: flat0(),
                out_echo: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.15),
                        CurvePoint::new(0.45, 0.62),
                        CurvePoint::new(0.85, 0.72),
                        CurvePoint::new(1.0, 0.72),
                    ],
                    0.0,
                    1.0,
                ),
            },
            MixPreset::JumpCut => Self {
                preset,
                out_cut_secs: None,
                in_cut_secs: None,
                overlap_secs: overlap.clamp(MIN_OVERLAP_SECS, 0.75),
                overlap_bars: None,
                key_lock: Some(false),
                echo_division: EchoBeatDivision::Quarter,
                out_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 1.0),
                        CurvePoint::new(0.75, 0.85),
                        CurvePoint::new(1.0, 0.0),
                    ],
                    0.0,
                    1.0,
                ),
                in_volume: AutomationCurve::from_points(
                    vec![
                        CurvePoint::new(0.0, 0.0),
                        CurvePoint::new(0.25, 0.90),
                        CurvePoint::new(1.0, 1.0),
                    ],
                    0.0,
                    1.0,
                ),
                out_low: flat1(),
                out_mid: flat1(),
                out_high: flat1(),
                in_low: flat1(),
                in_mid: flat1(),
                in_high: flat1(),
                out_filter: flat0(),
                in_filter: flat0(),
                out_echo: flat0(),
            },
        }
    }

    /// Compiles this specification into a zero-alloc 65-point real-time lookup table.
    pub fn compile_lut(
        &self,
        out_bpm: Option<f32>,
        static_in_gain_lin: f32,
    ) -> TransitionAutomationLut {
        TransitionAutomationLut::from_spec(self, out_bpm, static_in_gain_lin)
    }
}

/// Instantaneous automation values sampled from [`TransitionAutomationLut`] at `t in [0, 1]`.
#[derive(Debug, Clone, Copy)]
pub struct DeckAutomationSample {
    pub out_vol: f32,
    pub in_vol: f32,
    pub out_low: f32,
    pub out_mid: f32,
    pub out_high: f32,
    pub in_low: f32,
    pub in_mid: f32,
    pub in_high: f32,
    pub out_filter: f32,
    pub in_filter: f32,
    pub out_echo: f32,
}

/// Precompiled 65-point real-time lookup tables (~2.9 KiB) for lock-free, branch-minimal
/// evaluation inside the audio callback thread (`O(1)`, zero trig/exp calls).
#[derive(Debug, Clone)]
pub struct TransitionAutomationLut {
    pub out_vol: [f32; LUT_POINTS],
    pub in_vol: [f32; LUT_POINTS],
    pub out_low: [f32; LUT_POINTS],
    pub out_mid: [f32; LUT_POINTS],
    pub out_high: [f32; LUT_POINTS],
    pub in_low: [f32; LUT_POINTS],
    pub in_mid: [f32; LUT_POINTS],
    pub in_high: [f32; LUT_POINTS],
    pub out_filter: [f32; LUT_POINTS],
    pub in_filter: [f32; LUT_POINTS],
    pub out_echo: [f32; LUT_POINTS],
    pub out_eq_active: bool,
    pub in_eq_active: bool,
    pub out_filter_active: bool,
    pub in_filter_active: bool,
    pub out_echo_active: bool,
    pub echo_delay_secs: f32,
    pub echo_feedback: f32,
    /// Static incoming loudness compensation gain (`[0.5, 2.0]`, ±6 dB) derived from LUFS delta.
    pub static_in_gain_lin: f32,
}

impl TransitionAutomationLut {
    /// Builds a pure equal-power crossfade LUT with all EQ/filter/echo stages bypassed.
    pub fn equal_power(static_in_gain_lin: f32) -> Self {
        let mut out_vol = [0.0f32; LUT_POINTS];
        let mut in_vol = [0.0f32; LUT_POINTS];
        for i in 0..LUT_POINTS {
            let t = i as f32 / (LUT_POINTS - 1) as f32;
            let angle = t * std::f32::consts::FRAC_PI_2;
            out_vol[i] = angle.cos();
            in_vol[i] = angle.sin();
        }
        Self {
            out_vol,
            in_vol,
            out_low: [1.0; LUT_POINTS],
            out_mid: [1.0; LUT_POINTS],
            out_high: [1.0; LUT_POINTS],
            in_low: [1.0; LUT_POINTS],
            in_mid: [1.0; LUT_POINTS],
            in_high: [1.0; LUT_POINTS],
            out_filter: [0.0; LUT_POINTS],
            in_filter: [0.0; LUT_POINTS],
            out_echo: [0.0; LUT_POINTS],
            out_eq_active: false,
            in_eq_active: false,
            out_filter_active: false,
            in_filter_active: false,
            out_echo_active: false,
            echo_delay_secs: 0.25,
            echo_feedback: 0.0,
            static_in_gain_lin: clean_static_gain(static_in_gain_lin),
        }
    }

    pub fn from_spec(spec: &TransitionSpec, out_bpm: Option<f32>, static_in_gain_lin: f32) -> Self {
        let mut out_vol = [0.0f32; LUT_POINTS];
        let mut in_vol = [0.0f32; LUT_POINTS];
        let mut out_low = [1.0f32; LUT_POINTS];
        let mut out_mid = [1.0f32; LUT_POINTS];
        let mut out_high = [1.0f32; LUT_POINTS];
        let mut in_low = [1.0f32; LUT_POINTS];
        let mut in_mid = [1.0f32; LUT_POINTS];
        let mut in_high = [1.0f32; LUT_POINTS];
        let mut out_filter = [0.0f32; LUT_POINTS];
        let mut in_filter = [0.0f32; LUT_POINTS];
        let mut out_echo = [0.0f32; LUT_POINTS];

        let mut out_eq_active = false;
        let mut in_eq_active = false;
        let mut out_filter_active = false;
        let mut in_filter_active = false;
        let mut max_echo = 0.0f32;

        for i in 0..LUT_POINTS {
            let t = i as f32 / (LUT_POINTS - 1) as f32;
            out_vol[i] = spec.out_volume.eval(t, 0.0, 1.0);
            in_vol[i] = spec.in_volume.eval(t, 0.0, 1.0);

            out_low[i] = spec.out_low.eval(t, 0.0, 1.5);
            out_mid[i] = spec.out_mid.eval(t, 0.0, 1.5);
            out_high[i] = spec.out_high.eval(t, 0.0, 1.5);
            if (out_low[i] - 1.0).abs() > 0.01
                || (out_mid[i] - 1.0).abs() > 0.01
                || (out_high[i] - 1.0).abs() > 0.01
            {
                out_eq_active = true;
            }

            in_low[i] = spec.in_low.eval(t, 0.0, 1.5);
            in_mid[i] = spec.in_mid.eval(t, 0.0, 1.5);
            in_high[i] = spec.in_high.eval(t, 0.0, 1.5);
            if (in_low[i] - 1.0).abs() > 0.01
                || (in_mid[i] - 1.0).abs() > 0.01
                || (in_high[i] - 1.0).abs() > 0.01
            {
                in_eq_active = true;
            }

            out_filter[i] = spec.out_filter.eval(t, -1.0, 1.0);
            in_filter[i] = spec.in_filter.eval(t, -1.0, 1.0);
            if out_filter[i].abs() > 0.005 {
                out_filter_active = true;
            }
            if in_filter[i].abs() > 0.005 {
                in_filter_active = true;
            }

            out_echo[i] = spec.out_echo.eval(t, 0.0, 1.0);
            if out_echo[i] > max_echo {
                max_echo = out_echo[i];
            }
        }

        let out_echo_active = max_echo > 0.01;
        let echo_feedback = if out_echo_active {
            (0.42 + max_echo * 0.24).clamp(0.35, 0.68)
        } else {
            0.0
        };

        Self {
            out_vol,
            in_vol,
            out_low,
            out_mid,
            out_high,
            in_low,
            in_mid,
            in_high,
            out_filter,
            in_filter,
            out_echo,
            out_eq_active,
            in_eq_active,
            out_filter_active,
            in_filter_active,
            out_echo_active,
            echo_delay_secs: spec.echo_division.delay_secs(out_bpm),
            echo_feedback,
            static_in_gain_lin: clean_static_gain(static_in_gain_lin),
        }
    }

    #[inline]
    fn sample_arr(arr: &[f32; LUT_POINTS], idx: usize, next: usize, frac: f32) -> f32 {
        arr[idx] + (arr[next] - arr[idx]) * frac
    }

    /// Evaluates all automation parameters at `t in [0.0, 1.0]` in `O(1)` time.
    #[inline]
    pub fn eval(&self, t: f32) -> DeckAutomationSample {
        let tc = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pos = tc * (LUT_POINTS - 1) as f32;
        let idx = (pos as usize).min(LUT_POINTS - 1);
        let next = (idx + 1).min(LUT_POINTS - 1);
        let frac = pos - idx as f32;
        DeckAutomationSample {
            out_vol: Self::sample_arr(&self.out_vol, idx, next, frac),
            in_vol: Self::sample_arr(&self.in_vol, idx, next, frac),
            out_low: Self::sample_arr(&self.out_low, idx, next, frac),
            out_mid: Self::sample_arr(&self.out_mid, idx, next, frac),
            out_high: Self::sample_arr(&self.out_high, idx, next, frac),
            in_low: Self::sample_arr(&self.in_low, idx, next, frac),
            in_mid: Self::sample_arr(&self.in_mid, idx, next, frac),
            in_high: Self::sample_arr(&self.in_high, idx, next, frac),
            out_filter: Self::sample_arr(&self.out_filter, idx, next, frac),
            in_filter: Self::sample_arr(&self.in_filter, idx, next, frac),
            out_echo: Self::sample_arr(&self.out_echo, idx, next, frac),
        }
    }
}

#[inline]
fn clean_static_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

/// Compact (~48 B) cached musical/energy analysis profile for a single track (zero PCM retained).
#[allow(dead_code)] // PR 2 playlist Smart Reorder & mix metadata cache
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackMixMeta {
    pub bpm: Option<f32>,
    pub bpm_confidence: f32,
    pub beat_phase_secs: f64,
    pub bar_phase_secs: f64,
    pub camelot: Option<CamelotKey>,
    pub key_confidence: f32,
    pub lufs_db: Option<f32>,
    pub intro_edge_secs: f64,
    pub outro_edge_secs: f64,
    pub intro_energy: f32,
    pub outro_energy: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camelot_mapping_and_harmonic_distance_match_dj_wheel() {
        let c_maj = CamelotKey::from_pitch_class(0, true);
        let a_min = CamelotKey::from_pitch_class(9, false);
        let g_maj = CamelotKey::from_pitch_class(7, true);
        let f_sharp_maj = CamelotKey::from_pitch_class(6, true);
        assert_eq!(c_maj.label(), "8B");
        assert_eq!(a_min.label(), "8A");
        assert_eq!(g_maj.label(), "9B");
        assert_eq!(f_sharp_maj.label(), "2B");

        assert_eq!(c_maj.harmonic_distance(c_maj), 0);
        assert_eq!(c_maj.harmonic_distance(a_min), 1);
        assert_eq!(c_maj.harmonic_distance(g_maj), 1);
        assert!(c_maj.is_compatible(a_min));
        assert!(c_maj.is_compatible(g_maj));
        assert_eq!(c_maj.harmonic_distance(f_sharp_maj), 6);
        assert!(!c_maj.is_compatible(f_sharp_maj));

        // Wrap-around 12A <-> 1A
        let k12 = CamelotKey::new(12, false);
        let k1 = CamelotKey::new(1, false);
        assert_eq!(k12.harmonic_distance(k1), 1);
    }

    #[test]
    fn blend_preset_activates_eq_and_swaps_bass_at_midpoint() {
        let spec = TransitionSpec::for_preset(MixPreset::Blend, 6.0);
        let lut = spec.compile_lut(Some(124.0), 1.0);
        assert!(lut.out_eq_active && lut.in_eq_active);
        assert!(!lut.out_filter_active && !lut.out_echo_active);

        let start = lut.eval(0.0);
        assert!((start.out_low - 1.0).abs() < 0.01);
        assert!(start.in_low < 0.01);

        let end = lut.eval(0.7);
        assert!(end.out_low < 0.01);
        assert!((end.in_low - 1.0).abs() < 0.01);
    }

    #[test]
    fn echo_out_preset_bounds_delay_and_activates_echo() {
        let spec = TransitionSpec::for_preset(MixPreset::EchoOut, 4.0);
        let lut = spec.compile_lut(Some(128.0), 1.0);
        assert!(lut.out_echo_active);
        assert!(lut.echo_delay_secs >= 0.12 && lut.echo_delay_secs <= 0.42);
        assert!(lut.eval(0.85).out_echo > 0.5);
    }

    #[test]
    fn transition_spec_round_trips_json() {
        let spec = TransitionSpec::for_preset(MixPreset::Rise, 5.5);
        let json = serde_json::to_string(&spec).unwrap();
        let back: TransitionSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back, spec);
    }
}
