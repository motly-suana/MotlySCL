// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Pure Apple Music Lyrics Stage choreography, geometry, and timing math.
//!
//! Zero GPU / `egui::Painter` side effects so stage layout, duet alignment,
//! overlapping multi-vocal activation, tucked backing-vocal spacing, interlude
//! detection, and depth-focus curves can be unit-tested deterministically.

use egui::{pos2, Pos2, Rect};

use crate::api::lyrics::{LyricLine, SINGER_BOTH, SINGER_OPPOSITE};

pub(crate) const BASE_FONT_SIZE: f32 = 26.0;
pub(crate) const BG_FONT_SIZE: f32 = 18.0;
/// Active lead renders at exact 1:1 native atlas scale for razor-sharp typography.
pub(crate) const MAX_DEPTH_SCALE: f32 = 1.00;
/// Calm uniform inactive lead scale for multi-voice duets (`0.97× -> 1.00×`), preventing
/// alternating Left/Right columns from pumping wider and narrower on every line change.
pub(crate) const DUET_INACTIVE_LEAD_SCALE: f32 = 0.97;
pub(crate) const LEAD_WORD_FLOAT_PX: f32 = 1.5;
pub(crate) const BG_WORD_FLOAT_PX: f32 = 1.8;
pub(crate) const DUET_WRAP_RATIO: f32 = 0.80;
pub(crate) const ROW_PAD_X: f32 = 12.0;
pub(crate) const FOCAL_ANCHOR_RATIO: f32 = 0.36;
pub(crate) const LEAD_IN_SECS: f64 = 0.14;
pub(crate) const LEAD_LINGER_SECS: f64 = 0.35;
pub(crate) const OVERLAP_LINGER_SECS: f64 = 0.16;
pub(crate) const BG_LINGER_SECS: f64 = 0.18;
pub(crate) const INTERLUDE_MIN_GAP_SECS: f64 = 5.0;
pub(crate) const MAX_OVERLAP_LOOKBACK: usize = 4;
/// Unified exponential glide rate (`rad/s`) shared by master `ScrollArea` travel,
/// per-row monotonic waterfall trails, and stepped queue scaling so scroll + zoom +
/// brightness arrive together in one choreography (`t_80 ≈ 146 ms`, aligned with `LEAD_IN_SECS`).
pub(crate) const LYRICS_SCROLL_RATE: f32 = 11.0;
/// Maximum elastic vertical trail (logical px) a lower row may lag behind the master
/// `ScrollArea` during forward auto-scroll. Bounds visual waterfall depth; adjacent row
/// non-overlap is preserved independently by monotonic per-row lag ordering (`lag[i] <= lag[i+1]`).
pub(crate) const MAX_CASCADE_LAG_PX: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LyricAlign {
    /// Left-aligned primary side (narrowed to `DUET_WRAP_RATIO` in duets, full width in solo/RTL).
    Left,
    /// Right-aligned opposite duet voice (`DUET_WRAP_RATIO`, `Align::RIGHT`).
    Right,
    /// Full-width left-aligned unison / group chorus (`SINGER_BOTH` / `v1000`, Apple Music native).
    LeftFull,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowSpacing {
    pub pad_top: f32,
    pub pad_bot: f32,
    pub gap_after: f32,
}

/// Resolves horizontal stage alignment for `lines[idx]`.
///
/// - Non-duet tracks and RTL lines always stay `LyricAlign::Left`.
/// - Background vocals without an explicit `singer` inherit the nearest preceding
///   lead vocal within 4 rows and `<= 8.0s` so tucked ad-libs stay anchored under
///   their parent singer.
pub(crate) fn resolve_row_align(
    lines: &[LyricLine],
    idx: usize,
    has_duet: bool,
    is_rtl: bool,
) -> LyricAlign {
    if !has_duet || is_rtl {
        return LyricAlign::Left;
    }
    let Some(line) = lines.get(idx) else {
        return LyricAlign::Left;
    };

    let mut singer = line.singer;
    if line.is_background && singer.is_none() {
        let start = idx.saturating_sub(4);
        for parent in lines[start..idx].iter().rev() {
            if !parent.is_background && (line.time_secs - parent.time_secs).abs() <= 8.0 {
                singer = parent.singer;
                break;
            }
        }
    }

    match singer {
        Some(SINGER_OPPOSITE) => LyricAlign::Right,
        Some(SINGER_BOTH) => LyricAlign::LeftFull,
        _ => LyricAlign::Left,
    }
}

/// Computes the wrap width for a lyric row so duet sides leave a crisp 20% visual
/// corridor while unison (`SINGER_BOTH` / `LeftFull`) and solo tracks span full width,
/// never exceeding `safe_wrap_w` even in ultra-narrow columns.
#[inline]
pub(crate) fn resolve_row_wrap_width(safe_wrap_w: f32, align: LyricAlign, has_duet: bool) -> f32 {
    let cap = safe_wrap_w.max(24.0);
    if !has_duet {
        return cap;
    }
    match align {
        LyricAlign::Left | LyricAlign::Right => (cap * DUET_WRAP_RATIO).max(24.0).min(cap),
        LyricAlign::LeftFull => cap,
    }
}

/// Computes constant vertical padding and trailing gap for `lines[idx]`.
///
/// Backing vocals tuck tightly beneath their temporally paired lead vocal (`pad_bot: 3.0,
/// gap_after: 1.0` on the lead, `pad_top: 2.0, pad_bot: 5.0` on the backing row — leaving
/// 6.0 px clearance above the `-1.8 px` backing word float while keeping zero downward
/// expansion at `MAX_DEPTH_SCALE = 1.00`).
pub(crate) fn resolve_row_spacing(lines: &[LyricLine], idx: usize) -> RowSpacing {
    let Some(cur) = lines.get(idx) else {
        return RowSpacing {
            pad_top: 10.0,
            pad_bot: 10.0,
            gap_after: 12.0,
        };
    };
    let next_is_tucked_bg = lines.get(idx + 1).is_some_and(|n| {
        n.is_background
            && (n.time_secs - cur.time_secs).abs() <= 8.0
            && n.time_secs - finite_line_end_secs(cur) < INTERLUDE_MIN_GAP_SECS
    });
    if cur.is_background {
        RowSpacing {
            pad_top: 2.0,
            pad_bot: 5.0,
            gap_after: if next_is_tucked_bg { 2.0 } else { 14.0 },
        }
    } else if next_is_tucked_bg {
        RowSpacing {
            pad_top: 10.0,
            pad_bot: 3.0,
            gap_after: 1.0,
        }
    } else {
        RowSpacing {
            pad_top: 10.0,
            pad_bot: 10.0,
            gap_after: 12.0,
        }
    }
}

/// Shared natural vocal duration estimate for untimed lines (keeps `finite_line_end_secs`
/// and `karaoke_line_progress_cached` 100% consistent on both lead and backing rows).
#[inline]
pub(crate) fn natural_line_duration_secs(line: &LyricLine) -> f64 {
    if line.is_background {
        (line.text.chars().count() as f64 * 0.13).clamp(1.8, 5.0)
    } else {
        (line.text.chars().count() as f64 * 0.13).clamp(2.8, 7.5)
    }
}

/// Returns the explicit end timestamp of `line` when upstream provided either `end_secs`
/// or word-level durations; returns `None` for plain line-timed LRC rows.
pub(crate) fn explicit_line_end_secs(line: &LyricLine) -> Option<f64> {
    if let Some(end) = line
        .end_secs
        .filter(|&e| e.is_finite() && e > line.time_secs + 0.05)
    {
        return Some(end);
    }
    if let Some(last) = line.words.last() {
        let w_end = last.time_secs + last.duration_secs;
        if w_end.is_finite() && w_end > line.time_secs + 0.05 {
            return Some(w_end);
        }
    }
    None
}

/// Returns a guaranteed finite end timestamp for any lyric line (including background rows
/// whose upstream omitted `duration`), preventing untimed background vocals from staying
/// active or holding 60fps pacing indefinitely.
pub(crate) fn finite_line_end_secs(line: &LyricLine) -> f64 {
    if let Some(end) = explicit_line_end_secs(line) {
        return end;
    }
    line.time_secs + natural_line_duration_secs(line)
}

/// Returns the authoritative end timestamp for a lead vocal row:
/// - Explicit word/line end timestamp when provided (`LyricsPlus` / `YRC` / `lyricsfile` / Enhanced LRC).
/// - For plain line-timed LRC without explicit ends: stays seamlessly active up to the next
///   lead's lead-in during consecutive singing, and falls back to `natural_line_duration_secs`
///   before long instrumental interludes or on the final outro line so finished lines never
///   remain stuck bright indefinitely.
pub(crate) fn lead_line_end_secs(lines: &[LyricLine], idx: usize) -> f64 {
    let Some(line) = lines.get(idx) else {
        return 0.0;
    };
    if let Some(end) = explicit_line_end_secs(line) {
        return end;
    }
    let natural_dur = natural_line_duration_secs(line);
    let natural_end = line.time_secs + natural_dur;
    if let Some(next_t) = next_lead_time_after(lines, idx) {
        // Align seamlessly with `INTERLUDE_MIN_GAP_SECS`: consecutive plain-LRC lines stay
        // lit right up to the next lead's entry whenever no interlude dots would appear.
        if next_t - natural_end < INTERLUDE_MIN_GAP_SECS {
            return (next_t - LEAD_IN_SECS).max(line.time_secs + 0.1);
        }
    }
    natural_end
}

/// Snaps a logical coordinate or amplitude to the nearest exact physical pixel boundary,
/// keeping 1:1 glyphs crisp on 100%, 125%, 150%, and 200% Windows/Linux/macOS displays.
#[inline]
pub(crate) fn snap_to_pixel(val: f32, pixels_per_point: f32) -> f32 {
    let ppp = pixels_per_point.max(0.25);
    (val * ppp).round() / ppp
}

/// Resolves the primary focal line index for auto-scroll targeting (prefers lead vocals,
/// falling back to the eligible background line with the greatest timestamp if only
/// background vocals have begun).
pub(crate) fn resolve_focal_index(lines: &[LyricLine], effective_pos: f64) -> Option<usize> {
    lines
        .iter()
        .rposition(|l| !l.is_background && l.time_secs <= effective_pos + LEAD_IN_SECS)
        .or_else(|| {
            let mut best: Option<(usize, f64)> = None;
            for (idx, line) in lines.iter().enumerate() {
                if line.time_secs <= effective_pos + LEAD_IN_SECS
                    && best.is_none_or(|(_, best_t)| line.time_secs >= best_t)
                {
                    best = Some((idx, line.time_secs));
                }
            }
            best.map(|(idx, _)| idx)
        })
}

/// O(1) inline check determining whether `lines[idx]` is actively singing at `effective_pos`.
///
/// - Background rows glow strictly within their `[time_secs - LEAD_IN_SECS, finite_end + BG_LINGER_SECS]` window.
/// - The focal lead row is always active.
/// - Up to `MAX_OVERLAP_LOOKBACK` preceding lead rows remain active in parallel ONLY when
///   they carry explicit end timestamps (`explicit_line_end_secs`) that still cover `effective_pos`
///   — guaranteeing ordinary LRC never produces false overlaps while duet/word-timed tracks
///   can glow and sweep simultaneously.
pub(crate) fn is_line_active_at(
    lines: &[LyricLine],
    idx: usize,
    focal_idx: Option<usize>,
    effective_pos: f64,
) -> bool {
    let Some(line) = lines.get(idx) else {
        return false;
    };
    if line.is_background {
        effective_pos + LEAD_IN_SECS >= line.time_secs
            && effective_pos <= finite_line_end_secs(line) + BG_LINGER_SECS
    } else if focal_idx == Some(idx) {
        effective_pos + LEAD_IN_SECS >= line.time_secs
            && effective_pos <= lead_line_end_secs(lines, idx) + LEAD_LINGER_SECS
    } else if focal_idx.is_some_and(|f| idx < f && f - idx <= MAX_OVERLAP_LOOKBACK) {
        explicit_line_end_secs(line).is_some_and(|end| {
            effective_pos + LEAD_IN_SECS >= line.time_secs
                && effective_pos <= end + OVERLAP_LINGER_SECS
        })
    } else {
        false
    }
}

/// Returns `true` when `line` has already passed and should render with past-line dimming.
///
/// - Active rows are never past.
/// - Background rows become past only after their finite end timestamp so upcoming
///   non-monotonic child rows at `idx < focal_idx` stay at upcoming opacity.
/// - Lead rows require both `idx < focal_idx` AND having reached their start boundary
///   (`time_secs <= effective_pos + LEAD_IN_SECS`) so a future parent lead isn't dimmed
///   as past when an earlier-starting backing child temporarily holds `focal_idx`.
pub(crate) fn is_line_past_at(
    line: &LyricLine,
    idx: usize,
    focal_idx: Option<usize>,
    effective_pos: f64,
    is_active: bool,
) -> bool {
    if is_active {
        return false;
    }
    if line.is_background {
        effective_pos > finite_line_end_secs(line)
    } else {
        focal_idx.is_some_and(|f| idx <= f) && line.time_secs <= effective_pos + LEAD_IN_SECS
    }
}

/// Blends karaoke unsung-glyph opacity multiplier continuously between `1.0` (`act_t = 0`,
/// matching inactive row alpha with zero dark-dip flicker on activation or alpha flash on exit)
/// and `0.54` (`act_t = 1`, sitting cleanly at/above the `dist == 1` upcoming alpha `0.52`
/// while preserving crisp contrast against `1.00` sung glyphs).
#[inline]
pub(crate) fn karaoke_unsung_ratio(act_t: f32) -> f32 {
    (1.0 - 0.46 * act_t.clamp(0.0, 1.0)).clamp(0.54, 1.0)
}

/// Finds the start timestamp of the next lead vocal strictly after `lines[idx]`.
pub(crate) fn next_lead_time_after(lines: &[LyricLine], idx: usize) -> Option<f64> {
    let cur_t = lines.get(idx)?.time_secs;
    lines
        .iter()
        .skip(idx + 1)
        .find(|l| !l.is_background && l.time_secs > cur_t + 0.05)
        .map(|l| l.time_secs)
}

/// Detects an active instrumental intro or mid-song interlude (`>= 5.0s`) and returns
/// `(upcoming_line_idx, progress_0_to_1)` for subtle 3-dot breathing indicator rendering.
///
/// Performs a full order-agnostic O(N) scan so parent-child non-monotonic background vocals,
/// preceding long backing vocals, and detached echoes never produce false or missed interludes.
pub(crate) fn active_interlude_progress(
    lines: &[LyricLine],
    effective_pos: f64,
) -> Option<(usize, f32)> {
    if lines.is_empty() {
        return None;
    }

    let mut earliest: Option<(usize, f64, bool)> = None;
    let mut last_ended: Option<f64> = None;
    let mut next_upcoming: Option<(usize, f64, bool)> = None;

    for (idx, line) in lines.iter().enumerate() {
        let end = finite_line_end_secs(line);
        // Never display instrumental dots while any lead or backing vocal is actively singing.
        if effective_pos + LEAD_IN_SECS >= line.time_secs && effective_pos <= end + BG_LINGER_SECS {
            return None;
        }

        if earliest.is_none_or(|(_, t, is_bg)| {
            line.time_secs < t - 1e-6
                || ((line.time_secs - t).abs() <= 1e-6 && !line.is_background && is_bg)
        }) {
            earliest = Some((idx, line.time_secs, line.is_background));
        }

        if line.time_secs <= effective_pos {
            last_ended = Some(last_ended.map_or(end, |prev| prev.max(end)));
        } else if next_upcoming.is_none_or(|(_, t, is_bg)| {
            line.time_secs < t - 1e-6
                || ((line.time_secs - t).abs() <= 1e-6 && !line.is_background && is_bg)
        }) {
            next_upcoming = Some((idx, line.time_secs, line.is_background));
        }
    }

    let Some(cur_end) = last_ended else {
        let (first_idx, t0, _) = earliest?;
        if t0.is_finite()
            && t0 >= INTERLUDE_MIN_GAP_SECS
            && effective_pos >= 0.4
            && effective_pos < t0 - 0.25
        {
            let frac = ((effective_pos - 0.4) / (t0 - 0.65).max(0.5)).clamp(0.0, 1.0) as f32;
            return Some((first_idx, frac));
        }
        return None;
    };

    let (next_idx, next_start, _) = next_upcoming?;
    let gap = next_start - cur_end;
    if gap >= INTERLUDE_MIN_GAP_SECS
        && effective_pos >= cur_end + 0.35
        && effective_pos < next_start - 0.25
    {
        let frac =
            ((effective_pos - cur_end - 0.35) / (gap - 0.60).max(0.5)).clamp(0.0, 1.0) as f32;
        return Some((next_idx, frac));
    }
    None
}

/// Computes exact wall-clock seconds until the next lyric boundary (line entry,
/// background vocal exit, overlapping lead exit, or interlude dot onset) so unfocused
/// playback sleeps cleanly with zero dead-zone stalls and full non-monotonic bg safety.
pub(crate) fn next_lyric_wake_secs(
    lines: &[LyricLine],
    focal_idx: Option<usize>,
    effective_pos: f64,
    speed: f32,
    karaoke_on: bool,
) -> Option<f64> {
    const WAKE_PAST_EPS: f64 = 0.005;
    let rate = f64::from(speed.clamp(0.5, 2.0));
    let mut soonest = f64::INFINITY;
    let mut last_ended: Option<f64> = None;
    let mut next_start: Option<f64> = None;
    let mut earliest_start: Option<f64> = None;

    for (idx, line) in lines.iter().enumerate() {
        let enter_at = (line.time_secs - LEAD_IN_SECS).max(0.0);
        if effective_pos < enter_at {
            soonest = soonest.min((enter_at - effective_pos) + WAKE_PAST_EPS);
        }
        if line.is_background {
            let exit_at = finite_line_end_secs(line) + BG_LINGER_SECS;
            if effective_pos + LEAD_IN_SECS >= line.time_secs && effective_pos <= exit_at {
                soonest = soonest.min((exit_at - effective_pos) + WAKE_PAST_EPS);
            }
        } else if focal_idx == Some(idx) {
            let exit_at = lead_line_end_secs(lines, idx) + LEAD_LINGER_SECS;
            if effective_pos + LEAD_IN_SECS >= line.time_secs && effective_pos <= exit_at {
                soonest = soonest.min((exit_at - effective_pos) + WAKE_PAST_EPS);
            }
        } else if focal_idx.is_some_and(|f| idx < f && f - idx <= MAX_OVERLAP_LOOKBACK) {
            if let Some(end) = explicit_line_end_secs(line) {
                let exit_at = end + OVERLAP_LINGER_SECS;
                if effective_pos <= exit_at {
                    soonest = soonest.min((exit_at - effective_pos) + WAKE_PAST_EPS);
                }
            }
        }

        if karaoke_on {
            earliest_start = Some(earliest_start.map_or(line.time_secs, |e| e.min(line.time_secs)));
            if line.time_secs <= effective_pos {
                let end = finite_line_end_secs(line);
                last_ended = Some(last_ended.map_or(end, |prev| prev.max(end)));
            } else {
                next_start =
                    Some(next_start.map_or(line.time_secs, |prev| prev.min(line.time_secs)));
            }
        }
    }

    if karaoke_on {
        if let Some(cur_end) = last_ended {
            if let Some(ns) = next_start {
                if ns - cur_end >= INTERLUDE_MIN_GAP_SECS {
                    let dots_start = cur_end + 0.35;
                    if effective_pos < dots_start {
                        soonest = soonest.min((dots_start - effective_pos) + WAKE_PAST_EPS);
                    }
                }
            }
        } else if let Some(t0) = earliest_start {
            if t0 >= INTERLUDE_MIN_GAP_SECS && effective_pos < 0.4 {
                soonest = soonest.min((0.4 - effective_pos) + WAKE_PAST_EPS);
            }
        }
    }

    soonest
        .is_finite()
        .then(|| (soonest / rate).clamp(0.02, 5.0))
}

#[inline]
pub(crate) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-5 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Computes smooth vertical edge dissolve `0.0..=1.0` for any vertex screen Y inside `viewport`.
#[inline]
pub(crate) fn vertical_edge_dissolve(y: f32, viewport: Rect) -> f32 {
    let h = viewport.height().max(120.0);
    let top_zone = (h * 0.22).clamp(48.0, 130.0);
    let bot_zone = (h * 0.26).clamp(60.0, 155.0);
    let top_fade = smoothstep(viewport.top() + 2.0, viewport.top() + top_zone, y);
    let bot_fade = 1.0 - smoothstep(viewport.bottom() - bot_zone, viewport.bottom() - 2.0, y);
    (top_fade * bot_fade).clamp(0.0, 1.0)
}

/// Pre-computes a lead-vocal ordinal rank for every lyric row so tucked backing vocals
/// inherit their parent lead's queue tier and waterfall offset instead of pushing the
/// immediate next lead vocal down to `dist = 2`.
///
/// Falls back to `0..lines.len()` if an upstream track contains only background rows.
pub(crate) fn compute_lead_ranks(lines: &[LyricLine]) -> Vec<usize> {
    if !lines.iter().any(|l| !l.is_background) {
        return (0..lines.len()).collect();
    }
    let mut ranks = Vec::with_capacity(lines.len());
    // When a track opens with leading background vocal(s), reserve rank 0 for them so
    // the first lead vocal starts at rank 1 (`dist = 1` upcoming) instead of colliding at 0.
    let mut next_lead_rank = usize::from(lines.first().is_some_and(|l| l.is_background));
    for line in lines {
        if line.is_background {
            ranks.push(next_lead_rank.saturating_sub(1));
        } else {
            ranks.push(next_lead_rank);
            next_lead_rank += 1;
        }
    }
    ranks
}

/// Advances one lyric row's monotonic vertical scroll lag (`cascade_y = scroll_off - row_off`)
/// in strict lockstep with the master `ScrollArea` (`scroll_off` chasing `target_off` at
/// `LYRICS_SCROLL_RATE`).
///
/// Rendering row `i` at `visual_y = base_y + row_lag` algebraically cancels `scroll_off`
/// (`visual_y = viewport_top + top_pad + row_tops[i] - row_off`), guaranteeing:
/// - **Strictly monotonic upward motion** (`d(visual_y)/dt <= 0`) on every frame including
///   Frame 0 (zero backward bounce, zero multi-pulse double-counting on rapid verses/rap).
/// - **Zero row overlap on backward seeks** (`target_off < prev_row_off`): every row chases
///   uniformly at `LYRICS_SCROLL_RATE`, preserving `row_off[i] >= row_off[i+1]` for all `t >= 0`.
/// - **Instant 1:1 manual scrolling**: during manual scroll or non-cascade presets, `row_lag`
///   decays smoothly at `22 rad/s` while `ScrollArea` tracks user wheel input directly.
///
/// Returns `(next_row_lag, still_moving)`.
#[allow(clippy::too_many_arguments)]
fn step_row_scroll_lag(
    prev_row_lag: f32,
    prev_scroll_off: f32,
    scroll_off: f32,
    target_off: f32,
    rel_lead_rows_below_focal: usize,
    dt: f32,
    cascade_active: bool,
    auto_scroll_allowed: bool,
    snap_now: bool,
) -> (f32, bool) {
    if snap_now {
        return (0.0, false);
    }
    if !auto_scroll_allowed || !cascade_active {
        if prev_row_lag.abs() <= 0.12 {
            return (0.0, false);
        }
        let next_lag = prev_row_lag * (-dt * 22.0_f32).exp();
        if next_lag.abs() <= 0.12 {
            return (0.0, false);
        }
        return (next_lag.clamp(0.0, MAX_CASCADE_LAG_PX), true);
    }

    let prev_row_off = prev_scroll_off - prev_row_lag;
    let next_row_off = if target_off >= prev_row_off {
        // Forward auto-scroll: lower lead rows trail slightly behind at monotonically decreasing
        // exponential rates (`11.0 -> 10.19 -> 9.48 -> 8.87 -> 8.33 -> 7.86 rad/s`), clamped so
        // lag never exceeds `MAX_CASCADE_LAG_PX` or overtakes `scroll_off`.
        let rel = rel_lead_rows_below_focal.min(5) as f32;
        let rate = LYRICS_SCROLL_RATE / (1.0 + 0.08 * rel);
        let k = 1.0 - (-dt * rate).exp();
        let stepped = prev_row_off + (target_off - prev_row_off) * k;
        let lo = scroll_off - MAX_CASCADE_LAG_PX;
        let hi = scroll_off.max(lo);
        stepped.clamp(lo, hi)
    } else {
        // Backward seek / rewind: uniform `LYRICS_SCROLL_RATE` across every row preserves
        // non-overlapping order (`row_off[i] >= row_off[i+1]`) and decays residual lag cleanly.
        let k = 1.0 - (-dt * LYRICS_SCROLL_RATE).exp();
        prev_row_off + (target_off - prev_row_off) * k
    };

    let lag = (scroll_off - next_row_off).clamp(0.0, MAX_CASCADE_LAG_PX);
    let still_moving = lag > 0.12 || (target_off - next_row_off).abs() > 0.20;
    if still_moving {
        (lag, true)
    } else {
        (0.0, false)
    }
}

/// Advances one visible lyric row's monotonic waterfall lag while guaranteeing strict
/// non-overlapping vertical order (`lag[i] >= lag[i-1]`) against the visible row directly
/// above it (`prev_visible_lag`).
///
/// - On track reset (`needs_reset`): resets cleanly to `(0.0, false)`.
/// - On first entry into the cull window (`first_entry`): seeds from `prev_visible_lag`
///   instead of zeroing to `0.0`, keeping freshly entering tightly tucked backing rows
///   (`gap = 1 px`) cleanly separated from their visible parent lead above.
/// - On steady frames: runs `step_row_scroll_lag` and clamps `lag >= prev_visible_lag`
///   so displayed row rectangles remain strictly disjoint for accurate click-to-seek.
#[allow(clippy::too_many_arguments)]
pub(crate) fn advance_visible_row_lag(
    prev_row_lag: f32,
    prev_visible_lag: f32,
    prev_scroll_off: f32,
    scroll_off: f32,
    target_off: f32,
    rel_lead_rows_below_focal: usize,
    dt: f32,
    cascade_active: bool,
    auto_scroll_allowed: bool,
    needs_reset: bool,
    first_entry: bool,
) -> (f32, bool) {
    if needs_reset {
        return (0.0, false);
    }
    if first_entry {
        let seed = prev_visible_lag.clamp(0.0, MAX_CASCADE_LAG_PX);
        return if seed > 0.12 {
            (seed, true)
        } else {
            (0.0, false)
        };
    }
    let (next_lag, lag_moving) = step_row_scroll_lag(
        prev_row_lag,
        prev_scroll_off,
        scroll_off,
        target_off,
        rel_lead_rows_below_focal,
        dt,
        cascade_active,
        auto_scroll_allowed,
        false,
    );
    let guarded = next_lag
        .max(prev_visible_lag)
        .clamp(0.0, MAX_CASCADE_LAG_PX);
    if guarded > 0.12 || lag_moving {
        (guarded, true)
    } else {
        (0.0, false)
    }
}

/// Raised-cosine focal proximity `0.0..=1.0` around `FOCAL_ANCHOR_RATIO` for smooth plain-lyrics dimming.
#[inline]
pub(crate) fn vertical_focal_proximity(row_center_y: f32, viewport: Rect) -> f32 {
    let h = viewport.height().max(160.0);
    let focal_y = viewport.top() + h * FOCAL_ANCHOR_RATIO;
    let span = if row_center_y < focal_y {
        (h * 0.42).max(110.0)
    } else {
        (h * 0.58).max(140.0)
    };
    let norm_dist = ((row_center_y - focal_y).abs() / span).clamp(0.0, 1.0);
    0.5 * (1.0 + (norm_dist * std::f32::consts::PI).cos())
}

/// Computes stepped queue-depth `(scale, alpha)` targets for synced lyric rows (0 B extra VRAM).
///
/// When `use_queue_depth` is true (`MochyDepth` / `SmoothWave`):
/// - Active line (`is_active`): crisp `1.00×` native atlas scale at `1.00` alpha (`0.86` for backing).
/// - On **solo** tracks (`!has_duet`): immediate upcoming line (`dist == 1`, or intro line 0)
///   renders at `0.91×` / `0.52`, stepping down `0.85× -> 0.80× -> 0.77×` (`0.32 -> 0.19 -> 0.11`).
/// - On **duet** tracks (`has_duet`): keeps 100% of the crisp stepped opacity fade while locking
///   inactive lead scale to calm uniform `0.97×` (`1.00×` in `Minimal`) and backing scale to
///   `inactive_bg_scale` so alternating Left/Right columns never pump horizontally.
///
/// Manual scroll (`manual_scroll_t`) gently lifts distant readability without snapping,
/// and pointer hover (`hover_t`) brings any row into clear click-to-seek focus.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_queue_depth_targets(
    row_rank: usize,
    focal_rank: Option<usize>,
    is_active: bool,
    is_past: bool,
    is_background: bool,
    hover_t: f32,
    manual_scroll_t: f32,
    use_queue_depth: bool,
    has_duet: bool,
    inactive_lead_scale: f32,
    inactive_bg_scale: f32,
) -> (f32, f32) {
    let hov = hover_t.clamp(0.0, 1.0);
    let manual = manual_scroll_t.clamp(0.0, 1.0);
    let effective_queue_scale = use_queue_depth && !has_duet;
    let duet_lead_scale = if inactive_lead_scale >= 1.0 {
        1.00_f32
    } else {
        DUET_INACTIVE_LEAD_SCALE
    };

    let (mut scale, mut alpha) = if is_active {
        if is_background {
            (MAX_DEPTH_SCALE, 0.86_f32)
        } else {
            (MAX_DEPTH_SCALE, 1.00_f32)
        }
    } else {
        // During song intro (`focal_rank == None`), lead rank 0 sits at queue step 1
        // (`0.91× / 0.52` solo, `0.97× / 0.52` duet) so it pops cleanly to `1.00` when singing begins.
        let dist = match focal_rank {
            Some(f) => row_rank.abs_diff(f),
            None => row_rank.saturating_add(1),
        };
        if use_queue_depth {
            let (raw_scale, raw_alpha) = if is_background {
                if is_past {
                    match dist {
                        0 | 1 => (0.85_f32, 0.20_f32),
                        _ => (0.79_f32, 0.11_f32),
                    }
                } else {
                    match dist {
                        0 | 1 => (0.88_f32, 0.38_f32),
                        2 => (0.83_f32, 0.22_f32),
                        _ => (0.78_f32, 0.12_f32),
                    }
                }
            } else if is_past {
                match dist {
                    0 => (0.93_f32, 0.34_f32),
                    1 => (0.88_f32, 0.25_f32),
                    2 => (0.83_f32, 0.17_f32),
                    _ => (0.79_f32, 0.11_f32),
                }
            } else {
                match dist {
                    0 => (0.95_f32, 0.58_f32),
                    1 => (0.91_f32, 0.52_f32),
                    2 => (0.85_f32, 0.32_f32),
                    3 => (0.80_f32, 0.19_f32),
                    _ => (0.77_f32, 0.11_f32),
                }
            };
            let calm_scale = if has_duet {
                if is_background {
                    inactive_bg_scale
                } else {
                    duet_lead_scale
                }
            } else {
                raw_scale
            };
            (calm_scale, raw_alpha)
        } else if is_background {
            let bg_alpha = if is_past {
                match dist {
                    0 | 1 => 0.18_f32,
                    _ => 0.10_f32,
                }
            } else {
                match dist {
                    0 | 1 => 0.32_f32,
                    2 => 0.20_f32,
                    _ => 0.12_f32,
                }
            };
            (inactive_bg_scale, bg_alpha)
        } else {
            let lead_alpha = if is_past {
                match dist {
                    0 => 0.28_f32,
                    1 => 0.22_f32,
                    2 => 0.15_f32,
                    _ => 0.10_f32,
                }
            } else {
                match dist {
                    0 => 0.52_f32,
                    1 => 0.46_f32,
                    2 => 0.30_f32,
                    3 => 0.18_f32,
                    _ => 0.12_f32,
                }
            };
            let lead_scale = if has_duet {
                duet_lead_scale
            } else {
                inactive_lead_scale
            };
            (lead_scale, lead_alpha)
        }
    };

    if !is_active && manual > 0.001 {
        let min_alpha = if is_background { 0.40_f32 } else { 0.54_f32 };
        if alpha < min_alpha {
            alpha += (min_alpha - alpha) * manual;
        }
        if effective_queue_scale {
            let min_scale = if is_background { 0.88_f32 } else { 0.91_f32 };
            if scale < min_scale {
                scale += (min_scale - scale) * manual;
            }
        }
    }

    if !is_active && hov > 0.001 {
        let hover_alpha = if is_background { 0.78_f32 } else { 0.86_f32 } * hov;
        if hover_alpha > alpha {
            alpha = hover_alpha;
        }
        if effective_queue_scale {
            scale = (scale + 0.04 * hov).min(MAX_DEPTH_SCALE);
        }
    }

    (scale.clamp(0.70, MAX_DEPTH_SCALE), alpha.clamp(0.0, 1.0))
}

/// Computes `(text_origin, scale_pivot)` matching `epaint 0.33.3`'s `LayoutJob.halign`
/// coordinate system (`LEFT`: `x = 0..w`, `RIGHT`: `x = -w..0`).
#[inline]
pub(crate) fn row_text_origin_and_pivot(
    row_rect: Rect,
    pad_top: f32,
    text_height: f32,
    align: LyricAlign,
) -> (Pos2, Pos2) {
    let text_top = row_rect.top() + pad_top;
    let pivot_y = text_top + text_height * 0.5;
    let x = match align {
        LyricAlign::Left | LyricAlign::LeftFull => row_rect.left() + ROW_PAD_X,
        LyricAlign::Right => row_rect.right() - ROW_PAD_X,
    };
    (pos2(x, text_top), pos2(x, pivot_y))
}

/// Computes the leftmost dot anchor for the 3-dot interlude indicator aligned with
/// the upcoming lyric row's horizontal stage side, clamped safely inside narrow columns.
#[inline]
pub(crate) fn interlude_dots_anchor(rows_rect: Rect, dots_y: f32, align: LyricAlign) -> Pos2 {
    let min_x = rows_rect.left() + ROW_PAD_X + 6.0;
    let max_x = (rows_rect.right() - ROW_PAD_X - 34.0).max(min_x);
    let x = match align {
        LyricAlign::Left | LyricAlign::LeftFull => min_x,
        LyricAlign::Right => max_x,
    };
    pos2(x, dots_y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::lyrics::{LyricWord, SINGER_PRIMARY};

    fn make_line(
        time_secs: f64,
        end_secs: Option<f64>,
        text: &str,
        is_background: bool,
        singer: Option<u8>,
    ) -> LyricLine {
        LyricLine {
            time_secs,
            end_secs,
            text: text.into(),
            words: Vec::new(),
            is_background,
            singer,
        }
    }

    #[test]
    fn duet_alignment_handles_primary_opposite_both_rtl_and_bg_inheritance() {
        let lines = vec![
            make_line(1.0, Some(4.0), "Lead one", false, Some(SINGER_PRIMARY)),
            make_line(2.0, Some(3.5), "(echo one)", true, None),
            make_line(5.0, Some(8.0), "Lead two", false, Some(SINGER_OPPOSITE)),
            make_line(6.0, Some(7.5), "(echo two)", true, None),
            make_line(18.0, Some(20.0), "(orphan echo)", true, None),
            make_line(21.0, Some(24.0), "Together now", false, Some(SINGER_BOTH)),
            make_line(22.0, Some(23.5), "(both echo)", true, None),
        ];

        assert_eq!(resolve_row_align(&lines, 0, true, false), LyricAlign::Left);
        assert_eq!(resolve_row_align(&lines, 1, true, false), LyricAlign::Left);
        assert_eq!(resolve_row_align(&lines, 2, true, false), LyricAlign::Right);
        // Untyped background vocal inherits SINGER_OPPOSITE from parent within 8.0s
        assert_eq!(resolve_row_align(&lines, 3, true, false), LyricAlign::Right);
        // Background vocal > 8.0s away from previous lead does not inherit stale singer
        assert_eq!(resolve_row_align(&lines, 4, true, false), LyricAlign::Left);
        // SINGER_BOTH spans full-width left (Apple Music native unison chorus alignment)
        assert_eq!(
            resolve_row_align(&lines, 5, true, false),
            LyricAlign::LeftFull
        );
        assert_eq!(
            resolve_row_align(&lines, 6, true, false),
            LyricAlign::LeftFull
        );

        // Non-duet tracks and RTL lines always remain Left-aligned
        assert_eq!(resolve_row_align(&lines, 2, false, false), LyricAlign::Left);
        assert_eq!(resolve_row_align(&lines, 5, false, false), LyricAlign::Left);
        assert_eq!(resolve_row_align(&lines, 2, true, true), LyricAlign::Left);
        assert_eq!(resolve_row_align(&lines, 5, true, true), LyricAlign::Left);
    }

    #[test]
    fn duet_wrap_width_narrows_sides_and_keeps_unison_full_width() {
        assert!((resolve_row_wrap_width(400.0, LyricAlign::Left, false) - 400.0).abs() < 1e-4);
        assert!(
            (resolve_row_wrap_width(400.0, LyricAlign::Left, true) - 400.0 * DUET_WRAP_RATIO).abs()
                < 1e-4
        );
        assert!(
            (resolve_row_wrap_width(400.0, LyricAlign::Right, true) - 400.0 * DUET_WRAP_RATIO)
                .abs()
                < 1e-4
        );
        assert!((resolve_row_wrap_width(400.0, LyricAlign::LeftFull, true) - 400.0).abs() < 1e-4);
        // Narrow safe_wrap_w never exceeds its own column cap
        assert!(
            (resolve_row_wrap_width(60.0, LyricAlign::Right, true) - 60.0 * DUET_WRAP_RATIO).abs()
                < 1e-4
        );
        assert!(resolve_row_wrap_width(60.0, LyricAlign::Left, false) <= 60.0);
    }

    #[test]
    fn row_spacing_tucks_backing_vocals_under_lead() {
        let lines = vec![
            make_line(1.0, Some(4.0), "Lead before bg", false, Some(1)),
            make_line(2.0, Some(3.5), "(bg one)", true, Some(1)),
            make_line(3.6, Some(4.2), "(bg two)", true, Some(1)),
            make_line(5.0, Some(8.0), "Standalone lead", false, Some(2)),
        ];

        assert_eq!(
            resolve_row_spacing(&lines, 0),
            RowSpacing {
                pad_top: 10.0,
                pad_bot: 3.0,
                gap_after: 1.0,
            }
        );
        assert_eq!(
            resolve_row_spacing(&lines, 1),
            RowSpacing {
                pad_top: 2.0,
                pad_bot: 5.0,
                gap_after: 2.0,
            }
        );
        assert_eq!(
            resolve_row_spacing(&lines, 2),
            RowSpacing {
                pad_top: 2.0,
                pad_bot: 5.0,
                gap_after: 14.0,
            }
        );
        assert_eq!(
            resolve_row_spacing(&lines, 3),
            RowSpacing {
                pad_top: 10.0,
                pad_bot: 10.0,
                gap_after: 12.0,
            }
        );

        // A detached background vocal after a >= 5.0s interlude is NOT tucked (keeps dot clearance)
        let detached = vec![
            make_line(1.0, Some(3.0), "Lead before gap", false, Some(1)),
            make_line(12.0, Some(14.0), "(post-interlude bg)", true, Some(1)),
        ];
        assert_eq!(
            resolve_row_spacing(&detached, 0),
            RowSpacing {
                pad_top: 10.0,
                pad_bot: 10.0,
                gap_after: 12.0,
            }
        );
    }

    #[test]
    fn simultaneous_overlapping_leads_and_backing_vocals_activate_without_lrc_false_overlaps() {
        // Word/end-timed duet where Singer 1 holds a note while Singer 2 enters + bg vocal sings
        let timed = vec![
            make_line(10.0, Some(15.0), "Holding on...", false, Some(1)),
            make_line(11.5, Some(14.0), "(holding on)", true, Some(1)),
            make_line(12.0, Some(16.0), "Answer back!", false, Some(2)),
        ];
        let pos = 13.0;
        let focal = resolve_focal_index(&timed, pos);
        assert_eq!(focal, Some(2));
        assert!(is_line_active_at(&timed, 0, focal, pos));
        assert!(is_line_active_at(&timed, 1, focal, pos));
        assert!(is_line_active_at(&timed, 2, focal, pos));

        // After Singer 1's end_secs + OVERLAP_LINGER_SECS, only Singer 2 remains active
        let pos_after = 15.3;
        let focal_after = resolve_focal_index(&timed, pos_after);
        assert!(!is_line_active_at(&timed, 0, focal_after, pos_after));
        assert!(!is_line_active_at(&timed, 1, focal_after, pos_after));
        assert!(is_line_active_at(&timed, 2, focal_after, pos_after));

        // Ordinary LRC without explicit end_secs/words NEVER produces false overlaps
        let plain_lrc = vec![
            make_line(10.0, None, "First LRC line", false, None),
            make_line(12.0, None, "Second LRC line", false, None),
        ];
        let focal_lrc = resolve_focal_index(&plain_lrc, 12.5);
        assert_eq!(focal_lrc, Some(1));
        assert!(!is_line_active_at(&plain_lrc, 0, focal_lrc, 12.5));
        assert!(is_line_active_at(&plain_lrc, 1, focal_lrc, 12.5));

        // Word-timed line without end_secs still resolves explicit_line_end_secs via words
        let word_line = LyricLine {
            time_secs: 10.0,
            end_secs: None,
            text: "Hello world".into(),
            words: vec![
                LyricWord {
                    time_secs: 10.0,
                    duration_secs: 1.0,
                    text: "Hello ".into(),
                },
                LyricWord {
                    time_secs: 11.0,
                    duration_secs: 2.5,
                    text: "world".into(),
                },
            ],
            is_background: false,
            singer: Some(1),
        };
        assert!((explicit_line_end_secs(&word_line).unwrap() - 13.5).abs() < 1e-6);

        // Background fallback picks the eligible bg line with the greatest timestamp even when
        // parent-child ordering places an earlier-timed bg child after a later-timed bg child.
        let non_mono_intro = vec![
            make_line(10.0, Some(12.0), "Lead 1", false, Some(1)),
            make_line(9.5, Some(10.5), "(bg at 9.5)", true, Some(1)),
            make_line(12.0, Some(14.0), "Lead 2", false, Some(2)),
            make_line(9.0, Some(10.0), "(bg at 9.0)", true, Some(2)),
        ];
        assert_eq!(resolve_focal_index(&non_mono_intro, 9.6), Some(1));
        // Future parent lead at index 0 (starts 10.0s) must NOT be marked past while its
        // earlier-starting backing child (9.5s) holds `focal_idx = Some(1)` at 9.6s.
        let lead0_active = is_line_active_at(&non_mono_intro, 0, Some(1), 9.6);
        assert!(!lead0_active);
        assert!(
            !is_line_past_at(&non_mono_intro[0], 0, Some(1), 9.6, lead0_active),
            "future lead before its start boundary must stay upcoming even when focal_idx > idx"
        );
        // Once past Lead 1 (focal moves to Lead 2 at 12.0s), Lead 1 IS past while Lead 2 is active
        assert!(is_line_past_at(&non_mono_intro[0], 0, Some(2), 12.5, false));
        assert!(is_line_past_at(&non_mono_intro[1], 1, Some(2), 12.5, false));
    }

    #[test]
    fn focal_lead_deactivates_during_interlude_and_outro_and_marks_past_while_lrc_stays_seamless() {
        // 1. Word-timed track with interlude gap (10..12s, then next lead at 22s) and final outro line (22..25s)
        let timed = vec![
            make_line(10.0, Some(12.0), "Before interlude", false, Some(1)),
            make_line(22.0, Some(25.0), "Final outro line", false, Some(1)),
        ];
        // Still singing at 11.8s -> active
        assert!(is_line_active_at(&timed, 0, Some(0), 11.8));
        // Inside interlude at 15.0s (well past 12.0 + linger) -> must deactivate and become past!
        let active_mid_interlude = is_line_active_at(&timed, 0, Some(0), 15.0);
        assert!(
            !active_mid_interlude,
            "focal lead must turn off once its explicit end passes into an interlude"
        );
        assert!(
            is_line_past_at(&timed[0], 0, Some(0), 15.0, active_mid_interlude),
            "deactivated focal lead must transition to past opacity, not upcoming"
        );
        // Unfocused wake scheduler must wake right at the focal line's deactivation boundary
        let wake = next_lyric_wake_secs(&timed, Some(0), 11.5, 1.0, false)
            .expect("must schedule wake for focal line exit");
        assert!(
            wake < 1.2,
            "expected wake near focal lead exit (~0.85s), got {wake}s"
        );

        // Final outro line at 35.0s (10s past 25.0s end) -> must be off & past
        let active_outro = is_line_active_at(&timed, 1, Some(1), 35.0);
        assert!(
            !active_outro,
            "final lyric line must not stay lit through outro"
        );
        assert!(is_line_past_at(&timed[1], 1, Some(1), 35.0, active_outro));

        // 2. Plain line-timed LRC (end_secs = None): consecutive lines stay seamlessly lit (no blink),
        //    while long interlude gap and final outro line still deactivate cleanly.
        let plain_lrc = vec![
            make_line(10.0, None, "First short line", false, None),
            make_line(14.0, None, "Second line right after", false, None),
            make_line(28.0, None, "Last plain line", false, None),
        ];
        // Between consecutive LRC lines (10.0s -> 14.0s): stays lit right up to 13.8s (no dark blink)
        assert!(
            is_line_active_at(&plain_lrc, 0, Some(0), 13.8),
            "consecutive plain LRC lines must stay seamlessly lit until next line enters"
        );
        // Long interlude after line 1 (14.0s -> 28.0s): dims cleanly by 22.5s
        assert!(
            !is_line_active_at(&plain_lrc, 1, Some(1), 22.5),
            "plain LRC line before a long interlude must dim after natural vocal duration"
        );
        // Final plain LRC line (28.0s, no next line): dims cleanly during outro at 38.0s
        assert!(
            !is_line_active_at(&plain_lrc, 2, Some(2), 38.0),
            "final plain LRC line must dim during instrumental outro"
        );
    }

    #[test]
    fn interlude_suppressed_during_long_backing_vocal_and_non_monotonic_bg_wakes_scheduled() {
        // Long backing vocal bridges most of the gap between lead 0 (ends 13s) and lead 2 (starts 22s)
        let bridged = vec![
            make_line(10.0, Some(13.0), "Lead A", false, Some(1)),
            make_line(12.8, Some(19.0), "(long ad-lib vocal)", true, Some(1)),
            make_line(22.0, Some(25.0), "Lead B", false, Some(2)),
        ];
        let focal = resolve_focal_index(&bridged, 16.0);
        assert_eq!(focal, Some(0));
        assert!(
            active_interlude_progress(&bridged, 16.0).is_none(),
            "interlude dots must stay hidden while a long backing vocal fills the gap"
        );
        assert_eq!(next_lead_time_after(&bridged, 0), Some(22.0));

        // Preceding long bg vocal still suppresses interlude even after a brief lead ends
        let prev_bg_long = vec![
            make_line(10.0, Some(12.0), "Lead 0", false, Some(1)),
            make_line(11.0, Some(19.0), "(sustained bg)", true, Some(1)),
            make_line(12.0, Some(13.0), "Short lead", false, Some(2)),
            make_line(22.0, Some(25.0), "Lead 3", false, Some(1)),
        ];
        assert!(active_interlude_progress(&prev_bg_long, 15.0).is_none());

        // Late-starting bg glued after lead 0 must NOT create a false interlude before lead 2
        let late_bg = vec![
            make_line(10.0, Some(11.5), "Lead 0", false, Some(1)),
            make_line(18.0, Some(19.0), "(late bg)", true, Some(1)),
            make_line(12.0, Some(15.0), "Lead 2", false, Some(2)),
        ];
        assert!(active_interlude_progress(&late_bg, 11.7).is_none());

        // Detached short bg between verses does NOT hide the real 7s interlude after it ends
        let detached_bg = vec![
            make_line(10.0, Some(13.0), "Lead 0", false, Some(1)),
            make_line(14.0, Some(15.0), "(brief echo)", true, Some(1)),
            make_line(22.0, Some(25.0), "Lead 2", false, Some(2)),
        ];
        let real_gap = active_interlude_progress(&detached_bg, 17.5).expect("real interlude");
        assert_eq!(real_gap.0, 2);

        // Non-monotonic parent-child bg timing: lead 1 starts at 12.0, bg child tucked after it
        // starts earlier at 11.2; full O(N) wake scan must still catch 11.2 - LEAD_IN_SECS!
        let non_mono = vec![
            make_line(5.0, Some(8.0), "Verse 1", false, Some(1)),
            make_line(12.0, Some(15.0), "Verse 2", false, Some(2)),
            make_line(11.2, Some(13.0), "(pre-echo)", true, Some(2)),
        ];
        let wake = next_lyric_wake_secs(&non_mono, Some(0), 10.0, 1.0, false).unwrap();
        // Should wake at 11.2 - 0.14 = 11.06 => ~1.06s, NOT 12.0 - 0.14 = 11.86 (~1.86s)
        assert!(
            (wake - 1.06).abs() < 0.05,
            "expected wake ~1.06s for non-monotonic bg entry, got {wake}"
        );

        // Zero 10ms dead-zone: waking 4ms before a line entry still schedules the boundary
        let near_boundary =
            next_lyric_wake_secs(&non_mono, Some(0), 11.056, 1.0, false).expect("no dead-zone");
        assert!(near_boundary <= 0.05);

        // At 15.05s, wakes at bg exit (15.18s -> ~0.13s); at 15.20s, wakes at interlude dot onset (15.35s -> ~0.15s)
        let bg_exit_wake =
            next_lyric_wake_secs(&detached_bg, Some(0), 15.05, 1.0, true).expect("bg exit wake");
        assert!((bg_exit_wake - 0.135).abs() < 0.03);
        let interlude_wake =
            next_lyric_wake_secs(&detached_bg, Some(0), 15.20, 1.0, true).expect("interlude wake");
        assert!((interlude_wake - 0.155).abs() < 0.03);
    }

    #[test]
    fn stepped_queue_depth_scales_and_fades_monotonically_with_crisp_next_line_and_zero_dark_dip() {
        // Active line renders at exact 1:1 native scale and full brightness
        let (s_act, a_act) = compute_queue_depth_targets(
            3,
            Some(3),
            true,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!((s_act - 1.00).abs() < 1e-4);
        assert!((a_act - 1.00).abs() < 1e-4);

        // Stepped upcoming queue: dist 1 -> 2 -> 3 -> 4+ steps down cleanly in scale AND opacity
        let (s1, a1) = compute_queue_depth_targets(
            4,
            Some(3),
            false,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        let (s2, a2) = compute_queue_depth_targets(
            5,
            Some(3),
            false,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        let (s3, a3) = compute_queue_depth_targets(
            6,
            Some(3),
            false,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        let (s4, a4) = compute_queue_depth_targets(
            7,
            Some(3),
            false,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!(s_act > s1 && s1 > s2 && s2 > s3 && s3 > s4);
        assert!(a_act > a1 && a1 > a2 && a2 > a3 && a3 > a4);
        // Immediate next line is medium-large & clearly legible (0.91x / 0.52)
        assert!((s1 - 0.91).abs() < 1e-4);
        assert!((a1 - 0.52).abs() < 1e-4);
        assert!((s4 - 0.77).abs() < 1e-4);
        assert!((a4 - 0.11).abs() < 1e-4);

        // Intro (focal == None): line 0 starts at dist=1 (0.91x / 0.52), line 1 at dist=2
        let (s_intro0, a_intro0) = compute_queue_depth_targets(
            0, None, false, false, false, 0.0, 0.0, true, false, 0.91, 0.86,
        );
        let (s_intro1, a_intro1) = compute_queue_depth_targets(
            1, None, false, false, false, 0.0, 0.0, true, false, 0.91, 0.86,
        );
        assert!((s_intro0 - 0.91).abs() < 1e-4 && (a_intro0 - 0.52).abs() < 1e-4);
        assert!((s_intro1 - 0.85).abs() < 1e-4 && (a_intro1 - 0.32).abs() < 1e-4);

        // Past lines are calmer/dimmer than equivalent upcoming lines
        let (sp1, ap1) = compute_queue_depth_targets(
            2,
            Some(3),
            false,
            true,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!(sp1 < s1 && ap1 < a1);

        // Backing vocal hierarchy: active 1.00/0.86, upcoming dist=1 0.88/0.38 < lead next line
        let (s_bg_act, a_bg_act) = compute_queue_depth_targets(
            4,
            Some(3),
            true,
            false,
            true,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        let (s_bg_up, a_bg_up) = compute_queue_depth_targets(
            4,
            Some(3),
            false,
            false,
            true,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!((s_bg_act - 1.00).abs() < 1e-4 && (a_bg_act - 0.86).abs() < 1e-4);
        assert!(s_bg_up < s1 && a_bg_up < a1);

        // Minimal mode (`use_queue_depth = false`, inactive scale 1.00) stays rock-steady 1.00x
        let (s_min, a_min) = compute_queue_depth_targets(
            7,
            Some(3),
            false,
            false,
            false,
            1.0,
            1.0,
            false,
            false,
            1.00,
            1.00,
        );
        assert!((s_min - 1.00).abs() < 1e-4);
        assert!(a_min >= 0.85);

        // Manual scroll lifts distant line readability cleanly on solo tracks
        let (s_man, a_man) = compute_queue_depth_targets(
            8,
            Some(3),
            false,
            false,
            false,
            0.0,
            1.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!(s_man >= 0.90 && a_man >= 0.52);

        // Karaoke unsung ratio stays >= dist=1 upcoming alpha across full activation ramp
        assert!((karaoke_unsung_ratio(0.0) - 1.0).abs() < 1e-5);
        assert!((karaoke_unsung_ratio(1.0) - 0.54).abs() < 1e-5);
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            let blended_alpha = a1 + (a_act - a1) * t;
            assert!(
                blended_alpha * karaoke_unsung_ratio(t) >= a1 - 1e-4,
                "activation must never dark-dip below upcoming alpha at t={t}"
            );
        }
    }

    #[test]
    fn duet_tracks_lock_inactive_scale_calmly_while_preserving_stepped_opacity_fade() {
        let mut prev_alpha = 1.01_f32;
        for row_rank in 3..=8 {
            let (s, a) = compute_queue_depth_targets(
                row_rank,
                Some(3),
                false,
                false,
                false,
                0.0,
                0.0,
                true,
                true,
                0.91,
                0.86,
            );
            assert!(
                (s - DUET_INACTIVE_LEAD_SCALE).abs() < 1e-4,
                "duet upcoming row {row_rank} must stay locked at 0.97x, got {s}"
            );
            if row_rank <= 7 {
                assert!(
                    a < prev_alpha,
                    "duet opacity must still fade monotonically across dist 0..=4: row {row_rank} ({a} vs {prev_alpha})"
                );
            }
            prev_alpha = a;
        }
        // Past duet rows also stay locked at 0.97x (zero Left/Right accordion pumping)
        for row_rank in 0..=3 {
            let (sp, ap) = compute_queue_depth_targets(
                row_rank,
                Some(3),
                false,
                true,
                false,
                0.0,
                0.0,
                true,
                true,
                0.91,
                0.86,
            );
            assert!((sp - DUET_INACTIVE_LEAD_SCALE).abs() < 1e-4);
            assert!(ap <= 0.35);
        }
        // Manual scroll & hover lift opacity on duets WITHOUT pumping horizontal scale
        let (s_hov, a_hov) = compute_queue_depth_targets(
            7,
            Some(3),
            false,
            false,
            false,
            1.0,
            1.0,
            true,
            true,
            0.91,
            0.86,
        );
        assert!((s_hov - DUET_INACTIVE_LEAD_SCALE).abs() < 1e-4);
        assert!(a_hov >= 0.85);
        // Minimal mode (`inactive_lead_scale = 1.00`) stays exact 1.00x even on duets
        let (s_min, _) = compute_queue_depth_targets(
            6,
            Some(3),
            false,
            false,
            false,
            0.0,
            0.0,
            false,
            true,
            1.00,
            1.00,
        );
        assert!((s_min - 1.00).abs() < 1e-4);
        // Inactive backing vocal in a duet stays at `inactive_bg_scale` (0.86x)
        let (s_bg, _) = compute_queue_depth_targets(
            4,
            Some(3),
            false,
            false,
            true,
            0.0,
            0.0,
            true,
            true,
            0.91,
            0.86,
        );
        assert!((s_bg - 0.86).abs() < 1e-4);
    }

    #[test]
    fn row_origin_and_interlude_anchor_match_alignment_edges() {
        let row = Rect::from_min_max(pos2(100.0, 200.0), pos2(500.0, 260.0));
        let (ol, pl) = row_text_origin_and_pivot(row, 10.0, 30.0, LyricAlign::Left);
        assert!((ol.x - (100.0 + ROW_PAD_X)).abs() < 1e-4);
        assert!((pl.x - ol.x).abs() < 1e-4);
        assert!((ol.y - 210.0).abs() < 1e-4);
        assert!((pl.y - 225.0).abs() < 1e-4);

        let (or, pr) = row_text_origin_and_pivot(row, 10.0, 30.0, LyricAlign::Right);
        assert!((or.x - (500.0 - ROW_PAD_X)).abs() < 1e-4);
        assert!((pr.x - or.x).abs() < 1e-4);

        let (of, pf) = row_text_origin_and_pivot(row, 10.0, 30.0, LyricAlign::LeftFull);
        assert!((of.x - (100.0 + ROW_PAD_X)).abs() < 1e-4);
        assert!((pf.x - of.x).abs() < 1e-4);

        assert!(
            (interlude_dots_anchor(row, 190.0, LyricAlign::Left).x - (100.0 + ROW_PAD_X + 6.0))
                .abs()
                < 1e-4
        );
        assert!(
            (interlude_dots_anchor(row, 190.0, LyricAlign::Right).x - (500.0 - ROW_PAD_X - 34.0))
                .abs()
                < 1e-4
        );
        assert!(
            (interlude_dots_anchor(row, 190.0, LyricAlign::LeftFull).x - (100.0 + ROW_PAD_X + 6.0))
                .abs()
                < 1e-4
        );
    }

    #[test]
    fn monotonic_cascade_scroll_focal_proximity_and_lead_ranks_stay_in_sync() {
        // Raised-cosine focal proximity peaks at 1.0 at focal anchor and decays smoothly
        let viewport = Rect::from_min_max(pos2(0.0, 100.0), pos2(500.0, 700.0));
        let focal_y = viewport.top() + viewport.height() * FOCAL_ANCHOR_RATIO;
        assert!((vertical_focal_proximity(focal_y, viewport) - 1.0).abs() < 1e-5);
        let p_near = vertical_focal_proximity(focal_y + 80.0, viewport);
        let p_far = vertical_focal_proximity(focal_y + 280.0, viewport);
        assert!(p_near > p_far && p_far < 0.25);

        // 1. Lead ranks ignore tucked backing vocals so the next lead stays at dist == 1
        let lines = vec![
            make_line(1.0, Some(4.0), "Lead 0", false, Some(1)),
            make_line(2.0, Some(3.5), "(echo a)", true, Some(1)),
            make_line(3.0, Some(4.0), "(echo b)", true, Some(1)),
            make_line(5.0, Some(8.0), "Lead 1", false, Some(2)),
            make_line(9.0, Some(12.0), "Lead 2", false, Some(1)),
        ];
        let ranks = compute_lead_ranks(&lines);
        assert_eq!(ranks, vec![0, 0, 0, 1, 2]);
        let (s_next, a_next) = compute_queue_depth_targets(
            ranks[3],
            Some(ranks[0]),
            false,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!((s_next - 0.91).abs() < 1e-4 && (a_next - 0.52).abs() < 1e-4);

        // Leading background vocal gets rank 0 while the first lead starts at rank 1 (`dist = 1`)
        let intro_bg_lines = vec![
            make_line(1.0, Some(3.0), "(intro ooh)", true, Some(1)),
            make_line(4.0, Some(7.0), "First Lead", false, Some(1)),
            make_line(5.0, Some(6.5), "(tucked bg)", true, Some(1)),
            make_line(8.0, Some(11.0), "Second Lead", false, Some(2)),
        ];
        let intro_ranks = compute_lead_ranks(&intro_bg_lines);
        assert_eq!(intro_ranks, vec![0, 1, 1, 2]);
        let (s_first_lead, a_first_lead) = compute_queue_depth_targets(
            intro_ranks[1],
            Some(intro_ranks[0]),
            false,
            false,
            false,
            0.0,
            0.0,
            true,
            false,
            0.91,
            0.86,
        );
        assert!((s_first_lead - 0.91).abs() < 1e-4 && (a_first_lead - 0.52).abs() < 1e-4);

        // 2. Strict screen-Y monotonicity at both 60 Hz and 100 Hz for ALL rows rel = 0..=6:
        //    zero Frame-0 jump and zero backward bounce on every single frame!
        for dt in [1.0_f32 / 60.0, 1.0_f32 / 100.0] {
            let target = 72.0_f32;
            let mut scroll_off = 0.0_f32;
            let mut lags = [0.0_f32; 7];
            let base_y = [200.0_f32, 260.0, 320.0, 380.0, 440.0, 500.0, 560.0];
            let mut prev_screen_y = base_y;
            let mut max_lag_rel5 = 0.0_f32;

            for frame in 0..120 {
                let prev_scroll = scroll_off;
                let diff = target - prev_scroll;
                scroll_off = if diff.abs() > 0.20 {
                    prev_scroll + diff * (1.0 - (-dt * LYRICS_SCROLL_RATE).exp())
                } else {
                    target
                };

                for rel in 0..7usize {
                    let (next_lag, _) = step_row_scroll_lag(
                        lags[rel],
                        prev_scroll,
                        scroll_off,
                        target,
                        rel,
                        dt,
                        true,
                        true,
                        false,
                    );
                    lags[rel] = next_lag;
                    let screen_y = base_y[rel] - scroll_off + next_lag;
                    assert!(
                        screen_y <= prev_screen_y[rel] + 1e-4,
                        "backward bounce detected at dt={dt}, frame={frame}, rel={rel}: {} -> {}",
                        prev_screen_y[rel],
                        screen_y
                    );
                    if rel > 0 {
                        let prev_row_y = base_y[rel - 1] - scroll_off + lags[rel - 1];
                        assert!(
                            screen_y > prev_row_y + 30.0,
                            "rows collided at frame={frame}, rel={rel}"
                        );
                    }
                    prev_screen_y[rel] = screen_y;
                }
                max_lag_rel5 = max_lag_rel5.max(lags[5]);
            }
            // Lower rows exhibit a visible gentle elastic trail (~5–15 px), then settle to 0
            assert!(
                max_lag_rel5 > 4.0 && max_lag_rel5 <= MAX_CASCADE_LAG_PX,
                "unexpected cascade peak {max_lag_rel5}"
            );
            assert!(lags.iter().all(|&l| l.abs() < 1e-5));
        }

        // 3. Rapid consecutive line changes (every 200ms) never double-count or bounce backward
        let dt = 1.0_f32 / 60.0;
        let mut scroll_off = 0.0_f32;
        let mut target = 0.0_f32;
        let mut lag = 0.0_f32;
        let mut prev_y = 400.0_f32;
        for frame in 0..100 {
            if frame % 12 == 0 {
                target += 64.0;
            }
            let prev_scroll = scroll_off;
            scroll_off += (target - prev_scroll) * (1.0 - (-dt * LYRICS_SCROLL_RATE).exp());
            let (next_lag, _) = step_row_scroll_lag(
                lag,
                prev_scroll,
                scroll_off,
                target,
                4,
                dt,
                true,
                true,
                false,
            );
            lag = next_lag;
            let screen_y = 400.0 - scroll_off + lag;
            assert!(
                screen_y <= prev_y + 1e-4,
                "rapid verses bounced backwards at frame={frame}"
            );
            assert!(lag <= MAX_CASCADE_LAG_PX + 1e-4);
            prev_y = screen_y;
        }

        // 4. Backward seek preserves non-overlapping ordering and decays residual lag to 0
        let mut scroll_off = 300.0_f32;
        let mut lags = [0.0_f32, 3.0, 6.0, 9.0];
        let base_y = [200.0_f32, 232.0, 264.0, 296.0];
        for frame in 0..90 {
            let prev_scroll = scroll_off;
            let diff = 40.0 - prev_scroll;
            scroll_off = if diff.abs() > 0.20 {
                prev_scroll + diff * (1.0 - (-dt * LYRICS_SCROLL_RATE).exp())
            } else {
                40.0
            };
            let mut ys = [0.0_f32; 4];
            for r in 0..4 {
                let (nl, _) = step_row_scroll_lag(
                    lags[r],
                    prev_scroll,
                    scroll_off,
                    40.0,
                    r,
                    dt,
                    true,
                    true,
                    false,
                );
                lags[r] = nl;
                ys[r] = base_y[r] - scroll_off + nl;
            }
            for w in ys.windows(2) {
                assert!(
                    w[1] >= w[0] + 30.0,
                    "backward seek overlapped rows at frame={frame}: {:?}",
                    ys
                );
            }
        }
        assert!(lags.iter().all(|&l| l.abs() < 1e-5));

        // 5. Manual scroll interruption decays residual lag smoothly without 1-frame snap
        let (mid_lag, moving) =
            step_row_scroll_lag(10.0, 100.0, 140.0, 180.0, 3, dt, true, false, false);
        assert!(moving && mid_lag > 4.0 && mid_lag < 10.0);
        // SmoothWave / non-cascade steady state returns exact 0.0 / false
        let (flat_lag, flat_moving) =
            step_row_scroll_lag(0.0, 100.0, 120.0, 180.0, 3, dt, false, true, false);
        assert!(!flat_moving && flat_lag.abs() < 1e-6);

        // 6. Entering tightly tucked backing row (`gap = 1 px`) inherits parent lag at 12px & 24px
        //    so displayed hitboxes never overlap and click targets stay unambiguously owned.
        for parent_lag in [12.0_f32, MAX_CASCADE_LAG_PX] {
            let lead_base = Rect::from_min_size(pos2(0.0, 300.0), egui::vec2(400.0, 40.0));
            let bg_base = Rect::from_min_size(pos2(0.0, 341.0), egui::vec2(400.0, 28.0));
            let (bg_lag, bg_moving) = advance_visible_row_lag(
                0.0, parent_lag, 100.0, 112.0, 180.0, 4, dt, true, true, false, true,
            );
            assert!(bg_moving && (bg_lag - parent_lag).abs() < 1e-5);
            let lead_rect = lead_base.translate(egui::vec2(0.0, parent_lag));
            let bg_rect = bg_base.translate(egui::vec2(0.0, bg_lag));
            assert!(
                bg_rect.top() >= lead_rect.bottom() + 0.99,
                "tucked bg overlapped lead at parent_lag={parent_lag}: lead_bot={}, bg_top={}",
                lead_rect.bottom(),
                bg_rect.top()
            );
            // Clicking midpoints of displayed lead & backing rows resolves exclusively to each row
            assert!(
                lead_rect.contains(lead_rect.center()) && !bg_rect.contains(lead_rect.center())
            );
            assert!(bg_rect.contains(bg_rect.center()) && !lead_rect.contains(bg_rect.center()));
        }
    }
}
