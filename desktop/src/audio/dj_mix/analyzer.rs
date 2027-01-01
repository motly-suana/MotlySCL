// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-PCM-retention streaming musical analyzer for Smart AutoMix & Edit DJ Mix:
//! - Multi-band BPM + beat/bar phase grid (`<180 Hz` kick + `200–2500 Hz` onset flux)
//! - 12-bin Goertzel Chromagram (4× downsampled, 3 octaves C2–B4) + Krumhansl-Schmuckler
//!   Major/Minor template matching -> DJ **Camelot Wheel** key (`1A`..`12B`)
//! - ITU-R BS.1770 2-stage K-weighted integrated loudness proxy (`LUFS`)
//! - Silence/energy boundary detection & SoundCloud waveform macro-envelope cue extraction
//! - Supports BOTH finalized cached/local files AND live partial `.part` prefix snapshots.

use std::f64::consts::TAU;
use std::path::Path;

use rodio::Source;

use crate::audio::biquad::KWeightingFilter;
use crate::audio::decode::{open_analysis_source, open_prefix_analysis_source};
use crate::audio::dj_mix::model::{CamelotKey, TrackMixMeta};
use crate::audio::transition::{
    analyze_envelope_frames, TrackBeatProfile, MIN_TRACK_SECS_FOR_TRANSITION,
};

const ANALYSIS_WINDOW_SECS: f64 = 14.0;
const FRAME_SECS: f64 = 0.01; // 10 ms RMS/flux frames
const MAX_ANALYSIS_FRAMES: usize = 1_600;
const CHROMA_DOWNSAMPLE: usize = 4;
const CHROMA_WIN_LEN: usize = 1_024;
const LUFS_GATE_MEAN_SQ: f64 = 1e-5; // ~-50 dBFS active frame gate

/// Krumhansl-Schmuckler perceptual key profiles (12 pitch classes starting at tonic = 0).
const KS_MAJOR: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KS_MINOR: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// Full streaming analysis result for either the head or tail window of a track.
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowAnalysis {
    pub beat: TrackBeatProfile,
    pub bar_phase_secs: f64,
    pub camelot: Option<CamelotKey>,
    pub key_confidence: f32,
    pub lufs_db: Option<f32>,
    pub mean_energy: f32,
}

impl WindowAnalysis {
    // Used by Edit DJ Mix / Smart Reorder cache (PR 2) and unit tests.
    #[allow(dead_code)]
    pub fn into_track_meta(head: Option<&Self>, tail: Option<&Self>) -> TrackMixMeta {
        let primary_bpm = tail
            .and_then(|t| t.beat.bpm.map(|b| (b, t.beat.confidence)))
            .or_else(|| head.and_then(|h| h.beat.bpm.map(|b| (b, h.beat.confidence))));
        let (bpm, bpm_confidence) = match (
            head.and_then(|h| h.beat.bpm.map(|b| (b, h.beat.confidence))),
            tail.and_then(|t| t.beat.bpm.map(|b| (b, t.beat.confidence))),
        ) {
            (Some((hb, hc)), Some((tb, tc))) => {
                if hc >= tc {
                    (Some(hb), hc)
                } else {
                    (Some(tb), tc)
                }
            }
            _ => match primary_bpm {
                Some((b, c)) => (Some(b), c),
                None => (None, 0.0),
            },
        };

        let (camelot, key_confidence) = match (
            head.and_then(|h| h.camelot.map(|k| (k, h.key_confidence))),
            tail.and_then(|t| t.camelot.map(|k| (k, t.key_confidence))),
        ) {
            (Some((hk, hc)), Some((tk, tc))) => {
                if hc >= tc {
                    (Some(hk), hc)
                } else {
                    (Some(tk), tc)
                }
            }
            (Some((k, c)), None) | (None, Some((k, c))) => (Some(k), c),
            (None, None) => (None, 0.0),
        };

        let lufs_db = match (head.and_then(|h| h.lufs_db), tail.and_then(|t| t.lufs_db)) {
            (Some(a), Some(b)) => Some(0.5 * (a + b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };

        TrackMixMeta {
            bpm,
            bpm_confidence,
            beat_phase_secs: head.map_or(0.0, |h| f64::from(h.beat.anchor_secs)),
            bar_phase_secs: head.map_or(0.0, |h| h.bar_phase_secs),
            camelot,
            key_confidence,
            lufs_db,
            intro_edge_secs: head.map_or(0.0, |h| f64::from(h.beat.content_edge_secs)),
            outro_edge_secs: tail.map_or(0.0, |t| f64::from(t.beat.content_edge_secs)),
            intro_energy: head.map_or(0.0, |h| h.mean_energy),
            outro_energy: tail.map_or(0.0, |t| t.mean_energy),
        }
    }
}

/// Macro structural cues extracted from a SoundCloud waveform bar slice (zero decode cost).
#[derive(Debug, Clone, Copy, Default)]
pub struct WaveMacroCue {
    /// Seconds from track start where intro energy crosses into full body energy.
    pub intro_drop_secs: f64,
    /// Seconds from track end where outro energy drops below body energy.
    pub outro_drop_remaining_secs: f64,
    #[allow(dead_code)]
    pub body_energy: f32,
}

/// Analyzes the first `<= 14 s` of a cached or local audio file (zero PCM retention).
pub fn analyze_head_rich(path: &Path) -> Option<WindowAnalysis> {
    let source = open_analysis_source(path, 0.0)?;
    analyze_source_rich(source, 0.0, false)
}

/// Analyzes the first `<= 14 s` of a partially prefetched `.part` file snapshot (`0..byte_cap`).
pub fn analyze_head_prefix_rich(part_path: &Path, byte_cap: u64) -> Option<WindowAnalysis> {
    let source = open_prefix_analysis_source(part_path, byte_cap)?;
    analyze_source_rich(source, 0.0, false)
}

/// Analyzes the final `<= 14 s` of a cached or local audio file (zero PCM retention).
pub fn analyze_tail_rich(path: &Path, duration_secs: f64) -> Option<WindowAnalysis> {
    if !duration_secs.is_finite() || duration_secs < MIN_TRACK_SECS_FOR_TRANSITION {
        return None;
    }
    let start = (duration_secs - ANALYSIS_WINDOW_SECS).max(0.0);
    let source = open_analysis_source(path, start)?;
    analyze_source_rich(source, start, true)
}

/// Streaming single-pass analysis of an audio `Source` window (up to 14 s).
/// Retains **zero** PCM samples; temporary buffers total `< 32 KiB` and drop before return.
pub fn analyze_source_rich(
    mut source: Box<dyn Source<Item = f32> + Send>,
    window_start_secs: f64,
    is_tail: bool,
) -> Option<WindowAnalysis> {
    let ch = source.channels().get().max(1) as usize;
    let sr = source.sample_rate().get().max(8_000) as usize;
    let frames_per_bin = ((sr as f64) * FRAME_SECS).round().max(32.0) as usize;
    let max_in_frames = ((sr as f64) * ANALYSIS_WINDOW_SECS).round() as usize;

    let cap = MAX_ANALYSIS_FRAMES.min(1420);
    let mut rms_frames = Vec::with_capacity(cap);
    let mut fused_onset = Vec::with_capacity(cap);

    // 1-pole LP @ 180 Hz (kick/bass) and 1-pole LP @ 2400 Hz (mid onset band = lp2400 - lp180)
    let alpha_low = 1.0 - (-TAU * 180.0 / sr as f64).exp();
    let alpha_mid_hi = 1.0 - (-TAU * 2_400.0 / sr as f64).exp();
    let mut lp_low = 0.0_f64;
    let mut lp_mid_hi = 0.0_f64;

    let mut k_weight = KWeightingFilter::new(sr as u32);
    let mut k_sq_sum = 0.0_f64;
    let mut k_active_frames = 0_u64;
    let mut bin_k_sq = 0.0_f64;

    // 4x downsampled Goertzel chromagram accumulator (~4 KiB working slice) with
    // once-per-analysis Hann window & 36-semitone Goertzel coefficient LUTs (~5,900x fewer cos()).
    let ds_rate = sr as f64 / CHROMA_DOWNSAMPLE as f64;
    let goertzel_lut = GoertzelChromaLut::new(ds_rate);
    let mut ds_acc = 0.0_f64;
    let mut ds_count = 0usize;
    let mut chroma_buf = Vec::with_capacity(CHROMA_WIN_LEN);
    let mut chroma_totals = [0.0_f64; 12];
    let mut chroma_windows = 0u32;

    let mut sum_sq = 0.0_f64;
    let mut sum_lp_sq = 0.0_f64;
    let mut sum_mid_sq = 0.0_f64;
    let mut bin_count = 0usize;
    let mut total_frames = 0usize;

    while total_frames < max_in_frames && rms_frames.len() < MAX_ANALYSIS_FRAMES {
        let Some(first) = source.next() else {
            break;
        };
        let first_f = if first.is_finite() { first } else { 0.0 };
        let (l, r, mono) = if ch == 1 {
            (first_f, first_f, f64::from(first_f))
        } else {
            let mut acc = f64::from(first_f);
            let mut second_f = first_f;
            for idx in 1..ch {
                let s = source.next().unwrap_or(0.0);
                let sf = if s.is_finite() { s } else { 0.0 };
                if idx == 1 {
                    second_f = sf;
                }
                acc += f64::from(sf);
            }
            (first_f, second_f, acc / ch as f64)
        };

        lp_low += alpha_low * (mono - lp_low);
        lp_mid_hi += alpha_mid_hi * (mono - lp_mid_hi);
        let mid_band = lp_mid_hi - lp_low;

        sum_sq += mono * mono;
        sum_lp_sq += lp_low * lp_low;
        sum_mid_sq += mid_band * mid_band;

        let (kl, kr) = k_weight.process_stereo(l, r);
        // ITU-R BS.1770-4 stereo power sum (unit channel weights g_L = g_R = 1.0).
        bin_k_sq += kl * kl + kr * kr;

        // Downsample 4x into Goertzel window for Camelot key detection
        ds_acc += mono;
        ds_count += 1;
        if ds_count == CHROMA_DOWNSAMPLE {
            chroma_buf.push((ds_acc / CHROMA_DOWNSAMPLE as f64) as f32);
            ds_acc = 0.0;
            ds_count = 0;
            if chroma_buf.len() == CHROMA_WIN_LEN {
                if goertzel_lut.accumulate(&mut chroma_buf, &mut chroma_totals) {
                    chroma_windows += 1;
                }
                chroma_buf.clear();
            }
        }

        bin_count += 1;
        total_frames += 1;
        if bin_count >= frames_per_bin {
            let inv = 1.0 / bin_count as f64;
            rms_frames.push((sum_sq * inv).sqrt() as f32);
            // Fuse kick-dominant low band (75%) + mid onset band (25%) directly without 2 extra Vecs.
            let lo = (sum_lp_sq * inv).sqrt() as f32;
            let mid = (sum_mid_sq * inv).sqrt() as f32;
            fused_onset.push(lo * 0.75 + mid * 0.25);
            let mean_k = bin_k_sq * inv;
            if mean_k >= LUFS_GATE_MEAN_SQ {
                k_sq_sum += mean_k;
                k_active_frames += 1;
            }
            sum_sq = 0.0;
            sum_lp_sq = 0.0;
            sum_mid_sq = 0.0;
            bin_k_sq = 0.0;
            bin_count = 0;
        }
    }

    if rms_frames.len() < 80 {
        return None;
    }

    let beat = analyze_envelope_frames(
        &rms_frames,
        &fused_onset,
        window_start_secs as f32,
        !is_tail,
    );
    let bar_phase_secs = estimate_bar_phase(&rms_frames, &beat, window_start_secs, is_tail);
    let (camelot, key_confidence) = if chroma_windows >= 2 {
        match_krumhansl_camelot(&chroma_totals)
    } else {
        (None, 0.0)
    };
    let lufs_db = if k_active_frames >= 20 {
        let mean_sq = (k_sq_sum / k_active_frames as f64).max(1e-12);
        let lufs = (-0.691 + 10.0 * mean_sq.log10()) as f32;
        lufs.is_finite().then(|| lufs.clamp(-48.0, 0.0))
    } else {
        None
    };
    let mean_energy = rms_frames.iter().copied().sum::<f32>() / rms_frames.len().max(1) as f32;

    Some(WindowAnalysis {
        beat,
        bar_phase_secs,
        camelot,
        key_confidence,
        lufs_db,
        mean_energy,
    })
}

/// Precomputed Hann window + 36-semitone (`C2..=B4`) Goertzel coefficients for one
/// `analyze_source_rich` pass (0 heap, ~4.3 KiB stack, ~5,900x fewer `cos()` calls).
struct GoertzelChromaLut {
    hann: [f32; CHROMA_WIN_LEN],
    coeffs: [Option<(usize, f64)>; 36],
    valid: bool,
}

impl GoertzelChromaLut {
    fn new(sample_rate: f64) -> Self {
        let mut hann = [0.0_f32; CHROMA_WIN_LEN];
        let inv_n_minus_1 = 1.0 / (CHROMA_WIN_LEN - 1) as f64;
        for (i, slot) in hann.iter_mut().enumerate() {
            *slot = (0.5 - 0.5 * (TAU * i as f64 * inv_n_minus_1).cos()) as f32;
        }
        let valid = sample_rate >= 2_000.0;
        let mut coeffs = [None; 36];
        if valid {
            for (idx, slot) in coeffs.iter_mut().enumerate() {
                let midi = 36u32 + idx as u32;
                let freq = 440.0 * 2.0_f64.powf((midi as f64 - 69.0) / 12.0);
                if freq < sample_rate * 0.45 {
                    let omega = TAU * freq / sample_rate;
                    *slot = Some(((midi % 12) as usize, 2.0 * omega.cos()));
                }
            }
        }
        Self {
            hann,
            coeffs,
            valid,
        }
    }

    /// Evaluates 36 Goertzel pitch bins (`C2..=B4`, folded into 12 pitch classes) on a single
    /// downsampled block in-place. Returns `false` if block energy is below noise floor.
    fn accumulate(&self, block: &mut [f32], chroma: &mut [f64; 12]) -> bool {
        let n = block.len();
        if !self.valid || n != CHROMA_WIN_LEN {
            return false;
        }
        let energy: f64 = block.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
        if energy / (n as f64) < 1e-5 {
            return false;
        }
        // Apply Hann window ONCE per window instead of 36x inside the pitch loop.
        for (sample, &w) in block.iter_mut().zip(self.hann.iter()) {
            *sample *= w;
        }
        for &(pc, coeff) in self.coeffs.iter().flatten() {
            let mut s_prev = 0.0_f64;
            let mut s_prev2 = 0.0_f64;
            for &sample in block.iter() {
                let s = f64::from(sample) + coeff * s_prev - s_prev2;
                s_prev2 = s_prev;
                s_prev = s;
            }
            let power = (s_prev * s_prev + s_prev2 * s_prev2 - coeff * s_prev * s_prev2).max(0.0);
            chroma[pc] += power.sqrt();
        }
        true
    }
}

/// Correlates a 12-bin chroma histogram against Krumhansl-Schmuckler Major & Minor templates,
/// returning `(Some(CamelotKey), confidence)` when discrimination exceeds noise floor.
pub fn match_krumhansl_camelot(chroma: &[f64; 12]) -> (Option<CamelotKey>, f32) {
    let sum: f64 = chroma.iter().sum();
    if !sum.is_finite() || sum <= 1e-9 {
        return (None, 0.0);
    }
    let mut norm = [0.0_f64; 12];
    for i in 0..12 {
        norm[i] = chroma[i] / sum;
    }

    let mut best_r = -2.0_f64;
    let mut second_r = -2.0_f64;
    let mut best_pc = 0u8;
    let mut best_major = true;

    for pc in 0..12usize {
        for (is_major, tmpl) in [(true, &KS_MAJOR), (false, &KS_MINOR)] {
            let r = pearson_corr_rotated(&norm, tmpl, pc);
            if r > best_r {
                second_r = best_r;
                best_r = r;
                best_pc = pc as u8;
                best_major = is_major;
            } else if r > second_r {
                second_r = r;
            }
        }
    }

    if best_r < 0.30 {
        return (None, 0.0);
    }
    let margin = (best_r - second_r).max(0.0);
    let confidence = ((best_r - 0.25) * 0.75 + margin * 2.5).clamp(0.0, 1.0) as f32;
    (
        Some(CamelotKey::from_pitch_class(best_pc, best_major)),
        confidence,
    )
}

fn pearson_corr_rotated(chroma: &[f64; 12], tmpl: &[f64; 12], tonic: usize) -> f64 {
    let mut mean_x = 0.0;
    let mut mean_y = 0.0;
    for i in 0..12 {
        mean_x += chroma[(tonic + i) % 12];
        mean_y += tmpl[i];
    }
    mean_x /= 12.0;
    mean_y /= 12.0;

    let mut num = 0.0;
    let mut den_x = 0.0;
    let mut den_y = 0.0;
    for i in 0..12 {
        let dx = chroma[(tonic + i) % 12] - mean_x;
        let dy = tmpl[i] - mean_y;
        num += dx * dy;
        den_x += dx * dx;
        den_y += dy * dy;
    }
    let denom = (den_x * den_y).sqrt();
    if denom <= 1e-12 {
        0.0
    } else {
        num / denom
    }
}

/// Estimates which of the 4 beat positions (`0..4`) carries the strongest downbeat energy.
fn estimate_bar_phase(
    rms_frames: &[f32],
    beat: &TrackBeatProfile,
    window_start_secs: f64,
    is_tail: bool,
) -> f64 {
    let anchor = f64::from(beat.anchor_secs);
    let Some(bpm) = beat.bpm.filter(|b| *b >= 60.0 && *b <= 200.0) else {
        return anchor;
    };
    let beat_secs = 60.0 / f64::from(bpm);
    let beat_frames = (beat_secs / FRAME_SECS).round().max(10.0) as usize;
    let n = rms_frames.len();
    let rel_anchor = (anchor - window_start_secs).max(0.0);
    let base_idx = if is_tail {
        ((rel_anchor / FRAME_SECS).round() as usize).min(n)
    } else {
        (rel_anchor / FRAME_SECS).round() as usize
    };

    let mut best_slot = 0usize;
    let mut best_score = -1.0_f64;
    for slot in 0..4usize {
        let mut score = 0.0_f64;
        let mut count = 0usize;
        let mut idx = base_idx + slot * beat_frames;
        while idx < n {
            score += f64::from(rms_frames[idx]);
            count += 1;
            idx += beat_frames * 4;
        }
        let avg = if count > 0 { score / count as f64 } else { 0.0 };
        if avg > best_score {
            best_score = avg;
            best_slot = slot;
        }
    }
    anchor + best_slot as f64 * beat_secs
}

/// Extracts macro intro/outro energy drop cues from SoundCloud waveform bar heights (`0..=255`).
#[allow(dead_code)]
pub fn analyze_wave_macro_envelope(bars: &[u8], duration_secs: f64) -> WaveMacroCue {
    if bars.len() < 16 || !duration_secs.is_finite() || duration_secs <= 10.0 {
        return WaveMacroCue::default();
    }
    let n = bars.len();
    // O(N) zero-heap histogram median over middle 60% of the track
    let mid_start = n / 5;
    let mid_end = (n * 4) / 5;
    let mid_slice = &bars[mid_start..mid_end];
    let mut hist = [0u32; 256];
    for &b in mid_slice {
        hist[usize::from(b)] += 1;
    }
    let target_rank = (mid_slice.len() / 2) as u32;
    let mut acc = 0u32;
    let mut median_u8 = 0u8;
    for (val, &cnt) in hist.iter().enumerate() {
        acc += cnt;
        if acc > target_rank {
            median_u8 = val as u8;
            break;
        }
    }
    let median = f32::from(median_u8) / 255.0;
    if median < 0.05 {
        return WaveMacroCue::default();
    }

    let sec_per_bar = duration_secs / n as f64;
    // Intro drop: first point in first 20% reaching >= 60% of body median for 2 consecutive bars
    let intro_thresh = (median * 0.60 * 255.0) as u8;
    let mut intro_bar = 0usize;
    for i in 0..mid_start.saturating_sub(1) {
        if bars[i] >= intro_thresh && bars[i + 1] >= intro_thresh {
            intro_bar = i;
            break;
        }
    }

    // Outro drop: scan backwards from end over final 25% to find where body energy drops < 45%.
    // Initialize to `outro_scan_limit` so an outro that is quiet across the entire final quarter
    // reports the full quiet window instead of `0.0`.
    let outro_thresh = (median * 0.45 * 255.0) as u8;
    let outro_scan_limit = (n * 3) / 4;
    let mut last_full_bar = outro_scan_limit;
    for i in (outro_scan_limit..n).rev() {
        if bars[i] >= outro_thresh {
            last_full_bar = i;
            break;
        }
    }

    WaveMacroCue {
        intro_drop_secs: (intro_bar as f64 * sec_per_bar).min(24.0),
        outro_drop_remaining_secs: ((n.saturating_sub(1).saturating_sub(last_full_bar)) as f64
            * sec_per_bar)
            .min(28.0),
        body_energy: median,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZero;

    fn chord_source(
        freqs_hz: &[f64],
        sr: u32,
        secs: f64,
        amp: f32,
    ) -> Box<dyn Source<Item = f32> + Send> {
        let frames = (sr as f64 * secs) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        let scale = amp / freqs_hz.len().max(1) as f32;
        for i in 0..frames {
            let t = i as f64 / sr as f64;
            let mut v = 0.0_f32;
            for &f in freqs_hz {
                v += (TAU * f * t).sin() as f32 * scale;
            }
            samples.push(v);
            samples.push(v);
        }
        Box::new(rodio::buffer::SamplesBuffer::new(
            NonZero::new(2).unwrap(),
            NonZero::new(sr).unwrap(),
            samples,
        ))
    }

    #[test]
    fn detects_c_major_and_a_minor_camelot_keys_and_lufs() {
        // C Major triad (C3, E3, G3, C4) -> Camelot 8B
        let c_src = chord_source(&[130.81, 164.81, 196.00, 261.63], 44_100, 4.0, 0.4);
        let c_res = analyze_source_rich(c_src, 0.0, false).expect("analysis should succeed");
        assert_eq!(c_res.camelot, Some(CamelotKey::new(8, true)));
        assert!(c_res.key_confidence > 0.35);
        assert!(c_res.lufs_db.is_some_and(|db| db > -25.0 && db < -5.0));

        // A Minor triad (A2, C3, E3, A3) -> Camelot 8A
        let a_src = chord_source(&[110.00, 130.81, 164.81, 220.00], 44_100, 4.0, 0.4);
        let a_res = analyze_source_rich(a_src, 0.0, false).expect("analysis should succeed");
        assert_eq!(a_res.camelot, Some(CamelotKey::new(8, false)));
    }

    #[test]
    fn detects_synthetic_124_bpm_kick_grid() {
        let sr = 44_100usize;
        let secs = 10.0;
        let frames = (sr as f64 * secs) as usize;
        let beat_period = (sr as f64 * 60.0 / 124.0) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let phase = i % beat_period;
            let env = if phase < 2_200 {
                (-(phase as f64) / 600.0).exp() as f32
            } else {
                0.02
            };
            let s = (TAU * 65.0 * i as f64 / sr as f64).sin() as f32 * env * 0.7;
            samples.push(s);
            samples.push(s);
        }
        let src: Box<dyn Source<Item = f32> + Send> = Box::new(rodio::buffer::SamplesBuffer::new(
            NonZero::new(2).unwrap(),
            NonZero::new(sr as u32).unwrap(),
            samples,
        ));
        let res = analyze_source_rich(src, 0.0, false).expect("kick grid analysis");
        let bpm = res.beat.bpm.expect("BPM should be detected");
        assert!((bpm - 124.0).abs() <= 2.5, "Expected ~124 BPM, got {bpm}");
    }

    #[test]
    fn wave_macro_envelope_finds_intro_and_outro_drops() {
        let mut bars = vec![200u8; 256];
        for b in &mut bars[0..16] {
            *b = 30; // quiet 15s intro on 240s track
        }
        for b in &mut bars[230..256] {
            *b = 40; // quiet ~24s outro
        }
        let cue = analyze_wave_macro_envelope(&bars, 240.0);
        assert!(cue.intro_drop_secs > 10.0 && cue.intro_drop_secs < 20.0);
        assert!(cue.outro_drop_remaining_secs > 18.0 && cue.outro_drop_remaining_secs <= 28.0);

        // An outro quiet across the entire scanned final quarter must report a full quiet drop, not 0.
        let mut quiet_outro = vec![200u8; 256];
        for b in &mut quiet_outro[192..256] {
            *b = 20;
        }
        let cue_quiet = analyze_wave_macro_envelope(&quiet_outro, 240.0);
        assert!(
            cue_quiet.outro_drop_remaining_secs >= 27.5,
            "Expected capped ~28s outro drop for fully quiet last quarter, got {}",
            cue_quiet.outro_drop_remaining_secs
        );
    }
}
