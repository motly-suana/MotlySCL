// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Lightweight, zero-PCM-retention AutoMix & equal-power crossfade DSP.
//!
//! Analyzes only bounded head/tail 10 ms RMS energy envelopes (~12 KB temporary buffer,
//! dropped immediately upon return) to trim leading/trailing silence, estimate rhythmic
//! tempo/phase, align beats gently via pitch-fader speed ratio (`<= 6%`), and fall back
//! cleanly to equal-power crossfades when confidence or tempo compatibility is low.

#[cfg(test)]
use std::f32::consts::FRAC_PI_2;

use crate::config::TransitionMode;

pub const MIN_TRACK_SECS_FOR_TRANSITION: f64 = 20.0;
pub const MIN_TRANSITION_SECS: f32 = 1.5;
pub const MAX_TRANSITION_SECS: f32 = 12.0;

const FRAME_SECS: f32 = 0.01;
const LAG_MIN_FRAMES: usize = 34; // ~176.5 BPM
const LAG_MAX_FRAMES: usize = 92; // ~65.2 BPM
const MIN_BEAT_CONFIDENCE: f32 = 0.35;
pub const MAX_TEMPO_NUDGE: f32 = 0.06;

#[derive(Debug, Clone, Copy, Default)]
pub struct TrackBeatProfile {
    pub bpm: Option<f32>,
    pub confidence: f32,
    pub anchor_secs: f32,
    pub content_edge_secs: f32,
}

#[derive(Debug, Clone)]
pub struct TransitionPlan {
    pub fade_secs: f32,
    pub out_trigger_remaining_secs: f64,
    pub in_start_secs: f64,
    pub in_speed_ratio: f32,
    pub beat_matched: bool,
    pub matched_bpm: Option<u16>,
}

/// Equal-power crossfade gains `(out_gain, in_gain)` satisfying `out^2 + in^2 == 1.0`.
#[cfg(test)]
#[inline]
pub fn equal_power_gains(t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let angle = t * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

#[inline]
pub fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smoothly glides an initial tempo-matched ratio back to `1.0` across the fade window.
#[inline]
pub fn glide_speed_ratio(start_ratio: f32, t: f32) -> f32 {
    let s = smoothstep(t);
    start_ratio + (1.0 - start_ratio) * s
}

/// Extracts silence boundary and dominant BPM/phase from precomputed 10 ms RMS frames.
pub fn analyze_envelope_frames(
    rms: &[f32],
    lp_rms: &[f32],
    window_start_secs: f32,
    is_head: bool,
) -> TrackBeatProfile {
    let n = rms.len().min(lp_rms.len());
    if n < 3 {
        return TrackBeatProfile {
            bpm: None,
            confidence: 0.0,
            anchor_secs: window_start_secs,
            content_edge_secs: window_start_secs,
        };
    }

    let peak = rms[..n].iter().copied().fold(0.0f32, f32::max);
    let silence_thresh = (peak * 0.03).max(0.012);

    let content_edge_idx = if is_head {
        let cap_idx = (n.saturating_sub(1)).min(600); // at most 6.0s leading trim
        let mut found = 0usize;
        for i in 0..=cap_idx.saturating_sub(2) {
            if rms[i] >= silence_thresh
                && rms[i + 1] >= silence_thresh
                && rms[i + 2] >= silence_thresh
            {
                found = i;
                break;
            }
        }
        found
    } else {
        let min_idx = n.saturating_sub(1_000); // at most 10.0s trailing trim
        let mut found = n - 1;
        for i in (min_idx + 2..n).rev() {
            if rms[i] >= silence_thresh
                && rms[i - 1] >= silence_thresh
                && rms[i - 2] >= silence_thresh
            {
                found = i;
                break;
            }
        }
        found
    };
    let content_edge_secs = window_start_secs + content_edge_idx as f32 * FRAME_SECS;

    // Need enough rhythmic span (~3s) for reliable autocorrelation.
    if n <= LAG_MAX_FRAMES + 40 {
        return TrackBeatProfile {
            bpm: None,
            confidence: 0.0,
            anchor_secs: content_edge_secs,
            content_edge_secs,
        };
    }

    let mut flux = vec![0.0f32; n];
    for i in 1..n {
        flux[i] = (lp_rms[i] - lp_rms[i - 1]).max(0.0);
    }

    let mut raw_scores = [0.0f32; LAG_MAX_FRAMES + 1];
    let mut best_lag = 0usize;
    let mut best_raw = 0.0f32;
    let mut best_weighted = 0.0f32;
    let mut score_sum = 0.0f32;
    let mut lag_count = 0usize;

    for lag in LAG_MIN_FRAMES..=LAG_MAX_FRAMES {
        let overlap = n - lag;
        if overlap < 32 {
            continue;
        }
        let mut acc = 0.0f32;
        for i in lag..n {
            acc += flux[i] * flux[i - lag];
        }
        let raw = acc / overlap as f32;
        raw_scores[lag] = raw;
        score_sum += raw;
        lag_count += 1;

        let cand_bpm = 60.0 / (lag as f32 * FRAME_SECS);
        // Gentle prior around 115 BPM resolves exact 2x subharmonic ties cleanly.
        let tempo_prior = 1.0 - ((cand_bpm - 115.0).abs() / 400.0);
        let weighted = raw * tempo_prior;
        if weighted > best_weighted {
            best_weighted = weighted;
            best_raw = raw;
            best_lag = lag;
        }
    }

    let avg_score = if lag_count > 0 {
        score_sum / lag_count as f32
    } else {
        0.0
    };
    let ratio = if avg_score > 1e-10 {
        best_raw / avg_score
    } else {
        0.0
    };
    let confidence = ((ratio - 1.3) / 2.2).clamp(0.0, 1.0);

    if best_lag == 0 || confidence < MIN_BEAT_CONFIDENCE {
        return TrackBeatProfile {
            bpm: None,
            confidence,
            anchor_secs: content_edge_secs,
            content_edge_secs,
        };
    }

    // 3-point parabolic interpolation around `best_lag` removes the 10 ms frame quantization
    // grid (e.g. resolving 128.0 BPM = 46.875 frames instead of snapping to 47 -> 127.66 BPM).
    let refined_lag = if best_lag > LAG_MIN_FRAMES && best_lag < LAG_MAX_FRAMES {
        let y_prev = raw_scores[best_lag - 1];
        let y_curr = raw_scores[best_lag];
        let y_next = raw_scores[best_lag + 1];
        let denom = 2.0 * (y_prev - 2.0 * y_curr + y_next);
        if denom < -1e-12 {
            let delta = ((y_prev - y_next) / denom).clamp(-0.5, 0.5);
            (best_lag as f32 + delta).max(LAG_MIN_FRAMES as f32)
        } else {
            best_lag as f32
        }
    } else {
        best_lag as f32
    };

    let bpm = (60.0 / (refined_lag * FRAME_SECS)).clamp(BPM_MIN_SAFE, BPM_MAX_SAFE);

    // Find strongest beat phase within [0..ceil(refined_lag)] at 0.5-frame (5 ms) resolution,
    // stepping along the fractional `refined_lag` grid so phase never drifts across a 14 s
    // window at non-integer tempos (e.g. 128 BPM -> 46.875 frames).
    let mut best_phase = 0.0_f32;
    let mut best_phase_score = -1.0_f32;
    let phase_steps = ((refined_lag * 2.0).ceil() as usize).clamp(1, n.saturating_mul(2));
    for p2 in 0..phase_steps {
        let phase = p2 as f32 * 0.5;
        let mut sum = 0.0_f32;
        let mut step = 0usize;
        loop {
            let idx = (phase + step as f32 * refined_lag).round() as usize;
            if idx >= n {
                break;
            }
            sum += flux[idx];
            step += 1;
        }
        if sum > best_phase_score {
            best_phase_score = sum;
            best_phase = phase;
        }
    }

    let anchor_secs = if is_head {
        let edge = content_edge_idx as f32;
        // Allow up to 1.5 frames (15 ms) leading tolerance so a kick whose rising flux edge
        // sits right at `content_edge_idx` is anchored cleanly instead of skipping a full beat.
        let mut k = ((edge - 1.5 - best_phase) / refined_lag).ceil().max(0.0);
        let mut pos = best_phase + k * refined_lag;
        if pos < edge - 1.5 {
            k += 1.0;
            pos = best_phase + k * refined_lag;
        }
        let clamped_pos = pos.max(edge);
        if clamped_pos > edge + refined_lag || clamped_pos >= n as f32 {
            content_edge_secs
        } else {
            window_start_secs + clamped_pos * FRAME_SECS
        }
    } else {
        let edge = content_edge_idx as f32;
        let pos = if edge >= best_phase {
            let k = ((edge - best_phase) / refined_lag).floor();
            (best_phase + k * refined_lag).min(edge)
        } else {
            edge
        };
        window_start_secs + pos * FRAME_SECS
    };

    TrackBeatProfile {
        bpm: Some(bpm),
        confidence,
        anchor_secs,
        content_edge_secs,
    }
}

const BPM_MIN_SAFE: f32 = 60.0;
const BPM_MAX_SAFE: f32 = 180.0;

/// Computes the exact crossfade / AutoMix timing plan given outgoing tail & incoming head profiles.
pub fn plan_transition(
    mode: TransitionMode,
    configured_fade_secs: f32,
    out_duration_secs: f64,
    in_duration_secs: f64,
    out_tail: Option<&TrackBeatProfile>,
    in_head: Option<&TrackBeatProfile>,
) -> TransitionPlan {
    let clean_fade = if configured_fade_secs.is_finite() {
        configured_fade_secs.clamp(MIN_TRANSITION_SECS, MAX_TRANSITION_SECS)
    } else {
        5.0
    };
    let max_allowed = ((out_duration_secs * 0.25)
        .min(in_duration_secs * 0.25)
        .min(clean_fade as f64)
        .max(1.0)) as f32;

    if !matches!(mode, TransitionMode::AutoMix) {
        return TransitionPlan {
            fade_secs: max_allowed,
            out_trigger_remaining_secs: max_allowed as f64,
            in_start_secs: 0.0,
            in_speed_ratio: 1.0,
            beat_matched: false,
            matched_bpm: None,
        };
    }

    let out_end = out_tail
        .map(|p| f64::from(p.content_edge_secs))
        .unwrap_or(out_duration_secs)
        .clamp((out_duration_secs - 10.0).max(0.0), out_duration_secs);
    let max_in_skip = 6.0_f64.min(in_duration_secs * 0.15);
    let in_silence_start = in_head
        .map(|p| f64::from(p.content_edge_secs))
        .unwrap_or(0.0)
        .clamp(0.0, max_in_skip);

    if let (Some(tail), Some(head)) = (out_tail, in_head) {
        if let (Some(out_bpm), Some(in_bpm)) = (tail.bpm, head.bpm) {
            if tail.confidence >= MIN_BEAT_CONFIDENCE && head.confidence >= MIN_BEAT_CONFIDENCE {
                let candidates = [in_bpm, in_bpm * 2.0, in_bpm * 0.5];
                let mut best_ratio = 1.0f32;
                let mut best_err = f32::INFINITY;
                for cand in candidates {
                    if cand > 20.0 {
                        let ratio = out_bpm / cand;
                        let err = (ratio - 1.0).abs();
                        if err < best_err {
                            best_err = err;
                            best_ratio = ratio;
                        }
                    }
                }

                if best_err <= MAX_TEMPO_NUDGE {
                    let beat_period = 60.0 / out_bpm;
                    let raw_beats = (max_allowed / beat_period).round().max(2.0);
                    let bar_beats = ((raw_beats / 4.0).round().max(1.0)) * 4.0;
                    let bar_secs = bar_beats * beat_period;
                    let snapped_secs = if (bar_secs - max_allowed).abs() <= max_allowed * 0.25
                        && bar_secs <= max_allowed * 1.15
                    {
                        bar_secs
                    } else {
                        raw_beats * beat_period
                    };
                    let max_fade = (max_allowed * 1.15).max(1.0);
                    let min_fade = MIN_TRANSITION_SECS.min(max_fade);
                    let fade_secs = snapped_secs.clamp(min_fade, max_fade);

                    let target_out_start = (out_end - f64::from(fade_secs)).max(0.0);
                    let k = ((f64::from(tail.anchor_secs) - target_out_start) / f64::from(beat_period))
                        .round();
                    let snapped_out_start =
                        (f64::from(tail.anchor_secs) - k * f64::from(beat_period)).max(0.0);
                    let max_remaining = (f64::from(fade_secs) + 10.0).min(out_duration_secs * 0.4);
                    let trigger_remaining = (out_duration_secs - snapped_out_start)
                        .clamp(f64::from(fade_secs), max_remaining.max(f64::from(fade_secs)));

                    let in_start_secs = f64::from(head.anchor_secs).clamp(0.0, max_in_skip);

                    return TransitionPlan {
                        fade_secs,
                        out_trigger_remaining_secs: trigger_remaining,
                        in_start_secs,
                        in_speed_ratio: best_ratio.clamp(1.0 - MAX_TEMPO_NUDGE, 1.0 + MAX_TEMPO_NUDGE),
                        beat_matched: true,
                        matched_bpm: Some(out_bpm.round().max(1.0) as u16),
                    };
                }
            }
        }
    }

    // Fallback: clean silence-trimmed equal-power crossfade without tempo stretching.
    let target_out_start = (out_end - f64::from(max_allowed)).max(0.0);
    let max_remaining = (f64::from(max_allowed) + 10.0).min(out_duration_secs * 0.4);
    let trigger_remaining = (out_duration_secs - target_out_start)
        .clamp(f64::from(max_allowed), max_remaining.max(f64::from(max_allowed)));

    TransitionPlan {
        fade_secs: max_allowed,
        out_trigger_remaining_secs: trigger_remaining,
        in_start_secs: in_silence_start,
        in_speed_ratio: 1.0,
        beat_matched: false,
        matched_bpm: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_beat_frames(len: usize, silence_prefix: usize, period: usize) -> (Vec<f32>, Vec<f32>) {
        let mut rms = vec![0.0f32; len];
        let mut lp = vec![0.0f32; len];
        for i in silence_prefix..len {
            rms[i] = 0.25;
            if (i - silence_prefix).is_multiple_of(period) {
                lp[i] = 0.9;
                rms[i] = 0.8;
            } else {
                lp[i] = 0.1;
            }
        }
        (rms, lp)
    }

    #[test]
    fn equal_power_preserves_constant_energy() {
        assert_eq!(equal_power_gains(0.0), (1.0, 0.0));
        let (end_out, end_in) = equal_power_gains(1.0);
        assert!(end_out.abs() < 1e-5);
        assert!((end_in - 1.0).abs() < 1e-5);

        for step in 0..=10 {
            let t = step as f32 / 10.0;
            let (o, i) = equal_power_gains(t);
            let energy = o * o + i * i;
            assert!((energy - 1.0).abs() < 1e-5, "t={t} energy={energy}");
        }
    }

    #[test]
    fn envelope_analyzer_detects_120_bpm_and_leading_silence() {
        let (rms, lp) = synthetic_beat_frames(1400, 150, 50); // 1.5s silence, 120 BPM (500ms)
        let profile = analyze_envelope_frames(&rms, &lp, 0.0, true);
        let bpm = profile.bpm.expect("120 BPM should be detected");
        assert!((bpm - 120.0).abs() <= 2.0, "detected bpm={bpm}");
        assert!(profile.confidence >= MIN_BEAT_CONFIDENCE);
        assert!((profile.content_edge_secs - 1.5).abs() <= 0.05);
        assert!((profile.anchor_secs - 1.5).abs() <= 0.05);
    }

    #[test]
    fn parabolic_lag_interpolation_resolves_non_integer_128_bpm_accurately() {
        // 128.0 BPM -> 46.875 frames at 10 ms/frame. Integer lag quantization snaps to 47
        // (127.66 BPM) or 46 (130.43 BPM); parabolic interpolation should land within ±0.25 BPM
        // and lock the downbeat anchor accurately across a 14 s window.
        let len = 1400usize;
        let period = 60.0_f32 / (128.0 * FRAME_SECS); // 46.875
        let first_beat = 150.0_f32;
        let mut rms = vec![0.0_f32; len];
        let mut lp = vec![0.0_f32; len];
        for i in 150..len {
            rms[i] = 0.25;
            lp[i] = 0.10;
        }
        let mut pos = first_beat;
        while pos < (len - 3) as f32 {
            let c = pos.round() as usize;
            let start = c.saturating_sub(2).max(150);
            let end = (c + 4).min(len);
            for j in start..end {
                let d = (j as f32 - pos) / 0.85_f32;
                let amp = (-0.5_f32 * d * d).exp();
                lp[j] += 0.80 * amp;
                rms[j] += 0.55 * amp;
            }
            pos += period;
        }
        let profile = analyze_envelope_frames(&rms, &lp, 0.0, true);
        let bpm = profile.bpm.expect("128 BPM should be detected");
        assert!(
            (bpm - 128.0).abs() <= 0.25,
            "expected parabolic BPM near 128.0, got {bpm}"
        );
        assert!(profile.confidence >= MIN_BEAT_CONFIDENCE);
        assert!(
            (profile.anchor_secs - 1.50).abs() <= 0.03,
            "expected anchor near 1.50s, got {}",
            profile.anchor_secs
        );
    }

    #[test]
    fn automix_matches_compatible_tempos_with_octave_folding() {
        let tail = TrackBeatProfile {
            bpm: Some(124.0),
            confidence: 0.85,
            anchor_secs: 178.0,
            content_edge_secs: 180.0,
        };
        let head = TrackBeatProfile {
            bpm: Some(120.0),
            confidence: 0.85,
            anchor_secs: 1.0,
            content_edge_secs: 0.8,
        };
        let plan = plan_transition(
            TransitionMode::AutoMix,
            5.0,
            182.0,
            200.0,
            Some(&tail),
            Some(&head),
        );
        assert!(plan.beat_matched);
        assert!((plan.in_speed_ratio - (124.0 / 120.0)).abs() < 0.005);
        assert!((plan.in_start_secs - 1.0).abs() < 0.05);

        // Half-time track (62 BPM) should fold 2x to match 124 BPM closely.
        let half_head = TrackBeatProfile {
            bpm: Some(62.0),
            confidence: 0.85,
            anchor_secs: 0.5,
            content_edge_secs: 0.4,
        };
        let folded = plan_transition(
            TransitionMode::AutoMix,
            5.0,
            182.0,
            200.0,
            Some(&tail),
            Some(&half_head),
        );
        assert!(folded.beat_matched);
        assert!((folded.in_speed_ratio - 1.0).abs() < 0.02);
    }

    #[test]
    fn automix_falls_back_cleanly_for_incompatible_tempos_or_noise() {
        let tail = TrackBeatProfile {
            bpm: Some(90.0),
            confidence: 0.9,
            anchor_secs: 176.0,
            content_edge_secs: 179.0,
        };
        let head = TrackBeatProfile {
            bpm: Some(140.0),
            confidence: 0.9,
            anchor_secs: 1.2,
            content_edge_secs: 1.2,
        };
        let plan = plan_transition(
            TransitionMode::AutoMix,
            5.0,
            182.0,
            200.0,
            Some(&tail),
            Some(&head),
        );
        assert!(!plan.beat_matched);
        assert!((plan.in_speed_ratio - 1.0).abs() < 1e-6);
        assert!((plan.in_start_secs - 1.2).abs() < 1e-4);

        // Flat unstructured envelope -> confidence below threshold -> no false BPM.
        let flat_rms = vec![0.25f32; 1400];
        let flat_lp = vec![0.1f32; 1400];
        let noise_prof = analyze_envelope_frames(&flat_rms, &flat_lp, 0.0, true);
        assert!(noise_prof.bpm.is_none());
    }

    #[test]
    fn crossfade_mode_ignores_bpm_and_clamps_short_tracks() {
        let plan = plan_transition(
            TransitionMode::Crossfade,
            8.0,
            24.0,
            24.0,
            None,
            None,
        );
        assert!(!plan.beat_matched);
        assert!((plan.fade_secs - 6.0).abs() < 1e-4);
        assert!((plan.in_start_secs - 0.0).abs() < 1e-6);
        assert!((plan.in_speed_ratio - 1.0).abs() < 1e-6);
    }

    #[test]
    fn short_track_and_tiny_envelope_never_panic() {
        let tiny = analyze_envelope_frames(&[0.2, 0.3], &[0.1, 0.2], 0.0, true);
        assert!(tiny.bpm.is_none());

        let tail = TrackBeatProfile {
            bpm: Some(120.0),
            confidence: 0.9,
            anchor_secs: 175.0,
            content_edge_secs: 179.0,
        };
        let head = TrackBeatProfile {
            bpm: Some(120.0),
            confidence: 0.9,
            anchor_secs: 0.5,
            content_edge_secs: 0.1,
        };
        let plan = plan_transition(
            TransitionMode::AutoMix,
            5.0,
            180.0,
            3.0,
            Some(&tail),
            Some(&head),
        );
        assert!(plan.fade_secs >= 1.0 && plan.fade_secs <= 1.5);
    }
}
