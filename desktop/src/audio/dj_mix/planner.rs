// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Smart AutoMix Strategy Selector (`plan_smart_transition`) and Harmonic/BPM/Energy
//! playlist DJ ordering (`smart_reorder_indices` via Greedy + 2-Opt local search).

use crate::audio::dj_mix::analyzer::{WaveMacroCue, WindowAnalysis};
use crate::audio::dj_mix::model::{
    CamelotKey, MixPreset, TrackMixMeta, TransitionAutomationLut, TransitionSpec, MAX_OVERLAP_SECS,
    MIN_OVERLAP_SECS,
};
use crate::audio::transition::{plan_transition, MAX_TEMPO_NUDGE};
use crate::config::TransitionMode;

/// Hard upper bound for 2-Opt playlist reorder to keep runtime `< 5 ms` with zero RAM spike.
const SMART_REORDER_MAX_TRACKS: usize = 500;

/// Complete execution plan produced off-RT and handed to `transition_ctrl` / `DjDeckBusSource`.
#[derive(Debug, Clone)]
pub struct DjTransitionPlan {
    pub out_trigger_remaining_secs: f64,
    pub in_start_secs: f64,
    pub fade_secs: f32,
    pub in_speed_ratio: f32,
    pub use_key_lock: bool,
    pub beat_matched: bool,
    pub matched_bpm: Option<u16>,
    #[allow(dead_code)]
    pub out_camelot: Option<CamelotKey>,
    #[allow(dead_code)]
    pub in_camelot: Option<CamelotKey>,
    #[allow(dead_code)]
    pub chosen_preset: MixPreset,
    pub lut: TransitionAutomationLut,
}

#[allow(dead_code)]
impl DjTransitionPlan {
    /// Returns the static LUFS-derived linear loudness compensation applied to Track B.
    pub fn static_in_gain(&self) -> f32 {
        self.lut.static_in_gain_lin
    }
}

/// Computes static linear gain compensation (`[0.5, 2.0]`, ±6 dB) to match incoming track
/// loudness to outgoing track's **effective** playback loudness (`out_lufs + 20*log10(out_existing_static_gain)`),
/// preventing alternating loud/quiet drift across chained transitions `A -> B -> C`.
pub fn compute_static_loudness_gain(
    out_lufs: Option<f32>,
    in_lufs: Option<f32>,
    out_existing_static_gain: f32,
) -> f32 {
    let (Some(out_db), Some(in_db)) = (out_lufs, in_lufs) else {
        return 1.0;
    };
    if !out_db.is_finite() || !in_db.is_finite() {
        return 1.0;
    }
    let existing = if out_existing_static_gain.is_finite() && out_existing_static_gain > 0.01 {
        out_existing_static_gain.clamp(0.5, 2.0)
    } else {
        1.0
    };
    let effective_out_db = out_db + 20.0 * existing.log10();
    let delta_db = (effective_out_db - in_db).clamp(-6.0, 6.0);
    10.0_f32.powf(delta_db / 20.0).clamp(0.5, 2.0)
}

/// Computes BPM compatibility ratio after `0.5x / 1x / 2x` octave folding (`None` if outside ±6%).
#[allow(dead_code)]
pub fn fold_bpm_ratio(out_bpm: f32, in_bpm: f32) -> Option<f32> {
    if !out_bpm.is_finite() || !in_bpm.is_finite() || out_bpm <= 40.0 || in_bpm <= 40.0 {
        return None;
    }
    [0.5_f32, 1.0_f32, 2.0_f32]
        .into_iter()
        .map(|mult| out_bpm / (in_bpm * mult))
        .min_by(|a, b| (*a - 1.0).abs().total_cmp(&(*b - 1.0).abs()))
        .filter(|r| (*r - 1.0).abs() <= MAX_TEMPO_NUDGE)
}

/// Selects the optimal DJ transition strategy (`MixPreset`, overlap, beat/bar sync, key-lock,
/// and compiled `TransitionAutomationLut`) for `(Track A -> Track B)`.
#[allow(clippy::too_many_arguments)]
pub fn plan_smart_transition(
    mode: TransitionMode,
    user_fade_secs: f32,
    out_dur_secs: f64,
    in_dur_secs: f64,
    out_analysis: Option<&WindowAnalysis>,
    in_analysis: Option<&WindowAnalysis>,
    out_macro: Option<WaveMacroCue>,
    in_macro: Option<WaveMacroCue>,
    custom_spec: Option<&TransitionSpec>,
    default_key_lock: bool,
    out_existing_static_gain: f32,
) -> DjTransitionPlan {
    let static_gain = compute_static_loudness_gain(
        out_analysis.and_then(|o| o.lufs_db),
        in_analysis.and_then(|i| i.lufs_db),
        out_existing_static_gain,
    );

    let out_bpm = out_analysis.and_then(|o| o.beat.bpm);
    let in_bpm = in_analysis.and_then(|i| i.beat.bpm);
    let out_camelot = out_analysis.and_then(|o| o.camelot);
    let in_camelot = in_analysis.and_then(|i| i.camelot);

    // Pure Crossfade mode (no custom override): clean silence-unmodified equal-power LUT
    if mode == TransitionMode::Crossfade && custom_spec.is_none() {
        let base = plan_transition(mode, user_fade_secs, out_dur_secs, in_dur_secs, None, None);
        return DjTransitionPlan {
            out_trigger_remaining_secs: base.out_trigger_remaining_secs,
            in_start_secs: 0.0,
            fade_secs: base.fade_secs,
            in_speed_ratio: 1.0,
            use_key_lock: false,
            beat_matched: false,
            matched_bpm: None,
            out_camelot,
            in_camelot,
            chosen_preset: MixPreset::Fade,
            lut: TransitionAutomationLut::equal_power(static_gain),
        };
    }

    // Start from the core beat/silence timing engine in `transition.rs`
    let base_fade_target = custom_spec
        .map(|s| resolve_spec_overlap_secs(s, out_bpm))
        .unwrap_or(user_fade_secs);
    let base = plan_transition(
        TransitionMode::AutoMix,
        base_fade_target,
        out_dur_secs,
        in_dur_secs,
        out_analysis.map(|o| &o.beat),
        in_analysis.map(|i| &i.beat),
    );

    // Refine trigger/start edges with SoundCloud macro envelope cues when PCM analysis was absent
    let mut out_trigger_rem = base.out_trigger_remaining_secs;
    let mut in_start = base.in_start_secs;
    if out_analysis.is_none() {
        if let Some(m) = out_macro {
            if m.outro_drop_remaining_secs > f64::from(base.fade_secs) {
                let max_rem = (f64::from(base.fade_secs) + 10.0).min(out_dur_secs * 0.35);
                out_trigger_rem = m.outro_drop_remaining_secs.clamp(
                    f64::from(base.fade_secs),
                    max_rem.max(f64::from(base.fade_secs)),
                );
            }
        }
    }
    if in_analysis.is_none() {
        if let Some(m) = in_macro {
            if m.intro_drop_secs > 0.5 && m.intro_drop_secs < in_dur_secs * 0.2 {
                in_start = m.intro_drop_secs.min(6.0);
            }
        }
    }

    // Apply explicit custom cut-out / cut-in offsets from Spotify-style Edit DJ Mix spec
    if let Some(spec) = custom_spec {
        if let Some(cut_out_rem) = spec.out_cut_secs {
            if cut_out_rem.is_finite() {
                let max_rem = (out_dur_secs * 0.45).max(f64::from(base.fade_secs));
                out_trigger_rem = cut_out_rem.clamp(f64::from(MIN_OVERLAP_SECS), max_rem);
            }
        }
        if let Some(cut_in) = spec.in_cut_secs {
            if cut_in.is_finite() {
                let max_in = (in_dur_secs * 0.45).max(0.0);
                in_start = cut_in.clamp(0.0, max_in);
            }
        }
    }

    // Choose strategy preset: honor explicit non-Auto custom spec, else Smart AutoMix selector
    let (chosen_preset, effective_spec) = match custom_spec {
        Some(spec) if spec.preset != MixPreset::Auto => (spec.preset, spec.clone()),
        _ => {
            let preset =
                select_auto_preset(base.beat_matched, base.fade_secs, out_analysis, in_analysis);
            (preset, TransitionSpec::for_preset(preset, base.fade_secs))
        }
    };

    let mut fade_secs = if custom_spec.is_some() {
        resolve_spec_overlap_secs(&effective_spec, out_bpm)
    } else if chosen_preset == MixPreset::JumpCut {
        base.fade_secs.min(0.65)
    } else {
        base.fade_secs
    };
    let safe_out_dur = if out_dur_secs.is_finite() && out_dur_secs > 0.0 {
        out_dur_secs
    } else {
        0.0
    };
    let safe_in_dur = if in_dur_secs.is_finite() && in_dur_secs > 0.0 {
        in_dur_secs
    } else {
        0.0
    };
    let raw_max_fade = (safe_out_dur * 0.35).min(safe_in_dur * 0.35) as f32;
    let max_safe_fade = if raw_max_fade.is_finite() && raw_max_fade > 0.0 {
        raw_max_fade.clamp(MIN_OVERLAP_SECS, MAX_OVERLAP_SECS)
    } else {
        MAX_OVERLAP_SECS
    };
    let clean_fade = if fade_secs.is_finite() {
        fade_secs
    } else {
        MIN_OVERLAP_SECS
    };
    fade_secs = clean_fade.clamp(MIN_OVERLAP_SECS, max_safe_fade);
    if !out_trigger_rem.is_finite() || out_trigger_rem < f64::from(fade_secs) {
        out_trigger_rem = f64::from(fade_secs);
    }

    let allow_tempo_match =
        base.beat_matched && !matches!(chosen_preset, MixPreset::EchoOut | MixPreset::JumpCut);
    let in_speed_ratio = if allow_tempo_match {
        base.in_speed_ratio
    } else {
        1.0
    };
    let use_key_lock = allow_tempo_match
        && (in_speed_ratio - 1.0).abs() > 1e-4
        && effective_spec.key_lock.unwrap_or(default_key_lock);

    let lut = effective_spec.compile_lut(out_bpm.or(in_bpm), static_gain);

    DjTransitionPlan {
        out_trigger_remaining_secs: out_trigger_rem,
        in_start_secs: in_start,
        fade_secs,
        in_speed_ratio,
        use_key_lock,
        beat_matched: allow_tempo_match,
        matched_bpm: allow_tempo_match.then_some(base.matched_bpm).flatten(),
        out_camelot,
        in_camelot,
        chosen_preset,
        lut,
    }
}

fn resolve_spec_overlap_secs(spec: &TransitionSpec, bpm: Option<f32>) -> f32 {
    if let (Some(bars), Some(b)) = (spec.overlap_bars, bpm.filter(|v| *v >= 60.0 && *v <= 200.0)) {
        let secs = f32::from(bars.clamp(1, 16)) * 4.0 * (60.0 / b);
        return secs.clamp(MIN_OVERLAP_SECS, MAX_OVERLAP_SECS);
    }
    spec.overlap_secs.clamp(MIN_OVERLAP_SECS, MAX_OVERLAP_SECS)
}

fn select_auto_preset(
    beat_matched: bool,
    fade_secs: f32,
    out_analysis: Option<&WindowAnalysis>,
    in_analysis: Option<&WindowAnalysis>,
) -> MixPreset {
    if fade_secs < 1.1 {
        return MixPreset::JumpCut;
    }
    let key_dist = match (out_analysis, in_analysis) {
        (Some(o), Some(i)) if o.key_confidence >= 0.40 && i.key_confidence >= 0.40 => o
            .camelot
            .zip(i.camelot)
            .map(|(a, b)| a.harmonic_distance(b)),
        _ => None,
    };
    let out_energy = out_analysis.map_or(0.0, |o| o.mean_energy);
    let in_energy = in_analysis.map_or(0.0, |i| i.mean_energy);

    if beat_matched {
        match key_dist {
            Some(d) if d >= 3 => MixPreset::FilterSweep,
            Some(d) if d <= 1 => MixPreset::Blend,
            _ if in_energy > out_energy * 1.35 + 0.04 => MixPreset::Rise,
            _ => MixPreset::Blend,
        }
    } else if out_energy >= 0.14 {
        // Tempo-incompatible tracks with sustained outro energy mix cleanly via club Echo-Out
        // instead of clashing overlapping kicks.
        MixPreset::EchoOut
    } else {
        MixPreset::Fade
    }
}

/// Pairwise DJ compatibility transition cost (lower = smoother set flow).
#[allow(dead_code)]
pub fn pair_transition_cost(a: &TrackMixMeta, b: &TrackMixMeta) -> f32 {
    let mut cost = 0.0_f32;

    // 1. Harmonic Camelot Wheel distance
    if let (Some(ka), Some(kb)) = (a.camelot, b.camelot) {
        let d = f32::from(ka.harmonic_distance(kb));
        cost += d * 2.2;
    } else {
        cost += 2.5;
    }

    // 2. BPM compatibility (with 0.5x / 1x / 2x octave folding)
    match (a.bpm, b.bpm) {
        (Some(ba), Some(bb)) if ba > 40.0 && bb > 40.0 => {
            let best_gap = [0.5_f32, 1.0, 2.0]
                .into_iter()
                .map(|m| ((ba / (bb * m)) - 1.0).abs())
                .fold(f32::INFINITY, f32::min);
            if best_gap <= MAX_TEMPO_NUDGE {
                cost += best_gap * 25.0;
            } else {
                cost += 2.0 + best_gap * 40.0;
            }
        }
        _ => cost += 3.0,
    }

    // 3. Energy continuity (outro of A -> intro of B)
    let energy_gap = (a.outro_energy - b.intro_energy).abs();
    cost += energy_gap * 3.0;

    cost
}

/// Computes an optimized DJ play order over `metas` using Greedy Nearest-Neighbor followed by
/// bounded 2-Opt local search (`O(N^2)` for `N <= 500`, runs in `< 5 ms`).
///
/// When `anchor_first == true`, index `0` stays pinned as the opening (or currently playing) track.
#[allow(dead_code)]
pub fn smart_reorder_indices(metas: &[TrackMixMeta], anchor_first: bool) -> Vec<usize> {
    let n = metas.len();
    if n <= 2 {
        return (0..n).collect();
    }
    let work_n = n.min(SMART_REORDER_MAX_TRACKS);

    // Phase 1: Greedy nearest neighbor
    let mut visited = vec![false; work_n];
    let mut order = Vec::with_capacity(n);
    let start = if anchor_first {
        0
    } else {
        // Start from the track with the lowest intro energy / median BPM to build set momentum
        (0..work_n)
            .min_by(|&i, &j| metas[i].intro_energy.total_cmp(&metas[j].intro_energy))
            .unwrap_or(0)
    };
    visited[start] = true;
    order.push(start);

    for _ in 1..work_n {
        let cur = *order.last().unwrap();
        let mut best_next = None;
        let mut best_cost = f32::INFINITY;
        for cand in 0..work_n {
            if !visited[cand] {
                let c = pair_transition_cost(&metas[cur], &metas[cand]);
                if c < best_cost {
                    best_cost = c;
                    best_next = Some(cand);
                }
            }
        }
        if let Some(nxt) = best_next {
            visited[nxt] = true;
            order.push(nxt);
        }
    }

    // Phase 2: Bounded 2-Opt refinement (open path; respects pinned index 0 when `anchor_first`)
    let min_i = usize::from(anchor_first);
    let max_passes = 6;
    for _ in 0..max_passes {
        let mut improved = false;
        for i in min_i..work_n.saturating_sub(2) {
            for k in (i + 1)..work_n.saturating_sub(1) {
                let before = pair_transition_cost(&metas[order[i]], &metas[order[i + 1]])
                    + pair_transition_cost(&metas[order[k]], &metas[order[k + 1]]);
                let after = pair_transition_cost(&metas[order[i]], &metas[order[k]])
                    + pair_transition_cost(&metas[order[i + 1]], &metas[order[k + 1]]);
                // Also verify internal reversed segment cost (cost is slightly asymmetric due to outro->intro)
                if after + 1e-4 < before {
                    let old_seg = segment_cost(metas, &order[i..=k + 1]);
                    order[(i + 1)..=k].reverse();
                    let new_seg = segment_cost(metas, &order[i..=k + 1]);
                    if new_seg + 1e-4 < old_seg {
                        improved = true;
                    } else {
                        order[(i + 1)..=k].reverse();
                    }
                }
            }
        }
        if !improved {
            break;
        }
    }

    // Append any tail beyond `SMART_REORDER_MAX_TRACKS` untouched
    for idx in work_n..n {
        order.push(idx);
    }
    order
}

#[allow(dead_code)]
fn segment_cost(metas: &[TrackMixMeta], slice: &[usize]) -> f32 {
    slice
        .windows(2)
        .map(|w| pair_transition_cost(&metas[w[0]], &metas[w[1]]))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::transition::TrackBeatProfile;

    fn make_win(
        bpm: Option<f32>,
        key: Option<CamelotKey>,
        lufs: Option<f32>,
        energy: f32,
    ) -> WindowAnalysis {
        WindowAnalysis {
            beat: TrackBeatProfile {
                bpm,
                confidence: if bpm.is_some() { 0.85 } else { 0.0 },
                anchor_secs: 0.4,
                content_edge_secs: 0.2,
            },
            bar_phase_secs: 0.4,
            camelot: key,
            key_confidence: if key.is_some() { 0.8 } else { 0.0 },
            lufs_db: lufs,
            mean_energy: energy,
        }
    }

    #[test]
    fn smart_planner_selects_blend_for_harmonic_match_and_filter_for_key_clash() {
        let out_w = make_win(
            Some(124.0),
            Some(CamelotKey::new(8, false)),
            Some(-10.0),
            0.25,
        );
        let in_harm = make_win(
            Some(126.0),
            Some(CamelotKey::new(9, false)),
            Some(-13.0),
            0.22,
        );
        let plan = plan_smart_transition(
            TransitionMode::AutoMix,
            6.0,
            210.0,
            195.0,
            Some(&out_w),
            Some(&in_harm),
            None,
            None,
            None,
            true,
            1.0,
        );
        assert_eq!(plan.chosen_preset, MixPreset::Blend);
        assert!(plan.beat_matched && plan.use_key_lock);
        assert!(plan.lut.out_eq_active && plan.lut.in_eq_active);
        // Track B was 3 dB quieter -> static loudness gain boosts it by ~+3 dB (~1.41x)
        assert!((plan.static_in_gain() - 1.4125).abs() < 0.02);

        // Chained A (-10 LUFS) -> B (-16 LUFS, +6 dB gain) -> C (-10 LUFS) must land C near 1.0x!
        let g_b = compute_static_loudness_gain(Some(-10.0), Some(-16.0), 1.0);
        let g_c = compute_static_loudness_gain(Some(-16.0), Some(-10.0), g_b);
        assert!((g_b - 1.995).abs() < 0.02);
        assert!(
            (g_c - 1.0).abs() < 0.02,
            "Chained C gain should stay ~1.0, got {g_c}"
        );

        // Key clash (8A -> 2A, distance 6) at compatible BPM -> FilterSweep
        let in_clash = make_win(
            Some(125.0),
            Some(CamelotKey::new(2, false)),
            Some(-10.0),
            0.22,
        );
        let clash_plan = plan_smart_transition(
            TransitionMode::AutoMix,
            6.0,
            210.0,
            195.0,
            Some(&out_w),
            Some(&in_clash),
            None,
            None,
            None,
            true,
            1.0,
        );
        assert_eq!(clash_plan.chosen_preset, MixPreset::FilterSweep);
        assert!(clash_plan.lut.out_filter_active);
    }

    #[test]
    fn smart_planner_uses_echo_out_when_bpm_incompatible_and_energetic() {
        let out_w = make_win(
            Some(128.0),
            Some(CamelotKey::new(8, false)),
            Some(-10.0),
            0.28,
        );
        let in_w = make_win(
            Some(92.0),
            Some(CamelotKey::new(8, false)),
            Some(-10.0),
            0.20,
        );
        let plan = plan_smart_transition(
            TransitionMode::AutoMix,
            5.0,
            200.0,
            180.0,
            Some(&out_w),
            Some(&in_w),
            None,
            None,
            None,
            true,
            1.0,
        );
        assert_eq!(plan.chosen_preset, MixPreset::EchoOut);
        assert!(!plan.beat_matched);
        assert!(!plan.use_key_lock);
        assert!(plan.lut.out_echo_active);
    }

    #[test]
    fn smart_reorder_reduces_total_set_transition_cost_and_pins_anchor() {
        let metas = vec![
            TrackMixMeta {
                bpm: Some(120.0),
                camelot: Some(CamelotKey::new(8, false)),
                ..Default::default()
            },
            TrackMixMeta {
                bpm: Some(140.0),
                camelot: Some(CamelotKey::new(2, false)),
                ..Default::default()
            },
            TrackMixMeta {
                bpm: Some(122.0),
                camelot: Some(CamelotKey::new(9, false)),
                ..Default::default()
            },
            TrackMixMeta {
                bpm: Some(138.0),
                camelot: Some(CamelotKey::new(3, false)),
                ..Default::default()
            },
            TrackMixMeta {
                bpm: Some(124.0),
                camelot: Some(CamelotKey::new(10, false)),
                ..Default::default()
            },
        ];
        let orig_order: Vec<usize> = (0..metas.len()).collect();
        let orig_cost = segment_cost(&metas, &orig_order);
        let reordered = smart_reorder_indices(&metas, true);
        assert_eq!(reordered[0], 0, "anchor_first must preserve index 0");
        assert_eq!(reordered.len(), metas.len());
        let new_cost = segment_cost(&metas, &reordered);
        assert!(
            new_cost < orig_cost,
            "Expected lower cost: {new_cost} vs {orig_cost}"
        );
    }
}
