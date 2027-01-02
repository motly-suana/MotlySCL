// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Apple Music-inspired Depth-Focus Synced & 60fps Karaoke Lyrics engine.
//!
//! Architecture & performance invariants:
//! 1. **Zero per-frame text re-shaping**: Every lyric line is laid out once using strictly
//!    2 rasterized font sizes (`bold(26.0)` lead, `semibold(18.0)` backing, `Color32::WHITE`)
//!    inside a quantized wrap-width bucket. Visual focus, color, hover, and edge dissolve are
//!    applied purely at mesh paint time so `epaint`'s `GalleyCache` hits 100% in steady state
//!    and never thrashes the font atlas.
//! 2. **Constant slot heights (0 px transition jump)**: Active, inactive, Karaoke ON, and
//!    Karaoke OFF rows share the exact same vertical slot metric. Advancing from line `i`
//!    to `i+1` never triggers height snaps or line-rewrap jumps.
//! 3. **Stepped Queue Depth Zoom + smooth distant opacity fade**: The active line snaps
//!    smoothly to crisp `1.00×` (1:1 native atlas), the immediate upcoming line stays clearly
//!    readable at `0.91×` (`52%` opacity), and farther lines step smaller (`0.85× -> 0.80× ->
//!    0.77×`) and softer (`32% -> 19% -> 11% -> 0%` edge dissolve) with ZERO GPU blur shaders
//!    and ZERO extra VRAM.
//! 4. **Monotonic live-sampled Karaoke clock**: Tracks live audio-engine position with a
//!    slew-rate-limited deadband PLL (zero 450 ms sawtooth surge/brake) and paints Karaoke in
//!    a single-pass sub-pixel per-vertex gradient mesh (zero moving `gl.scissor` pixel steps
//!    and zero double-blended glyph-edge shimmer).
//! 5. **Strict O(log N) viewport culling**: Only the ~8–12 visible rows are tessellated and
//!    drawn per frame; offscreen lines perform zero layout, mesh, or interaction work.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use egui::epaint::{Mesh, Vertex};
use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, ScrollArea, Sense, Shape,
    TextureId, Ui, Vec2,
};

use crate::api::lyrics::{LyricLine, SyncPrecision, TrackLyrics};
use crate::config::LyricsStyle;
use crate::i18n::{tr, Language};
use crate::ui::display_text::{display_text, needs_arabic_layout};
use crate::ui::lyrics_stage::{
    active_interlude_progress, advance_visible_row_lag, compute_lead_ranks,
    compute_queue_depth_targets, explicit_line_end_secs, interlude_dots_anchor, is_line_active_at,
    is_line_past_at, karaoke_unsung_ratio, natural_line_duration_secs, next_lead_time_after,
    next_lyric_wake_secs, resolve_focal_index, resolve_row_align, resolve_row_spacing,
    resolve_row_wrap_width, row_text_origin_and_pivot, smoothstep, snap_to_pixel,
    vertical_edge_dissolve, vertical_focal_proximity, LyricAlign, BASE_FONT_SIZE, BG_FONT_SIZE,
    BG_WORD_FLOAT_PX, FOCAL_ANCHOR_RATIO, LEAD_WORD_FLOAT_PX, LYRICS_SCROLL_RATE, MAX_DEPTH_SCALE,
    MAX_OVERLAP_LOOKBACK, ROW_PAD_X,
};
use crate::ui::theme::{
    anim_bool, backdrop_effects_enabled, bold, ease_out_cubic, lerp_color, regular, semibold,
    with_alpha, NP_TEXT_MUTED, NP_TEXT_SECONDARY,
};
use crate::ui::widgets::{chip_toggle, paint_spinner};

const WRAP_BUCKET_PX: f32 = 4.0;
/// Full width of the smooth analog per-vertex Karaoke light wave (logical px at 1.0× scale).
const KARAOKE_FEATHER_PX: f32 = 28.0;

const PLL_CLOCK_ID: &str = "motly_lyrics_pll_clock_v2";
const LAYOUT_CACHE_ID: &str = "motly_lyrics_layout_cache_v3";
const PLAIN_LAYOUT_CACHE_ID: &str = "motly_lyrics_plain_layout_cache_v1";
const SCROLL_META_ID: &str = "motly_lyrics_scroll_meta_v2";
const ROW_MOTION_ID: &str = "motly_lyrics_row_motion_v2";
const MAX_SLOT_COUNT_ID: &str = "motly_lyrics_max_slot_count_v1";
const PLAIN_TRACK_ID: &str = "motly_lyrics_plain_track_v2";

pub struct LyricsColumnProps<'a> {
    pub lyrics: Option<&'a TrackLyrics>,
    pub lyrics_busy: bool,
    pub lyrics_error: Option<&'a str>,
    pub position_secs: f64,
    pub is_playing: bool,
    pub playback_speed: f32,
    pub karaoke_enabled: bool,
    pub lyrics_style: LyricsStyle,
    pub sync_offset_secs: f32,
    pub accent: Color32,
    pub time: f64,
    pub lang: Language,
}

#[derive(Default)]
pub struct LyricsColumnAction {
    pub seek_secs: Option<f64>,
    pub fetch_lyrics: bool,
    pub fetch_lyrics_force: bool,
    pub set_sync_offset: Option<f32>,
    /// True only when 60/120fps VSync pacing is genuinely needed (active Karaoke sweep,
    /// interlude dots, or scroll/row ease). False in steady-state Karaoke-OFF / Plain mode.
    pub needs_smooth_pacing: bool,
    /// When `needs_smooth_pacing` is false during synced playback, exact seconds until
    /// the next lyric line transition so the runner sleeps at ~0% GPU/CPU in between.
    pub next_wake_secs: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SmoothLyricsClock {
    track_id: u64,
    visual_pos: f64,
    last_frame_time: f64,
    last_snap_pos: f64,
    last_snap_time: f64,
}

#[derive(Clone)]
struct CachedLyricRow {
    galley: Arc<egui::Galley>,
    slot_height: f32,
    text_height: f32,
    pad_top: f32,
    align: LyricAlign,
    is_rtl: bool,
    is_background: bool,
    /// Pre-computed Unicode scalar counts per `LyricWord` (0 per-frame UTF-8 counting).
    word_char_counts: Vec<usize>,
    total_word_chars: usize,
}

/// Monotonic generation bumped whenever `MotlyApp` replaces or clears `self.lyrics` so
/// `get_or_build_layout_cache` can skip 60 Hz full-song hashing in O(1) with zero ABA risk.
static LYRICS_DATA_GEN: AtomicU64 = AtomicU64::new(1);

/// Signals that active `TrackLyrics` data changed (loaded, refreshed, or cleared).
pub fn notify_lyrics_data_changed() {
    LYRICS_DATA_GEN.fetch_add(1, Ordering::AcqRel);
}

#[derive(Clone, Default)]
struct LyricsLayoutCache {
    track_id: u64,
    data_gen: u64,
    line_count: usize,
    synced_ptr: usize,
    content_sig: u64,
    wrap_w_bucket: i32,
    ppp_bits: u32,
    font_atlas_epoch: u64,
    is_light_theme: bool,
    has_duet: bool,
    rows: Vec<CachedLyricRow>,
    row_tops: Vec<f32>,
    lead_ranks: Vec<usize>,
    total_rows_h: f32,
}

#[derive(Clone)]
struct CachedPlainRow {
    galley: Option<Arc<egui::Galley>>,
    slot_height: f32,
    text_height: f32,
}

#[derive(Clone, Default)]
struct PlainLyricsLayoutCache {
    track_id: u64,
    plain_len: usize,
    content_sig: u64,
    wrap_w_bucket: i32,
    ppp_bits: u32,
    font_atlas_epoch: u64,
    is_light_theme: bool,
    rows: Vec<CachedPlainRow>,
    row_tops: Vec<f32>,
    total_rows_h: f32,
}

#[inline]
fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn synced_lyrics_content_sig(lyr: &TrackLyrics) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    h = fnv1a_update(h, &(lyr.synced.len() as u64).to_le_bytes());
    h = fnv1a_update(h, &[lyr.precision as u8]);
    if let Some(ref src) = lyr.source {
        h = fnv1a_update(h, src.as_bytes());
    }
    for line in &lyr.synced {
        h = fnv1a_update(h, &line.time_secs.to_bits().to_le_bytes());
        h = fnv1a_update(h, &line.end_secs.map_or(0_u64, f64::to_bits).to_le_bytes());
        h = fnv1a_update(h, &[u8::from(line.is_background), line.singer.unwrap_or(0)]);
        h = fnv1a_update(h, &(line.words.len() as u32).to_le_bytes());
        for w in &line.words {
            h = fnv1a_update(h, &(w.text.len() as u32).to_le_bytes());
            h = fnv1a_update(h, w.text.as_bytes());
            h = fnv1a_update(h, &w.time_secs.to_bits().to_le_bytes());
            h = fnv1a_update(h, &w.duration_secs.to_bits().to_le_bytes());
        }
        h = fnv1a_update(h, line.text.as_bytes());
    }
    h
}

fn plain_lyrics_content_sig(plain: &str) -> u64 {
    fnv1a_update(0xcbf2_9ce4_8422_2325, plain.as_bytes())
}

#[derive(Clone, Copy, Debug, Default)]
struct LyricsScrollMeta {
    track_id: u64,
    manual_until: f64,
    cur_off: f32,
    last_anim_time: f64,
    needs_reset: bool,
}

/// Compact per-row animated `(scale, alpha, act, row_lag)` slot (16 B/line while Lyrics is
/// open; 0 B when closed). `scale == 0.0` marks an uninitialized / offscreen slot so newly
/// entering rows snap cleanly onto their exact queue target with zero pop-in or stale carry-over.
#[derive(Clone, Copy, Debug, Default)]
struct RowMotion {
    scale: f32,
    alpha: f32,
    act: f32,
    row_lag: f32,
}

#[derive(Clone, Default)]
struct LyricsRowMotionCache {
    track_id: u64,
    data_gen: u64,
    rows: Vec<RowMotion>,
}

/// Advances one lyric row's `(scale, alpha, act)` exponentially toward `(target.0, target.1, is_active)`.
/// Returns `true` while the row is still easing so frame pacing stays smooth until settled.
fn step_row_motion(
    slot: &mut RowMotion,
    target: (f32, f32),
    dt: f32,
    is_active: bool,
    hovered: bool,
    snap_now: bool,
) -> bool {
    let (target_scale, target_alpha) = target;
    let target_act = if is_active { 1.0_f32 } else { 0.0_f32 };
    if snap_now || slot.scale <= 0.0 {
        slot.scale = target_scale;
        slot.alpha = target_alpha;
        slot.act = target_act;
        return false;
    }
    // Tightly synchronized with `LYRICS_SCROLL_RATE = 11.0 rad/s`:
    // - Active line zooms + brightens + activates together at `12.0 rad/s` (matching scroll
    //   arrival within ~12 ms so slide, zoom, and luminous sweep land on the exact same beat).
    // - Upcoming queue steps forward at exact `11.0 rad/s` lockstep with `ScrollArea`.
    // - Past lines relax scale & word-float smoothly together at `10.5 rad/s`.
    // Keeping `act_rate == alpha_rate` (`12.0`) on activation prevents any dark-dip or
    // brightness hump across the karaoke unsung-ratio handoff.
    let scale_rate = if is_active && target_scale > slot.scale {
        12.0_f32
    } else if target_scale > slot.scale {
        LYRICS_SCROLL_RATE
    } else {
        10.5_f32
    };
    let alpha_rate = if is_active || hovered {
        12.0_f32
    } else {
        LYRICS_SCROLL_RATE
    };
    let act_rate = if is_active { 12.0_f32 } else { 10.5_f32 };
    let ks = 1.0 - (-dt * scale_rate).exp();
    let ka = 1.0 - (-dt * alpha_rate).exp();
    let kact = 1.0 - (-dt * act_rate).exp();
    slot.scale += (target_scale - slot.scale) * ks;
    slot.alpha += (target_alpha - slot.alpha) * ka;
    slot.act += (target_act - slot.act) * kact;

    let mut moving = false;
    if (target_scale - slot.scale).abs() <= 0.0015 {
        slot.scale = target_scale;
    } else {
        moving = true;
    }
    if (target_alpha - slot.alpha).abs() <= 0.003 {
        slot.alpha = target_alpha;
    } else {
        moving = true;
    }
    if (target_act - slot.act).abs() <= 0.003 {
        slot.act = target_act;
    } else {
        moving = true;
    }
    moving
}

/// Computes exact wall-clock scroll step `dt` (clamped cleanly to 1..=66 ms so brief frame
/// hitches catch up smoothly instead of dragging in slow motion, using 16 ms when waking
/// from sparse sleep > 250 ms).
#[inline]
fn scroll_step_dt(now: f64, last_anim_time: f64) -> f32 {
    if last_anim_time <= 0.0 || now <= last_anim_time {
        return 0.016;
    }
    let raw = now - last_anim_time;
    if raw > 0.25 {
        0.016
    } else {
        (raw as f32).clamp(0.001, 0.066)
    }
}

/// Decides whether synced Lyrics playback should run at smooth 60 FPS focused / 30 FPS unfocused:
/// - Focused synced playback stays locked at steady 60 FPS even when Karaoke word-sweep is OFF
///   so every line transition glides smoothly without cold-start stutter or GPU clock-ramp lag.
/// - Unfocused Karaoke-OFF still sleeps between line boundaries (`next_lyric_wake_secs`) and
///   pausing/leaving Lyrics/Tray drops immediately to 0 Hz.
#[allow(clippy::too_many_arguments)]
#[inline]
const fn should_smooth_pace_lyrics(
    animations_on: bool,
    is_playing: bool,
    focused: bool,
    has_synced_lines: bool,
    scroll_animating: bool,
    row_animating: bool,
    karaoke_sweep_active: bool,
    bg_karaoke_active: bool,
    interlude_active: bool,
) -> bool {
    (animations_on && is_playing && focused && has_synced_lines)
        || scroll_animating
        || row_animating
        || karaoke_sweep_active
        || bg_karaoke_active
        || interlude_active
}

/// Drops only cached lyric `Galley` layout tables while preserving scroll position
/// (`LyricsScrollMeta`, `PLAIN_TRACK_ID`) and smooth playback clock state (used when
/// fonts or the glyph atlas are replaced mid-session).
pub fn clear_lyrics_layout_cache(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        d.remove_temp::<Arc<LyricsLayoutCache>>(Id::new(LAYOUT_CACHE_ID));
        d.remove_temp::<Arc<PlainLyricsLayoutCache>>(Id::new(PLAIN_LAYOUT_CACHE_ID));
    });
}

/// Reusable per-frame lyric draw descriptor (`'static` index into `cache.rows` / `lyr.synced`)
/// stored in a bounded thread-local scratch buffer (`<= 64` capacity, cleared on every frame
/// exit and shrunk to `0 B` in `clear_lyrics_cache`).
struct VisibleDrawIdx {
    idx: usize,
    row_rect: Rect,
    text_origin: Pos2,
    pivot: Pos2,
    galley: Arc<egui::Galley>,
    scale: f32,
    alpha: f32,
    act_t: f32,
    is_active: bool,
    is_past: bool,
    is_rtl: bool,
    hover_t: f32,
}

const MAX_VISIBLE_DRAWS_SCRATCH_CAP: usize = 64;

thread_local! {
    static VISIBLE_DRAWS_SCRATCH: RefCell<Vec<VisibleDrawIdx>> = const { RefCell::new(Vec::new()) };
}

struct VisibleDrawsGuard(Vec<VisibleDrawIdx>);

impl VisibleDrawsGuard {
    fn take(capacity_hint: usize) -> Self {
        let mut buf = VISIBLE_DRAWS_SCRATCH.with(|c| std::mem::take(&mut *c.borrow_mut()));
        buf.clear();
        buf.reserve(capacity_hint);
        Self(buf)
    }
}

impl Drop for VisibleDrawsGuard {
    fn drop(&mut self) {
        self.0.clear();
        if self.0.capacity() > MAX_VISIBLE_DRAWS_SCRATCH_CAP {
            self.0.shrink_to(MAX_VISIBLE_DRAWS_SCRATCH_CAP);
        }
        VISIBLE_DRAWS_SCRATCH.with(|c| {
            *c.borrow_mut() = std::mem::take(&mut self.0);
        });
    }
}

/// Drops cached lyric layout jobs, scroll metadata, smooth clock state, and resets
/// slot-indexed row activation animations so returning from Cover -> Lyrics never replays
/// stale fade-out/fade-in motion from previously visited slots.
pub fn clear_lyrics_cache(ctx: &egui::Context) {
    VISIBLE_DRAWS_SCRATCH.with(|c| {
        let mut buf = c.borrow_mut();
        buf.clear();
        buf.shrink_to_fit();
    });
    let has_any = ctx.data(|d| {
        d.get_temp::<Arc<LyricsLayoutCache>>(Id::new(LAYOUT_CACHE_ID))
            .is_some()
            || d.get_temp::<Arc<PlainLyricsLayoutCache>>(Id::new(PLAIN_LAYOUT_CACHE_ID))
                .is_some()
            || d.get_temp::<usize>(Id::new(MAX_SLOT_COUNT_ID)).unwrap_or(0) > 0
            || d.get_temp::<SmoothLyricsClock>(Id::new(PLL_CLOCK_ID))
                .is_some()
            || d.get_temp::<LyricsScrollMeta>(Id::new(SCROLL_META_ID))
                .is_some()
            || d.get_temp::<LyricsRowMotionCache>(Id::new(ROW_MOTION_ID))
                .is_some()
            || d.get_temp::<u64>(Id::new(PLAIN_TRACK_ID)).is_some()
    });
    if !has_any {
        return;
    }
    let layout_lines = ctx.data(|d| {
        d.get_temp::<Arc<LyricsLayoutCache>>(Id::new(LAYOUT_CACHE_ID))
            .map_or(0, |c| c.line_count)
    });
    let tracked_lines = ctx.data(|d| d.get_temp::<usize>(Id::new(MAX_SLOT_COUNT_ID)).unwrap_or(0));
    let prev_lines = layout_lines.max(tracked_lines);
    for i in 0..prev_lines {
        let row_id = Id::new(("motly_lyr_row_slot", i));
        ctx.animate_bool_with_time(row_id.with("hov"), false, 0.0);
    }
    clear_lyrics_layout_cache(ctx);
    ctx.animate_bool_with_time(Id::new("motly_lyr_manual_scroll"), false, 0.0);
    ctx.data_mut(|d| {
        d.remove_temp::<SmoothLyricsClock>(Id::new(PLL_CLOCK_ID));
        d.remove_temp::<LyricsScrollMeta>(Id::new(SCROLL_META_ID));
        d.remove_temp::<LyricsRowMotionCache>(Id::new(ROW_MOTION_ID));
        d.remove_temp::<usize>(Id::new(MAX_SLOT_COUNT_ID));
        d.remove_temp::<u64>(Id::new(PLAIN_TRACK_ID));
    });
}

/// Advances a monotonic phase-locked visual playback clock between periodic audio snapshots.
/// - Never jumps backwards on minor audio-buffer jitter during continuous playback.
/// - Snaps immediately on track changes, pause, or explicit seeks (`> 0.45s` jump).
fn advance_smooth_clock(
    prev: Option<SmoothLyricsClock>,
    track_id: u64,
    snap_pos: f64,
    now: f64,
    playing: bool,
    speed: f32,
) -> SmoothLyricsClock {
    let rate = f64::from(speed.clamp(0.5, 2.0));
    let Some(p) = prev.filter(|c| c.track_id == track_id) else {
        return SmoothLyricsClock {
            track_id,
            visual_pos: snap_pos,
            last_frame_time: now,
            last_snap_pos: snap_pos,
            last_snap_time: now,
        };
    };

    if !playing {
        return SmoothLyricsClock {
            track_id,
            visual_pos: snap_pos,
            last_frame_time: now,
            last_snap_pos: snap_pos,
            last_snap_time: now,
        };
    }

    let snap_changed = (snap_pos - p.last_snap_pos).abs() > 0.0005;
    let (anchor_pos, anchor_time) = if snap_changed {
        (snap_pos, now)
    } else {
        (p.last_snap_pos, p.last_snap_time)
    };

    // Detect explicit user seek or A-B loop jump
    if (snap_pos - p.visual_pos).abs() > 0.45 {
        return SmoothLyricsClock {
            track_id,
            visual_pos: snap_pos,
            last_frame_time: now,
            last_snap_pos: snap_pos,
            last_snap_time: now,
        };
    }

    // After a deliberate sparse sleep (e.g. Karaoke-OFF waiting for the next lyric boundary),
    // re-anchor cleanly onto the fresh audio snapshot rather than capping advancement to 100ms
    // and leaving the newly entered lyric line inactive.
    let raw_dt = (now - p.last_frame_time).max(0.0);
    if snap_changed && raw_dt > 0.15 {
        return SmoothLyricsClock {
            track_id,
            visual_pos: snap_pos.max(p.visual_pos),
            last_frame_time: now,
            last_snap_pos: snap_pos,
            last_snap_time: now,
        };
    }

    let frame_dt = raw_dt.min(0.10);
    // Cap stale-snapshot extrapolation to 0.20 song-seconds (well above 10-30ms WASAPI/CPAL
    // buffer quanta and well below the 0.45s seek snap cliff across all playback speeds 0.5x-2.0x)
    // so brief audio stalls coast gently to the cap and wait instead of racing into a reverse snap.
    let stale_song = (now - anchor_time).max(0.0) * rate;
    let target = anchor_pos + stale_song.min(0.20);

    let advance = frame_dt * rate;
    let predicted = p.visual_pos + advance;
    let err = target - predicted;
    // Two-tier phase lock:
    // - Small audio-buffer jitter (`|err| < 25ms`) stays inside a silky deadband (`1.5 rad/s`,
    //   15% slew) so 10-25ms WASAPI/CPAL quanta never wobble karaoke sweep velocity.
    // - Genuine drift (`>= 25ms`) uses a speed-independent wall-clock correction ceiling so
    //   250ms forward drift converges within ~0.55s across 0.5x/1.0x/2.0x, while negative
    //   correction (post-buffering lead) brakes smoothly up to 85% of frame advance (strictly
    //   monotonic, zero backward jump).
    let (pull_rate, max_corr) = if err.abs() < 0.025 {
        (1.5, advance * 0.15)
    } else if err < 0.0 {
        (6.5, (frame_dt * 0.50).min(advance * 0.85))
    } else {
        (6.5, frame_dt * 0.50)
    };
    let raw_corr = err * (1.0 - (-frame_dt * pull_rate).exp());
    let mut corrected = predicted + raw_corr.clamp(-max_corr, max_corr);
    if stale_song >= 0.20 {
        corrected = corrected.min(target.max(p.visual_pos));
    }

    // Monotonic guard: never step backwards on audio-buffer jitter
    let visual_pos = corrected.max(p.visual_pos);

    SmoothLyricsClock {
        track_id,
        visual_pos,
        last_frame_time: now,
        last_snap_pos: anchor_pos,
        last_snap_time: anchor_time,
    }
}

fn smooth_playback_position(
    ctx: &egui::Context,
    track_id: u64,
    snap_pos: f64,
    now: f64,
    playing: bool,
    speed: f32,
) -> f64 {
    let id = Id::new(PLL_CLOCK_ID);
    let prev = ctx.data(|d| d.get_temp::<SmoothLyricsClock>(id));
    let next = advance_smooth_clock(prev, track_id, snap_pos, now, playing, speed);
    ctx.data_mut(|d| d.insert_temp(id, next));
    next.visual_pos
}

/// Pre-computes Unicode scalar counts for each timed word once when building the layout cache.
/// Operates strictly on `chars().count()`, never slicing raw UTF-8 byte offsets (100% safe for
/// Vietnamese diacritics, CJK, and multi-codepoint emoji).
fn precompute_word_char_counts(line: &LyricLine) -> (Vec<usize>, usize) {
    if line.words.is_empty() {
        return (Vec::new(), 0);
    }
    let mut counts = Vec::with_capacity(line.words.len());
    let mut total = 0usize;
    for w in &line.words {
        let c = w.text.chars().count().max(1);
        counts.push(c);
        total = total.saturating_add(c);
    }
    (counts, total)
}

/// Computes continuous word-level character progress `(filled_chars, total_chars)` using
/// pre-computed per-word char counts (zero per-frame UTF-8 scanning).
fn karaoke_word_char_progress_cached(
    line: &LyricLine,
    word_char_counts: &[usize],
    total_word_chars: usize,
    pos: f64,
) -> Option<(f64, usize)> {
    if line.words.is_empty() || word_char_counts.len() != line.words.len() {
        return karaoke_word_char_progress(line, pos);
    }
    if total_word_chars == 0 {
        return Some((1.0, 1));
    }
    let mut filled = 0.0_f64;
    for (w, &wc) in line.words.iter().zip(word_char_counts.iter()) {
        let w_chars = wc.max(1) as f64;
        if pos >= w.time_secs + w.duration_secs {
            filled += w_chars;
        } else if pos > w.time_secs {
            let frac = ((pos - w.time_secs) / w.duration_secs.max(0.04)).clamp(0.0, 1.0);
            filled += w_chars * frac;
            break;
        } else {
            break;
        }
    }
    Some((filled.clamp(0.0, total_word_chars as f64), total_word_chars))
}

/// Computes continuous word-level character progress `(filled_chars, total_chars)` when exact
/// word timestamps exist (LRCLIB lyricsfile / LyricsPlus / NetEase YRC / Enhanced LRC).
fn karaoke_word_char_progress(line: &LyricLine, pos: f64) -> Option<(f64, usize)> {
    if line.words.is_empty() {
        return None;
    }
    let (counts, total_chars) = precompute_word_char_counts(line);
    karaoke_word_char_progress_cached(line, &counts, total_chars, pos)
}

/// Zero-allocation continuous karaoke fill progress `0.0..=1.0` using precomputed
/// word char counts from `LyricsLayoutCache`, matching `lyrics_stage` duration rules.
fn karaoke_line_progress_cached(
    line: &LyricLine,
    word_char_counts: &[usize],
    total_word_chars: usize,
    next_time: Option<f64>,
    pos: f64,
) -> f32 {
    if let Some((filled, total_chars)) =
        karaoke_word_char_progress_cached(line, word_char_counts, total_word_chars, pos)
    {
        return (filled / total_chars as f64).clamp(0.0, 1.0) as f32;
    }
    let natural_cap = natural_line_duration_secs(line);
    if let Some(explicit_end) = explicit_line_end_secs(line) {
        return ((pos - line.time_secs) / (explicit_end - line.time_secs).max(0.08)).clamp(0.0, 1.0)
            as f32;
    }
    let end = next_time
        .filter(|&t| t > line.time_secs + 0.15)
        .map(|t| t.min(line.time_secs + natural_cap))
        .unwrap_or(
            line.time_secs
                + if line.is_background {
                    natural_cap
                } else {
                    natural_cap.min(4.5)
                },
        );
    ((pos - line.time_secs) / (end - line.time_secs).max(0.25)).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
fn karaoke_line_progress(line: &LyricLine, next_time: Option<f64>, pos: f64) -> f32 {
    let (counts, total) = precompute_word_char_counts(line);
    karaoke_line_progress_cached(line, &counts, total, next_time, pos)
}

/// Maps continuous Karaoke progress onto an exact proportional-font pixel offset along
/// `galley.rows`: for word-timed lyrics (`line.words`), advances across actual glyph widths
/// so narrow vs. wide glyphs (`i` vs `W`/CJK/Vietnamese) sweep at true vocal timing without drift.
fn karaoke_target_px(
    galley: &egui::Galley,
    line: &LyricLine,
    word_char_counts: &[usize],
    total_word_chars: usize,
    next_time: Option<f64>,
    pos: f64,
    total_w: f32,
) -> f32 {
    if let Some((filled, total_chars)) =
        karaoke_word_char_progress_cached(line, word_char_counts, total_word_chars, pos)
    {
        let total_glyphs: usize = galley.rows.iter().map(|r| r.row.glyphs.len()).sum();
        if total_glyphs > 0 && total_chars > 0 {
            let target_glyph = (filled / total_chars as f64) * total_glyphs as f64;
            let whole = (target_glyph.floor() as usize).min(total_glyphs);
            let frac = (target_glyph - target_glyph.floor()).clamp(0.0, 1.0) as f32;
            let mut seen = 0usize;
            let mut px = 0.0_f32;
            for placed in &galley.rows {
                let row_w = placed.rect().width().max(1.0);
                let row_glyphs = &placed.row.glyphs;
                if seen + row_glyphs.len() <= whole {
                    seen += row_glyphs.len();
                    px += row_w;
                    continue;
                }
                let local_idx = whole.saturating_sub(seen);
                let mut local_px = 0.0_f32;
                for g in row_glyphs.iter().take(local_idx) {
                    local_px += g.advance_width.max(0.0);
                }
                if let Some(g) = row_glyphs.get(local_idx) {
                    local_px += g.advance_width.max(0.0) * frac;
                }
                return (px + local_px.min(row_w)).clamp(0.0, total_w);
            }
            return total_w;
        }
    }
    total_w
        * karaoke_line_progress_cached(line, word_char_counts, total_word_chars, next_time, pos)
            .clamp(0.0, 1.0)
}

/// Smooth analog highlight curve `0.0..=1.0` across `[sweep_x - feather/2, sweep_x + feather/2]`.
#[inline]
fn karaoke_glow_t(x: f32, sweep_x: f32, feather: f32) -> f32 {
    let half = (feather * 0.5).max(1.0);
    1.0 - smoothstep(sweep_x - half, sweep_x + half, x)
}

fn get_or_build_layout_cache(
    ui: &Ui,
    lyr: &TrackLyrics,
    text_max_w: f32,
) -> Arc<LyricsLayoutCache> {
    // MAX_DEPTH_SCALE is 1.00 (1:1 crisp atlas rendering), so we reclaim the full column width
    // without reserving horizontal bloat margin.
    let safe_wrap_w =
        ((text_max_w / MAX_DEPTH_SCALE).floor() / WRAP_BUCKET_PX).floor() * WRAP_BUCKET_PX;
    let safe_wrap_w = safe_wrap_w.max(24.0);
    let wrap_w_bucket = safe_wrap_w as i32;
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let font_atlas_epoch = crate::ui::theme::active_font_atlas_generation(ui.ctx());
    let light_theme = crate::ui::theme::is_light_theme();
    let data_gen = LYRICS_DATA_GEN.load(Ordering::Acquire);
    let synced_ptr = lyr.synced.as_ptr() as usize;
    let cache_id = Id::new(LAYOUT_CACHE_ID);

    let cached_opt = ui
        .ctx()
        .data(|d| d.get_temp::<Arc<LyricsLayoutCache>>(cache_id));

    // O(1) hot-frame fast path: skip full-song FNV-1a hashing and `has_duet` scan at 60 Hz
    // while `LYRICS_DATA_GEN` proves the active `TrackLyrics` has not been replaced or refreshed.
    if let Some(ref cached) = cached_opt {
        if cached.data_gen == data_gen
            && cached.track_id == lyr.track_id
            && cached.line_count == lyr.synced.len()
            && cached.synced_ptr == synced_ptr
            && cached.wrap_w_bucket == wrap_w_bucket
            && cached.ppp_bits == ppp_bits
            && cached.font_atlas_epoch == font_atlas_epoch
            && cached.is_light_theme == light_theme
        {
            return Arc::clone(cached);
        }
    }

    let has_duet = lyr.has_duet();
    let content_sig = synced_lyrics_content_sig(lyr);

    if let Some(cached) = cached_opt {
        if cached.track_id == lyr.track_id
            && cached.line_count == lyr.synced.len()
            && cached.content_sig == content_sig
            && cached.wrap_w_bucket == wrap_w_bucket
            && cached.ppp_bits == ppp_bits
            && cached.font_atlas_epoch == font_atlas_epoch
            && cached.is_light_theme == light_theme
            && cached.has_duet == has_duet
        {
            let mut refreshed = (*cached).clone();
            refreshed.data_gen = data_gen;
            refreshed.synced_ptr = synced_ptr;
            let refreshed = Arc::new(refreshed);
            ui.ctx()
                .data_mut(|d| d.insert_temp(cache_id, Arc::clone(&refreshed)));
            return refreshed;
        }
    }

    let lead_font = bold(BASE_FONT_SIZE);
    let bg_font = semibold(BG_FONT_SIZE);
    let mut rows = Vec::with_capacity(lyr.synced.len());
    let mut row_tops = Vec::with_capacity(lyr.synced.len());
    let mut cursor_y = 0.0_f32;

    for (i, line) in lyr.synced.iter().enumerate() {
        let is_rtl = needs_arabic_layout(&line.text);
        let align = resolve_row_align(&lyr.synced, i, has_duet, is_rtl);
        let row_wrap_w = resolve_row_wrap_width(safe_wrap_w, align, has_duet);
        let visual = display_text(&line.text).into_owned();
        let font = if line.is_background {
            bg_font.clone()
        } else {
            lead_font.clone()
        };
        let min_h = if line.is_background {
            BG_FONT_SIZE * 1.15
        } else {
            BASE_FONT_SIZE * 1.15
        };
        let mut job = egui::text::LayoutJob::simple(visual, font, Color32::WHITE, row_wrap_w);
        job.halign = match align {
            LyricAlign::Left | LyricAlign::LeftFull => egui::Align::LEFT,
            LyricAlign::Right => egui::Align::RIGHT,
        };
        let galley = ui.painter().layout_job(job);
        let text_h = galley.size().y.max(min_h);
        let spacing = resolve_row_spacing(&lyr.synced, i);
        let slot_height = text_h + spacing.pad_top + spacing.pad_bot;
        let (word_char_counts, total_word_chars) = precompute_word_char_counts(line);

        row_tops.push(cursor_y);
        cursor_y += slot_height + spacing.gap_after;
        rows.push(CachedLyricRow {
            galley,
            slot_height,
            text_height: text_h,
            pad_top: spacing.pad_top,
            align,
            is_rtl,
            is_background: line.is_background,
            word_char_counts,
            total_word_chars,
        });
    }

    let lead_ranks = compute_lead_ranks(&lyr.synced);
    let cache = Arc::new(LyricsLayoutCache {
        track_id: lyr.track_id,
        data_gen,
        line_count: lyr.synced.len(),
        synced_ptr,
        content_sig,
        wrap_w_bucket,
        ppp_bits,
        font_atlas_epoch,
        is_light_theme: light_theme,
        has_duet,
        rows,
        row_tops,
        lead_ranks,
        total_rows_h: cursor_y,
    });
    ui.ctx().data_mut(|d| {
        let prev = d.get_temp::<usize>(Id::new(MAX_SLOT_COUNT_ID)).unwrap_or(0);
        d.insert_temp(Id::new(MAX_SLOT_COUNT_ID), prev.max(cache.line_count));
        d.insert_temp(cache_id, Arc::clone(&cache));
    });
    crate::ui::theme::record_font_atlas_high_water(ui.ctx());
    cache
}

fn get_or_build_plain_layout_cache(
    ui: &Ui,
    track_id: u64,
    plain: &str,
    avail_w: f32,
) -> Arc<PlainLyricsLayoutCache> {
    let wrap_w = ((avail_w / WRAP_BUCKET_PX).floor() * WRAP_BUCKET_PX).max(24.0);
    let wrap_w_bucket = wrap_w as i32;
    let ppp_bits = ui.ctx().pixels_per_point().to_bits();
    let font_atlas_epoch = crate::ui::theme::active_font_atlas_generation(ui.ctx());
    let light_theme = crate::ui::theme::is_light_theme();
    let content_sig = plain_lyrics_content_sig(plain);
    let cache_id = Id::new(PLAIN_LAYOUT_CACHE_ID);

    if let Some(cached) = ui
        .ctx()
        .data(|d| d.get_temp::<Arc<PlainLyricsLayoutCache>>(cache_id))
    {
        if cached.track_id == track_id
            && cached.plain_len == plain.len()
            && cached.content_sig == content_sig
            && cached.wrap_w_bucket == wrap_w_bucket
            && cached.ppp_bits == ppp_bits
            && cached.font_atlas_epoch == font_atlas_epoch
            && cached.is_light_theme == light_theme
        {
            return cached;
        }
    }

    let font = semibold(20.0);
    let mut rows = Vec::new();
    let mut row_tops = Vec::new();
    let mut cursor_y = 0.0_f32;

    for raw_line in plain.lines() {
        row_tops.push(cursor_y);
        if raw_line.trim().is_empty() {
            let slot_height = 14.0_f32;
            cursor_y += slot_height;
            rows.push(CachedPlainRow {
                galley: None,
                slot_height,
                text_height: 0.0,
            });
            continue;
        }
        let visual = display_text(raw_line).into_owned();
        let job = egui::text::LayoutJob::simple(visual, font.clone(), Color32::WHITE, wrap_w);
        let galley = ui.painter().layout_job(job);
        let text_h = galley.size().y.max(22.0);
        let slot_height = text_h + 10.0;
        cursor_y += slot_height;
        rows.push(CachedPlainRow {
            galley: Some(galley),
            slot_height,
            text_height: text_h,
        });
    }

    let cache = Arc::new(PlainLyricsLayoutCache {
        track_id,
        plain_len: plain.len(),
        content_sig,
        wrap_w_bucket,
        ppp_bits,
        font_atlas_epoch,
        is_light_theme: light_theme,
        rows,
        row_tops,
        total_rows_h: cursor_y,
    });
    ui.ctx()
        .data_mut(|d| d.insert_temp(cache_id, Arc::clone(&cache)));
    crate::ui::theme::record_font_atlas_high_water(ui.ctx());
    cache
}

/// Builds a scaled, vertically edge-dissolved `Mesh` from a single `PlacedRow` without
/// mutating or cloning the cached `Galley`, matching `epaint::Tessellator::tessellate_text`
/// premultiplied sRGB color semantics exactly.
#[allow(clippy::too_many_arguments)]
fn build_scaled_placed_row_mesh(
    placed_row: &egui::epaint::text::PlacedRow,
    text_origin: Pos2,
    pivot: Pos2,
    scale: f32,
    y_offset: f32,
    tint_rgb: Color32,
    base_alpha: f32,
    viewport: Rect,
    uv_norm: Vec2,
    out: &mut Mesh,
) {
    let src_mesh = &placed_row.row.visuals.mesh;
    if src_mesh.is_empty() || base_alpha <= 0.002 {
        return;
    }
    let raw_row_origin = text_origin + placed_row.pos.to_vec2();
    let idx_offset = out.vertices.len() as u32;
    out.indices
        .extend(src_mesh.indices.iter().map(|&idx| idx + idx_offset));
    out.vertices.reserve(src_mesh.vertices.len());

    let glyph_range = &placed_row.row.visuals.glyph_vertex_range;
    for (vi, v) in src_mesh.vertices.iter().enumerate() {
        let raw_pos = raw_row_origin + v.pos.to_vec2();
        let mut scaled_pos = pivot + (raw_pos - pivot) * scale;
        scaled_pos.y += y_offset;
        let dissolve = vertical_edge_dissolve(scaled_pos.y, viewport);
        let a = (base_alpha * dissolve).clamp(0.0, 1.0);
        let col = if glyph_range.contains(&vi) {
            tint_rgb.gamma_multiply(a)
        } else {
            v.color.gamma_multiply(a)
        };
        out.vertices.push(Vertex {
            pos: scaled_pos,
            uv: pos2(v.uv.x * uv_norm.x, v.uv.y * uv_norm.y),
            color: col,
        });
    }
}

/// Paints a cached `Galley` with smooth scale around `pivot`, optional vertical settle offset,
/// and per-vertex viewport dissolve.
#[allow(clippy::too_many_arguments)]
fn paint_scaled_galley(
    painter: &egui::Painter,
    galley: &egui::Galley,
    text_origin: Pos2,
    pivot: Pos2,
    scale: f32,
    y_offset: f32,
    tint_rgb: Color32,
    alpha: f32,
    viewport: Rect,
    uv_norm: Vec2,
) {
    if alpha <= 0.003 || galley.is_empty() {
        return;
    }
    let mut mesh = Mesh::with_texture(TextureId::default());
    mesh.vertices.reserve(galley.num_vertices);
    mesh.indices.reserve(galley.num_indices);
    for placed in &galley.rows {
        build_scaled_placed_row_mesh(
            placed,
            text_origin,
            pivot,
            scale,
            y_offset,
            tint_rgb,
            alpha,
            viewport,
            uv_norm,
            &mut mesh,
        );
    }
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
    }
}

/// Appends a single scaled Karaoke `PlacedRow` into `out` in ONE pass using hardware
/// per-vertex sub-pixel color interpolation and per-glyph vertical float (`float_lift_px`).
/// Evaluating vertical lift at each glyph quad's horizontal center keeps glyphs strictly
/// upright (zero shear) while lifting each syllable smoothly as the luminous wave passes.
#[allow(clippy::too_many_arguments)]
fn build_scaled_karaoke_row_mesh(
    placed_row: &egui::epaint::text::PlacedRow,
    text_origin: Pos2,
    pivot: Pos2,
    scale: f32,
    float_lift_px: f32,
    bright_rgb: Color32,
    unsung_alpha: f32,
    line_alpha: f32,
    sweep_x: f32,
    feather_px: f32,
    viewport: Rect,
    uv_norm: Vec2,
    out: &mut Mesh,
) {
    let src_mesh = &placed_row.row.visuals.mesh;
    if src_mesh.is_empty() || line_alpha <= 0.002 {
        return;
    }
    let raw_row_origin = text_origin + placed_row.pos.to_vec2();
    let half_f = (feather_px * 0.5).max(1.0);
    let f_lo = sweep_x - half_f;
    let f_hi = sweep_x + half_f;

    let color_at = |x: f32, y: f32| -> Color32 {
        let glow_t = karaoke_glow_t(x, sweep_x, feather_px);
        let dissolve = vertical_edge_dissolve(y, viewport);
        let rgb = lerp_color(Color32::WHITE, bright_rgb, glow_t);
        let a = ((unsung_alpha + (line_alpha - unsung_alpha) * glow_t) * dissolve).clamp(0.0, 1.0);
        rgb.gamma_multiply(a)
    };

    // Standard `epaint` non-italic glyph quads are emitted in 4-vertex groups `[LT, RT, LB, RB]`.
    if src_mesh.vertices.len().is_multiple_of(4)
        && placed_row.row.visuals.glyph_vertex_range == (0..src_mesh.vertices.len())
    {
        out.vertices.reserve(src_mesh.vertices.len() + 12);
        out.indices.reserve(src_mesh.indices.len() + 18);

        for quad in src_mesh.vertices.as_chunks::<4>().0 {
            let p_lt = pivot + (raw_row_origin + quad[0].pos.to_vec2() - pivot) * scale;
            let p_rt = pivot + (raw_row_origin + quad[1].pos.to_vec2() - pivot) * scale;
            let p_lb = pivot + (raw_row_origin + quad[2].pos.to_vec2() - pivot) * scale;
            let x0 = p_lt.x;
            let x1 = p_rt.x;
            let quad_lift = if float_lift_px > 0.0 {
                karaoke_glow_t(0.5 * (x0 + x1), sweep_x, feather_px) * float_lift_px
            } else {
                0.0
            };
            let y0 = p_lt.y - quad_lift;
            let y1 = p_lb.y - quad_lift;
            let u0 = quad[0].uv.x * uv_norm.x;
            let u1 = quad[1].uv.x * uv_norm.x;
            let v0 = quad[0].uv.y * uv_norm.y;
            let v1 = quad[2].uv.y * uv_norm.y;
            let dx = x1 - x0;

            // Collect exact sub-pixel split cuts strictly inside this glyph quad (at most 3).
            let mut xs = [x0, 0.0, 0.0, 0.0, 0.0];
            let mut n = 1usize;
            if dx > 0.5 && x1 > f_lo && x0 < f_hi {
                for cut in [f_lo, sweep_x, f_hi] {
                    if cut > xs[n - 1] + 0.25 && cut < x1 - 0.25 {
                        xs[n] = cut;
                        n += 1;
                    }
                }
            }
            xs[n] = x1;
            n += 1;

            let inv_dx = if dx.abs() > 1e-4 { 1.0 / dx } else { 0.0 };
            for pair in xs[..n].windows(2) {
                let xa = pair[0];
                let xb = pair[1];
                let ta = ((xa - x0) * inv_dx).clamp(0.0, 1.0);
                let tb = ((xb - x0) * inv_dx).clamp(0.0, 1.0);
                let ua = u0 + (u1 - u0) * ta;
                let ub = u0 + (u1 - u0) * tb;

                let idx = out.vertices.len() as u32;
                out.indices
                    .extend_from_slice(&[idx, idx + 1, idx + 2, idx + 2, idx + 1, idx + 3]);
                out.vertices.extend_from_slice(&[
                    Vertex {
                        pos: pos2(xa, y0),
                        uv: pos2(ua, v0),
                        color: color_at(xa, y0),
                    },
                    Vertex {
                        pos: pos2(xb, y0),
                        uv: pos2(ub, v0),
                        color: color_at(xb, y0),
                    },
                    Vertex {
                        pos: pos2(xa, y1),
                        uv: pos2(ua, v1),
                        color: color_at(xa, y1),
                    },
                    Vertex {
                        pos: pos2(xb, y1),
                        uv: pos2(ub, v1),
                        color: color_at(xb, y1),
                    },
                ]);
            }
        }
        return;
    }

    // Fallback for any unexpected non-quad layout geometry: evaluate vertical lift at the
    // row's horizontal midpoint so vertices lift uniformly without shearing.
    let idx_offset = out.vertices.len() as u32;
    out.indices
        .extend(src_mesh.indices.iter().map(|&idx| idx + idx_offset));
    out.vertices.reserve(src_mesh.vertices.len());
    let row_lift = if float_lift_px > 0.0 {
        let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
        for v in &src_mesh.vertices {
            let sx = pivot.x + (raw_row_origin.x + v.pos.x - pivot.x) * scale;
            min_x = min_x.min(sx);
            max_x = max_x.max(sx);
        }
        let cx = if min_x.is_finite() && max_x.is_finite() {
            0.5 * (min_x + max_x)
        } else {
            pivot.x
        };
        karaoke_glow_t(cx, sweep_x, feather_px) * float_lift_px
    } else {
        0.0
    };
    for v in &src_mesh.vertices {
        let mut scaled_pos = pivot + (raw_row_origin + v.pos.to_vec2() - pivot) * scale;
        scaled_pos.y -= row_lift;
        out.vertices.push(Vertex {
            pos: scaled_pos,
            uv: pos2(v.uv.x * uv_norm.x, v.uv.y * uv_norm.y),
            color: color_at(scaled_pos.x, scaled_pos.y),
        });
    }
}

/// Builds the single-pass scaled Karaoke `Mesh` across all rows of `galley` (pure helper
/// shared by `paint_scaled_karaoke_galley` and multi-line geometry tests).
#[allow(clippy::too_many_arguments)]
fn build_scaled_karaoke_galley_mesh(
    galley: &egui::Galley,
    line: &LyricLine,
    word_char_counts: &[usize],
    total_word_chars: usize,
    next_time: Option<f64>,
    smooth_pos: f64,
    text_origin: Pos2,
    pivot: Pos2,
    scale: f32,
    float_lift_px: f32,
    unsung_ratio: f32,
    bright_rgb: Color32,
    line_alpha: f32,
    viewport: Rect,
    uv_norm: Vec2,
) -> Option<Mesh> {
    if line_alpha <= 0.003 || galley.is_empty() {
        return None;
    }

    let unsung_alpha = (line_alpha * unsung_ratio.clamp(0.0, 1.0)).clamp(0.0, line_alpha);
    let total_w: f32 = galley
        .rows
        .iter()
        .map(|row| row.rect().width().max(1.0))
        .sum();
    if total_w <= 0.5 {
        return None;
    }

    let target_px = karaoke_target_px(
        galley,
        line,
        word_char_counts,
        total_word_chars,
        next_time,
        smooth_pos,
        total_w,
    );
    let frac = (target_px / total_w).clamp(0.0, 1.0);
    // Sweep virtual distance from `-half_f` (100% unsung) to `total_w + half_f` (100% sung)
    // so the luminous edge enters and exits cleanly with zero sudden pop on row boundaries.
    let half_f_unscaled = KARAOKE_FEATHER_PX * 0.5;
    let sweep_dist = -half_f_unscaled + (total_w + KARAOKE_FEATHER_PX) * frac;
    let feather_scaled = KARAOKE_FEATHER_PX * scale;

    let mut mesh = Mesh::with_texture(TextureId::default());
    mesh.vertices.reserve(galley.num_vertices + 16);
    mesh.indices.reserve(galley.num_indices + 24);

    let mut row_start_px = 0.0_f32;
    for placed in &galley.rows {
        let rr = placed.rect();
        let rw = rr.width().max(1.0);
        let scaled_left = pivot.x + (text_origin.x + rr.left() - pivot.x) * scale;
        let row_sweep_local = sweep_dist - row_start_px;
        let sweep_x = scaled_left + row_sweep_local * scale;

        build_scaled_karaoke_row_mesh(
            placed,
            text_origin,
            pivot,
            scale,
            float_lift_px,
            bright_rgb,
            unsung_alpha,
            line_alpha,
            sweep_x,
            feather_scaled,
            viewport,
            uv_norm,
            &mut mesh,
        );
        row_start_px += rw;
    }

    (!mesh.is_empty()).then_some(mesh)
}

/// Paints the active Karaoke lyric line in ONE single mesh draw using sub-pixel per-vertex
/// luminous wave interpolation (zero moving `gl.scissor` pixel quantization, zero alpha-haloing).
#[allow(clippy::too_many_arguments)]
fn paint_scaled_karaoke_galley(
    painter: &egui::Painter,
    galley: &egui::Galley,
    line: &LyricLine,
    word_char_counts: &[usize],
    total_word_chars: usize,
    next_time: Option<f64>,
    smooth_pos: f64,
    text_origin: Pos2,
    pivot: Pos2,
    scale: f32,
    float_lift_px: f32,
    unsung_ratio: f32,
    bright_rgb: Color32,
    line_alpha: f32,
    viewport: Rect,
    uv_norm: Vec2,
) {
    if let Some(mesh) = build_scaled_karaoke_galley_mesh(
        galley,
        line,
        word_char_counts,
        total_word_chars,
        next_time,
        smooth_pos,
        text_origin,
        pivot,
        scale,
        float_lift_px,
        unsung_ratio,
        bright_rgb,
        line_alpha,
        viewport,
        uv_norm,
    ) {
        painter.add(Shape::mesh(mesh));
    }
}

/// Renders the right-hand Apple Music Depth-Focus Synced & Karaoke Lyrics column.
pub fn render_lyrics_column(
    ui: &mut Ui,
    rect: Rect,
    props: LyricsColumnProps<'_>,
) -> LyricsColumnAction {
    let mut action = LyricsColumnAction::default();
    let s = tr(props.lang);
    let mut lyr_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));

    if props.lyrics_busy {
        lyr_ui.add_space(rect.height() * 0.36);
        lyr_ui.vertical_centered(|ui| {
            let (sr, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            paint_spinner(ui.painter(), sr.center(), 11.0, props.time, props.accent);
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(s.lyrics_searching)
                    .font(regular(14.0))
                    .color(NP_TEXT_SECONDARY),
            );
        });
        return action;
    }

    let Some(lyr) = props.lyrics else {
        lyr_ui.add_space(rect.height() * 0.36);
        lyr_ui.vertical_centered(|ui| {
            let msg = match props.lyrics_error {
                Some("No lyrics found for this track") | None => s.lyrics_not_found,
                Some(other) => other,
            };
            ui.label(
                egui::RichText::new(msg)
                    .font(semibold(16.0))
                    .color(NP_TEXT_MUTED),
            );
            ui.add_space(12.0);
            if chip_toggle(ui, s.lyrics_retry, false, props.accent).clicked() {
                action.fetch_lyrics = true;
                action.fetch_lyrics_force = true;
            }
        });
        return action;
    };

    if lyr.instrumental {
        lyr_ui.add_space(rect.height() * 0.38);
        lyr_ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(s.lyrics_instrumental)
                    .font(bold(22.0))
                    .color(NP_TEXT_SECONDARY),
            );
        });
        return action;
    }

    if lyr.has_non_blank_synced() {
        render_synced_depth_lyrics(&mut lyr_ui, rect, lyr, &props, &mut action);
    } else if let Some(ref plain) = lyr.plain {
        render_plain_lyrics(&mut lyr_ui, rect, lyr, plain, props.lang, props.accent);
    }

    action
}

fn paint_interlude_dots(
    painter: &egui::Painter,
    anchor: Pos2,
    progress: f32,
    time: f64,
    bright_rgb: Color32,
    viewport: Rect,
) {
    let dissolve = vertical_edge_dissolve(anchor.y, viewport);
    if dissolve <= 0.01 {
        return;
    }
    let pulse = 0.5 + 0.5 * ((time * 2.6).sin() as f32);
    for dot in 0..3usize {
        let seg_lo = dot as f32 / 3.0;
        let seg_hi = (dot + 1) as f32 / 3.0;
        let fill = ((progress - seg_lo) / (seg_hi - seg_lo)).clamp(0.0, 1.0);
        let alpha = ((0.24 + 0.66 * fill) * (0.86 + 0.14 * pulse) * dissolve).clamp(0.0, 1.0);
        let r = 3.8 + 1.4 * fill;
        let cx = anchor.x + dot as f32 * 14.0;
        painter.circle_filled(pos2(cx, anchor.y), r, bright_rgb.gamma_multiply(alpha));
    }
}

fn render_synced_depth_lyrics(
    lyr_ui: &mut Ui,
    rect: Rect,
    lyr: &TrackLyrics,
    props: &LyricsColumnProps<'_>,
    action: &mut LyricsColumnAction,
) {
    let s = tr(props.lang);
    let smooth_pos = smooth_playback_position(
        lyr_ui.ctx(),
        lyr.track_id,
        props.position_secs,
        props.time,
        props.is_playing,
        props.playback_speed,
    );
    let sync_offset = f64::from(props.sync_offset_secs.clamp(-30.0, 30.0));
    let effective_pos = (smooth_pos + sync_offset).max(0.0);
    // Primary focal line prefers lead vocals; falls back to any line if only background started.
    let focal_idx = resolve_focal_index(&lyr.synced, effective_pos);
    let interlude = if props.karaoke_enabled {
        active_interlude_progress(&lyr.synced, effective_pos)
    } else {
        None
    };

    let avail_w = (rect.width() - 12.0).max(40.0).min(rect.width());
    let text_max_w = (avail_w - ROW_PAD_X * 2.0).max(32.0);
    let cache = get_or_build_layout_cache(lyr_ui, lyr, text_max_w);

    let viewport_h = rect.height().max(200.0);
    let top_pad = viewport_h * FOCAL_ANCHOR_RATIO;
    let bottom_pad = viewport_h * 0.56;
    let footer_h = if lyr.source.is_some() { 42.0 } else { 0.0 };
    let total_content_h = top_pad + cache.total_rows_h + footer_h + bottom_pad;
    let max_off = (total_content_h - viewport_h).max(0.0);

    // Exact auto-scroll target is known BEFORE ScrollArea::show (zero 1-frame lag!).
    // During a song's intro (`focal_idx == None`), pre-center on line 0 (top of track)
    // so switching to a new track ALWAYS snaps cleanly to the start instead of carrying
    // over the previous track's mid-song ScrollArea offset.
    let ppp = lyr_ui.ctx().pixels_per_point().max(0.25);
    let target_idx = focal_idx.unwrap_or(0);
    let desired_tgt = cache.row_tops.get(target_idx).and_then(|&top| {
        let slot_h = cache.rows.get(target_idx)?.slot_height;
        let center_rel = top_pad + top + slot_h * 0.5;
        let raw = (center_rel - viewport_h * FOCAL_ANCHOR_RATIO).clamp(0.0, max_off);
        Some(snap_to_pixel(raw, ppp))
    });
    let initial_target = desired_tgt.unwrap_or(0.0);

    // Fixed-ID scroll metadata (O(1) memory across unlimited tracks; explicit `needs_reset`
    // flag forces `ScrollArea` back to the top on every track change / replay).
    let scroll_id = Id::new("motly_np_giant_lyrics_slot");
    let meta_id = Id::new(SCROLL_META_ID);
    let mut meta = lyr_ui
        .ctx()
        .data(|d| d.get_temp::<LyricsScrollMeta>(meta_id))
        .filter(|m| m.track_id == lyr.track_id)
        .unwrap_or(LyricsScrollMeta {
            track_id: lyr.track_id,
            manual_until: 0.0,
            cur_off: initial_target,
            last_anim_time: props.time,
            needs_reset: true,
        });

    let pointer_inside = lyr_ui.rect_contains_pointer(rect);
    // Use `is_decidedly_dragging()` instead of `primary_down()` so clicking a lyric line
    // to seek never flashes distant lines sharp or freezes auto-scroll for 3.5s.
    let user_scrolled = pointer_inside
        && lyr_ui
            .ctx()
            .input(|i| i.raw_scroll_delta.y.abs() > 0.1 || i.pointer.is_decidedly_dragging());
    if user_scrolled && !meta.needs_reset {
        // Lift distant readability immediately while reading manually; auto-recenter and
        // restore queue depth after 3.5s (matching Mochy Music `IdleRecenterDelayMs = 3_500L`).
        meta.manual_until = props.time + 3.5;
    }
    let user_holding_sharp = !meta.needs_reset && props.time < meta.manual_until;
    let auto_scroll_allowed = !user_holding_sharp && desired_tgt.is_some();
    let prev_off = meta.cur_off;
    // One single clamped wall-clock `frame_dt` drives `ScrollArea`, monotonic waterfall lag,
    // and per-row `(scale, alpha, act)` easing in exact lockstep (zero multi-clock drift).
    let frame_dt = scroll_step_dt(props.time, meta.last_anim_time);
    let animations_on = crate::ui::theme::animations_enabled();
    let cascade_enabled =
        props.lyrics_style.uses_cascade() && backdrop_effects_enabled() && animations_on;

    let mut sa = ScrollArea::vertical()
        .id_salt(scroll_id)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false]);

    let mut scroll_animating = false;
    let planned_scroll_off = if meta.needs_reset {
        let off = initial_target.max(0.0);
        sa = sa.vertical_scroll_offset(off);
        off
    } else if auto_scroll_allowed {
        if let Some(tgt) = desired_tgt {
            let diff = tgt - prev_off;
            if animations_on && diff.abs() > 0.20 {
                // Unified Apple Music exponential glide (`LYRICS_SCROLL_RATE = 11.0 rad/s`).
                let k = 1.0 - (-frame_dt * LYRICS_SCROLL_RATE).exp();
                let next_off = (prev_off + diff * k).max(0.0);
                sa = sa.vertical_scroll_offset(next_off);
                scroll_animating = true;
                next_off
            } else if diff.abs() > 0.01 {
                let off = tgt.max(0.0);
                sa = sa.vertical_scroll_offset(off);
                off
            } else {
                prev_off
            }
        } else {
            prev_off
        }
    } else {
        prev_off
    };

    let karaoke_on = props.karaoke_enabled;
    let bright_rgb = lerp_color(Color32::WHITE, props.accent, 0.10);
    let mut row_animating = false;
    let effects_on = backdrop_effects_enabled() && animations_on;
    let manual_scroll_dur = if meta.needs_reset {
        0.0
    } else if user_holding_sharp {
        0.12
    } else {
        0.35
    };
    let manual_scroll_raw = anim_bool(
        lyr_ui.ctx(),
        Id::new("motly_lyr_manual_scroll"),
        user_holding_sharp,
        manual_scroll_dur,
    );
    if manual_scroll_raw > 0.005 && manual_scroll_raw < 0.995 {
        row_animating = true;
    }
    let manual_scroll_t = smoothstep(0.0, 1.0, manual_scroll_raw);
    let use_queue_depth = props.lyrics_style.uses_queue_depth();
    let inactive_lead_scale = props.lyrics_style.inactive_lead_scale();
    let inactive_bg_scale = props.lyrics_style.inactive_bg_scale();
    let style_uses_float = props.lyrics_style.uses_word_float();
    let focal_rank = focal_idx.and_then(|f| cache.lead_ranks.get(f).copied());
    let scroll_target_off = desired_tgt.unwrap_or(planned_scroll_off);

    let motion_id = Id::new(ROW_MOTION_ID);
    let data_gen = cache.data_gen;
    let mut motion = lyr_ui
        .ctx()
        .data(|d| d.get_temp::<LyricsRowMotionCache>(motion_id))
        .filter(|m| {
            !meta.needs_reset
                && m.track_id == lyr.track_id
                && m.data_gen == data_gen
                && m.rows.len() == lyr.synced.len()
        })
        .unwrap_or_else(|| LyricsRowMotionCache {
            track_id: lyr.track_id,
            data_gen,
            rows: vec![RowMotion::default(); lyr.synced.len()],
        });

    let out = sa.show(lyr_ui, |ui| {
        ui.add_space(top_pad);
        let (rows_rect, _) =
            ui.allocate_exact_size(vec2(avail_w, cache.total_rows_h), Sense::hover());
        let rows_origin_y = rows_rect.top();
        let viewport = rect;

        // O(log N) viewport culling: find strictly visible lyric rows with generous 72px margin
        let vis_top_rel = (viewport.top() - 72.0 - rows_origin_y).max(0.0);
        let vis_bot_rel = (viewport.bottom() + 72.0 - rows_origin_y).max(0.0);
        let first_vis = cache
            .row_tops
            .partition_point(|&top| top < vis_top_rel)
            .saturating_sub(1);
        let last_vis = cache
            .row_tops
            .partition_point(|&top| top <= vis_bot_rel)
            .min(cache.rows.len());

        // Clear offscreen row motion slots (> 72 px outside viewport where edge dissolve == 0)
        // so rows re-entering after a seek or scroll always snap cleanly to their queue target.
        let vis_lo = first_vis.min(motion.rows.len());
        let vis_hi = last_vis.min(motion.rows.len());
        motion.rows[..vis_lo].fill(RowMotion::default());
        motion.rows[vis_hi..].fill(RowMotion::default());

        // Step A: fetch all visible galleys FIRST (100% GalleyCache hit in steady state)
        // so `font_image_size()` below reflects any first-frame atlas growth!
        // Reuses bounded thread-local scratch capacity; RAII `Drop` releases all `Arc<Galley>`
        // refs immediately on frame exit even if unwinding.
        let mut visible_draws_guard = VisibleDrawsGuard::take(last_vis.saturating_sub(first_vis));
        let visible_draws = &mut visible_draws_guard.0;
        let word_float_enabled = effects_on && style_uses_float;
        let mut prev_visible_lag = 0.0_f32;

        for i in first_vis..last_vis {
            let cached_row = &cache.rows[i];
            let line = &lyr.synced[i];
            let top_y = rows_origin_y + cache.row_tops[i];
            let base_row_rect = Rect::from_min_size(
                pos2(rows_rect.left(), top_y),
                vec2(avail_w, cached_row.slot_height),
            );
            if base_row_rect.bottom() < viewport.top() - 48.0
                || base_row_rect.top() > viewport.bottom() + 48.0
            {
                if let Some(slot) = motion.rows.get_mut(i) {
                    *slot = RowMotion::default();
                }
                continue;
            }

            let row_rank = cache.lead_ranks.get(i).copied().unwrap_or(i);
            let rel_lead_rows =
                focal_rank.map_or(row_rank.saturating_add(1), |fr| row_rank.saturating_sub(fr));
            // Advance monotonic waterfall lag BEFORE interaction so hit testing aligns 1:1 with
            // displayed text while preserving strict disjoint ordering (`lag[i] >= lag[i-1]`).
            let cascade_y = if let Some(slot) = motion.rows.get_mut(i) {
                let (next_lag, lag_moving) = advance_visible_row_lag(
                    slot.row_lag,
                    prev_visible_lag,
                    prev_off,
                    planned_scroll_off,
                    scroll_target_off,
                    rel_lead_rows,
                    frame_dt,
                    cascade_enabled,
                    auto_scroll_allowed,
                    meta.needs_reset,
                    slot.scale <= 0.0,
                );
                slot.row_lag = next_lag;
                if lag_moving {
                    row_animating = true;
                }
                next_lag
            } else {
                0.0
            };
            prev_visible_lag = cascade_y;

            let row_rect = base_row_rect.translate(vec2(0.0, cascade_y));
            let is_active = is_line_active_at(&lyr.synced, i, focal_idx, effective_pos);
            let is_past = is_line_past_at(line, i, focal_idx, effective_pos, is_active);
            // Slot-indexed ID (independent of track_id) caps AnimationManager entries to O(lines)
            // instead of growing unboundedly across tracks over long sessions.
            let row_id = Id::new(("motly_lyr_row_slot", i));
            let row_resp = ui
                .interact(row_rect, row_id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let hovered = row_resp.hovered();

            // Snap hover animations immediately on the first frame after opening Lyrics or
            // switching tracks so Cover -> Lyrics never fights stale slot hover transitions.
            let hov_dur = if meta.needs_reset { 0.0 } else { 0.14 };
            let hover_raw = anim_bool(ui.ctx(), row_id.with("hov"), hovered, hov_dur);
            if hover_raw > 0.005 && hover_raw < 0.995 {
                row_animating = true;
            }
            let hover_t = ease_out_cubic(hover_raw);

            if row_resp.clicked() {
                // Seek to the audible audio timestamp matching this lyric line under current offset.
                action.seek_secs = Some((line.time_secs - sync_offset).max(0.0));
                meta.manual_until = 0.0;
                ui.ctx().data_mut(|d| {
                    d.remove_temp::<SmoothLyricsClock>(Id::new(PLL_CLOCK_ID));
                });
            }
            let sync_line_lbl = match props.lang {
                Language::Vietnamese => "Khớp dòng này vào lúc này",
                Language::German => "Diese Zeile jetzt synchronisieren",
                Language::Russian => "Синхронизировать эту строку с текущим моментом",
                Language::Spanish => "Sincronizar esta línea con ahora",
                Language::ChineseSimplified => "将此行同步到当前进度",
                Language::English => "Sync this line to now",
            };
            let reset_sync_lbl = match props.lang {
                Language::Vietnamese => "Đặt lại độ lệch lời (0.0s)",
                Language::German => "Sync-Versatz zurücksetzen (0.0s)",
                Language::Russian => "Сбросить сдвиг текста (0.0s)",
                Language::Spanish => "Restablecer desfase (0.0s)",
                Language::ChineseSimplified => "重置歌词偏移 (0.0s)",
                Language::English => "Reset lyrics sync (0.0s)",
            };
            row_resp.context_menu(|ui| {
                if ui.button(sync_line_lbl).clicked() {
                    let new_off = (line.time_secs - smooth_pos).clamp(-30.0, 30.0) as f32;
                    action.set_sync_offset = Some(new_off);
                    meta.manual_until = 0.0;
                    ui.close();
                }
                if props.sync_offset_secs.abs() >= 0.01 && ui.button(reset_sync_lbl).clicked() {
                    action.set_sync_offset = Some(0.0);
                    meta.manual_until = 0.0;
                    ui.close();
                }
                if ui.button(s.lyrics_copy_line).clicked() {
                    ui.ctx().copy_text(line.text.clone());
                    ui.close();
                }
            });

            let target = compute_queue_depth_targets(
                row_rank,
                focal_rank,
                is_active,
                is_past,
                cached_row.is_background,
                hover_t,
                manual_scroll_t,
                use_queue_depth,
                cache.has_duet,
                inactive_lead_scale,
                inactive_bg_scale,
            );
            let (scale, alpha, act_t) = if let Some(slot) = motion.rows.get_mut(i) {
                if step_row_motion(
                    slot,
                    target,
                    frame_dt,
                    is_active,
                    hovered,
                    meta.needs_reset || !animations_on,
                ) {
                    row_animating = true;
                }
                (slot.scale, slot.alpha, slot.act)
            } else {
                (target.0, target.1, if is_active { 1.0 } else { 0.0 })
            };
            let (mut text_origin, mut pivot) = row_text_origin_and_pivot(
                row_rect,
                cached_row.pad_top,
                cached_row.text_height,
                cached_row.align,
            );
            // Unconditionally align horizontal anchor X & pivot X independently to physical pixels
            // so fractional column splits or 125%/150% DPI never cause a 0.5-1 px horizontal twitch.
            text_origin.x = snap_to_pixel(text_origin.x, ppp);
            pivot.x = snap_to_pixel(pivot.x, ppp);
            // Skip Y-snapping during active scroll glide so the focal line never steps 1 px at a time.
            if (scale - 1.0).abs() < 1e-4 && cascade_y.abs() <= 0.01 && !scroll_animating {
                text_origin.y = snap_to_pixel(text_origin.y, ppp);
            }
            let galley = Arc::clone(&cached_row.galley);

            visible_draws.push(VisibleDrawIdx {
                idx: i,
                row_rect,
                text_origin,
                pivot,
                galley,
                scale,
                alpha,
                act_t,
                is_active,
                is_past,
                is_rtl: cached_row.is_rtl,
                hover_t,
            });
        }

        // Pre-layout the optional source footer BEFORE reading `font_image_size()` so a freshly
        // reclaimed font atlas (after leaving Lyrics -> Cover) cannot grow mid-frame AFTER
        // `uv_norm` has already been baked into our lyric `Shape::mesh` vertices.
        let source_galley = lyr.source.as_ref().map(|src| {
            let mode_tag = if !karaoke_on {
                "Synced"
            } else {
                match lyr.precision {
                    SyncPrecision::Syllable => "Syllable Karaoke",
                    SyncPrecision::Word => "Word Karaoke",
                    SyncPrecision::Line | SyncPrecision::Plain => "Karaoke",
                }
            };
            ui.painter().layout_no_wrap(
                format!("{mode_tag} · {src}"),
                regular(11.5),
                with_alpha(Color32::WHITE, 0.55),
            )
        });

        // Step B: read authoritative font atlas size AFTER all layout calls in this panel
        let font_tex_size = ui.ctx().fonts(|f| f.font_image_size());
        let uv_norm = vec2(
            1.0 / font_tex_size[0].max(1) as f32,
            1.0 / font_tex_size[1].max(1) as f32,
        );

        // Draw smaller/distant rows first so the scaled active 1:1 row sits cleanly on top
        visible_draws.sort_by(|a, b| {
            a.is_active
                .cmp(&b.is_active)
                .then_with(|| a.scale.total_cmp(&b.scale))
        });

        let painter = ui.painter();

        if let Some((upcoming_idx, frac)) = interlude {
            if let Some(&up_top) = cache.row_tops.get(upcoming_idx) {
                let up_top_y = rows_origin_y + up_top;
                let dots_y = if upcoming_idx > 0 {
                    let prev_bot = rows_origin_y
                        + cache.row_tops[upcoming_idx - 1]
                        + cache.rows[upcoming_idx - 1].slot_height;
                    (up_top_y - 12.0).max((prev_bot + up_top_y) * 0.5)
                } else {
                    up_top_y - 14.0
                };
                if dots_y >= viewport.top() && dots_y <= viewport.bottom() {
                    let upcoming_align = cache
                        .rows
                        .get(upcoming_idx)
                        .map_or(LyricAlign::Left, |r| r.align);
                    let dots_anchor = interlude_dots_anchor(rows_rect, dots_y, upcoming_align);
                    paint_interlude_dots(
                        painter,
                        dots_anchor,
                        frac,
                        props.time,
                        bright_rgb,
                        viewport,
                    );
                }
            }
        }
        for item in visible_draws.iter() {
            let line = &lyr.synced[item.idx];
            let cached_row = &cache.rows[item.idx];
            if item.hover_t > 0.01 && !item.is_active {
                let edge_fade = vertical_edge_dissolve(item.row_rect.center().y, viewport);
                let pill_a = (20.0 * item.hover_t * edge_fade).round() as u8;
                if pill_a > 0 {
                    painter.rect_filled(
                        item.row_rect,
                        CornerRadius::same(10),
                        Color32::from_rgba_unmultiplied(255, 255, 255, pill_a),
                    );
                }
            }

            if item.alpha <= 0.003 {
                continue;
            }

            // Quantize peak Word Float amplitude to an exact integer physical-pixel multiple
            // (`snap_to_pixel`) so glyphs start pixel-aligned at 0 px AND land pixel-aligned at
            // full lift on Windows 100%/125%/150%/200% displays (zero resting half-pixel blur).
            let float_amp = if !word_float_enabled || !karaoke_on || item.is_rtl {
                0.0
            } else if cached_row.is_background {
                snap_to_pixel(BG_WORD_FLOAT_PX, ppp)
            } else {
                snap_to_pixel(LEAD_WORD_FLOAT_PX, ppp)
            };

            let render_karaoke_pass = karaoke_on
                && !item.is_rtl
                && (item.is_active || (item.is_past && item.act_t > 0.005));
            if render_karaoke_pass {
                let next_time = if line.is_background {
                    None
                } else {
                    next_lead_time_after(&lyr.synced, item.idx)
                };
                // Derive `unsung_ratio` continuously from `act_t` (`1.0 -> 0.54`) for both entry
                // and exit so lines hand off seamlessly with zero dark-dip flicker on activation
                // and zero mid-sweep alpha flash or upward snap on deactivation.
                let unsung_ratio = karaoke_unsung_ratio(item.act_t);
                paint_scaled_karaoke_galley(
                    painter,
                    &item.galley,
                    line,
                    &cached_row.word_char_counts,
                    cached_row.total_word_chars,
                    next_time,
                    effective_pos,
                    item.text_origin,
                    item.pivot,
                    item.scale,
                    float_amp * item.act_t,
                    unsung_ratio,
                    bright_rgb,
                    item.alpha,
                    viewport,
                    uv_norm,
                );
            } else {
                let tint = lerp_color(Color32::WHITE, bright_rgb, item.act_t);
                paint_scaled_galley(
                    painter,
                    &item.galley,
                    item.text_origin,
                    item.pivot,
                    item.scale,
                    0.0,
                    tint,
                    item.alpha,
                    viewport,
                    uv_norm,
                );
            }
        }

        if let Some(galley) = source_galley {
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.add_space(ROW_PAD_X);
                ui.label(galley);
            });
        }

        ui.add_space(bottom_pad);
    });

    if lyr.has_non_blank_synced() {
        meta.needs_reset = false;
    }
    meta.cur_off = out.state.offset.y;
    meta.last_anim_time = props.time;
    lyr_ui.ctx().data_mut(|d| {
        d.insert_temp(meta_id, meta);
        d.insert_temp(motion_id, motion);
    });

    // Smooth 60 FPS frame pacing for focused Synced Lyrics playback (both Karaoke ON & OFF),
    // dropping to 30 FPS / line-boundary sleep when unfocused and 0 Hz when paused or hidden.
    let focused = lyr_ui.ctx().input(|i| i.focused);
    let karaoke_sweep_active = props.is_playing
        && karaoke_on
        && focal_idx.is_some_and(|f| {
            let lo = f.saturating_sub(MAX_OVERLAP_LOOKBACK);
            (lo..=f).any(|idx| {
                let line = &lyr.synced[idx];
                let cached = &cache.rows[idx];
                !line.is_background
                    && !cached.is_rtl
                    && is_line_active_at(&lyr.synced, idx, focal_idx, effective_pos)
                    && karaoke_line_progress_cached(
                        line,
                        &cached.word_char_counts,
                        cached.total_word_chars,
                        next_lead_time_after(&lyr.synced, idx),
                        effective_pos,
                    ) < 0.998
            })
        });
    let bg_karaoke_active = props.is_playing
        && karaoke_on
        && lyr.synced.iter().enumerate().any(|(idx, l)| {
            let cached = &cache.rows[idx];
            l.is_background
                && !cached.is_rtl
                && is_line_active_at(&lyr.synced, idx, focal_idx, effective_pos)
                && karaoke_line_progress_cached(
                    l,
                    &cached.word_char_counts,
                    cached.total_word_chars,
                    None,
                    effective_pos,
                ) < 0.998
        });
    let interlude_active = props.is_playing && karaoke_on && interlude.is_some();
    let needs_smooth = should_smooth_pace_lyrics(
        animations_on,
        props.is_playing,
        focused,
        !lyr.synced.is_empty(),
        scroll_animating,
        row_animating,
        karaoke_sweep_active,
        bg_karaoke_active,
        interlude_active,
    );

    action.needs_smooth_pacing = needs_smooth;
    if needs_smooth {
        let frame_ms = if crate::platform::render::is_software_renderer_active() {
            if props.is_playing && !focused {
                66
            } else {
                33
            }
        } else if props.is_playing && !focused {
            33
        } else {
            13
        };
        lyr_ui
            .ctx()
            .request_repaint_after(std::time::Duration::from_millis(frame_ms));
    } else {
        let mut wake = if props.is_playing {
            next_lyric_wake_secs(
                &lyr.synced,
                focal_idx,
                effective_pos,
                props.playback_speed,
                karaoke_on,
            )
        } else {
            None
        };
        // Even when paused or unfocused, wake right at the 3.5s manual-scroll deadline so
        // lyrics auto-recenter and smoothly restore queue depth before parking cleanly at 0 Hz.
        if user_holding_sharp {
            let sharp_rem = (meta.manual_until - props.time).max(0.02);
            wake = Some(wake.map_or(sharp_rem, |w| w.min(sharp_rem)));
        }
        if let Some(wait_secs) = wake {
            action.next_wake_secs = Some(wait_secs);
            lyr_ui
                .ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait_secs));
        }
    }
}

fn render_plain_lyrics(
    lyr_ui: &mut Ui,
    rect: Rect,
    lyr: &TrackLyrics,
    plain: &str,
    lang: Language,
    accent: Color32,
) {
    let s = tr(lang);
    let viewport_h = rect.height().max(200.0);
    let avail_w = (rect.width() - 24.0).max(40.0).min(rect.width());
    let cache = get_or_build_plain_layout_cache(lyr_ui, lyr.track_id, plain, avail_w);

    let plain_track_key = Id::new(PLAIN_TRACK_ID);
    let reset_plain = lyr_ui.ctx().data_mut(|d| {
        let prev = d.get_temp::<u64>(plain_track_key);
        if prev != Some(lyr.track_id) {
            d.insert_temp(plain_track_key, lyr.track_id);
            true
        } else {
            false
        }
    });
    let mut sa = ScrollArea::vertical()
        .id_salt("motly_np_lyrics_plain_slot")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, false]);
    if reset_plain {
        sa = sa.vertical_scroll_offset(0.0);
    }
    sa.show(lyr_ui, |ui| {
        ui.add_space(viewport_h * 0.14);
        let (rows_rect, _) =
            ui.allocate_exact_size(vec2(avail_w, cache.total_rows_h), Sense::hover());
        let rows_origin_y = rows_rect.top();

        // O(log N) viewport culling on cached plain-lyrics layout rows (zero per-frame re-shaping).
        let vis_top_rel = (rect.top() - 48.0 - rows_origin_y).max(0.0);
        let vis_bot_rel = (rect.bottom() + 48.0 - rows_origin_y).max(0.0);
        let first_vis = cache
            .row_tops
            .partition_point(|&top| top < vis_top_rel)
            .saturating_sub(1);
        let last_vis = cache
            .row_tops
            .partition_point(|&top| top <= vis_bot_rel)
            .min(cache.rows.len());

        let mut visible = Vec::with_capacity(last_vis.saturating_sub(first_vis));
        for i in first_vis..last_vis {
            let row = &cache.rows[i];
            let Some(ref cached_galley) = row.galley else {
                continue;
            };
            let top_y = rows_origin_y + cache.row_tops[i];
            let row_rect = Rect::from_min_size(
                pos2(rows_rect.left(), top_y),
                vec2(avail_w, row.slot_height),
            );
            if row_rect.bottom() < rect.top() - 32.0 || row_rect.top() > rect.bottom() + 32.0 {
                continue;
            }
            let galley = Arc::clone(cached_galley);
            visible.push((row_rect, row.text_height, galley));
        }

        let font_tex_size = ui.ctx().fonts(|f| f.font_image_size());
        let uv_norm = vec2(
            1.0 / font_tex_size[0].max(1) as f32,
            1.0 / font_tex_size[1].max(1) as f32,
        );
        let painter = ui.painter();
        for (row_rect, text_h, galley) in &visible {
            let pivot = pos2(row_rect.left() + ROW_PAD_X, row_rect.center().y);
            let proximity = vertical_focal_proximity(row_rect.center().y, rect);
            let text_origin = pos2(
                row_rect.left() + ROW_PAD_X,
                row_rect.top() + (row_rect.height() - *text_h) * 0.5,
            );
            paint_scaled_galley(
                painter,
                galley,
                text_origin,
                pivot,
                1.0,
                0.0,
                Color32::WHITE,
                (0.28 + 0.58 * proximity).clamp(0.22, 0.88),
                rect,
                uv_norm,
            );
        }

        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(ROW_PAD_X);
            if chip_toggle(ui, s.lyrics_copy, false, accent).clicked() {
                ui.ctx().copy_text(plain.to_owned());
            }
            if let Some(ref src) = lyr.source {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("Lyrics · {src}"))
                        .font(regular(11.5))
                        .color(with_alpha(Color32::WHITE, 0.34)),
                );
            }
        });
        ui.add_space(viewport_h * 0.30);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::lyrics::LyricWord;
    use crate::ui::lyrics_stage::finite_line_end_secs;

    #[test]
    fn smooth_clock_never_steps_backwards_on_audio_jitter_but_snaps_on_seek() {
        let track_id = 42;
        let mut clock = advance_smooth_clock(None, track_id, 10.0, 100.0, true, 1.0);
        assert!((clock.visual_pos - 10.0).abs() < 1e-6);

        // Advance smoothly across 12 frames (192ms) without a new audio tick
        for step in 1..=12 {
            let now = 100.0 + f64::from(step) * 0.016;
            let next = advance_smooth_clock(Some(clock), track_id, 10.0, now, true, 1.0);
            assert!(
                next.visual_pos >= clock.visual_pos,
                "visual clock must never step backwards during extrapolation"
            );
            clock = next;
        }
        assert!(clock.visual_pos > 10.17);

        // Extended audio stall (1.0s without snapshot advance) stays bounded below the 450ms
        // seek-snap cliff so visual_pos never snaps backwards when buffering finishes.
        let mut stalled = clock;
        for step in 13..=75 {
            let now = 100.0 + f64::from(step) * 0.016;
            let next = advance_smooth_clock(Some(stalled), track_id, 10.0, now, true, 1.0);
            assert!(
                next.visual_pos >= stalled.visual_pos,
                "audio stall must never trigger a reverse seek-snap at step={step}"
            );
            assert!(
                next.visual_pos - 10.0 < 0.40,
                "stalled extrapolation must stay safely below 0.45s snap threshold"
            );
            stalled = next;
        }

        // Genuine 250ms forward drift AND post-stall buffering recovery converge tightly across
        // 0.5x, 1.0x, and 2.0x playback speeds without ever stepping backwards.
        for speed in [0.5_f32, 1.0, 2.0] {
            let rate = f64::from(speed);
            let mut drifted = advance_smooth_clock(None, track_id, 10.0, 200.0, true, speed);
            for step in 1..=36 {
                let now = 200.0 + f64::from(step) * 0.016;
                let live_audio = 10.25 + f64::from(step) * 0.016 * rate;
                let next =
                    advance_smooth_clock(Some(drifted), track_id, live_audio, now, true, speed);
                assert!(
                    next.visual_pos >= drifted.visual_pos,
                    "forward drift correction stepped backwards at speed={speed}"
                );
                drifted = next;
            }
            let final_audio = 10.25 + 36.0 * 0.016 * rate;
            assert!(
                (final_audio - drifted.visual_pos).abs() < 0.025,
                "250ms drift must converge within ~0.58s at speed={speed}, residual={}",
                final_audio - drifted.visual_pos
            );

            // Held playing snapshot for ~1.0s followed by normally advancing audio at `speed`
            let mut stalled_s = advance_smooth_clock(None, track_id, 10.0, 300.0, true, speed);
            for step in 1..=64 {
                let now = 300.0 + f64::from(step) * 0.016;
                let next = advance_smooth_clock(Some(stalled_s), track_id, 10.0, now, true, speed);
                assert!(next.visual_pos >= stalled_s.visual_pos);
                assert!(next.visual_pos - 10.0 <= 0.205);
                stalled_s = next;
            }
            let t_resume = 300.0 + 64.0 * 0.016;
            let mut resumed = stalled_s;
            for step in 1..=35 {
                let now = t_resume + f64::from(step) * 0.016;
                let live_audio = 10.0 + f64::from(step) * 0.016 * rate;
                let next =
                    advance_smooth_clock(Some(resumed), track_id, live_audio, now, true, speed);
                assert!(
                    next.visual_pos >= resumed.visual_pos,
                    "post-stall recovery stepped backwards at speed={speed}"
                );
                resumed = next;
            }
            let resumed_audio = 10.0 + 35.0 * 0.016 * rate;
            assert!(
                (resumed.visual_pos - resumed_audio).abs() < 0.030,
                "post-stall lead must reconcile within ~0.56s at speed={speed}, lead={}",
                resumed.visual_pos - resumed_audio
            );
        }

        // Late watcher tick arrives reporting slightly behind extrapolated visual_pos (10.17s)
        let after_jitter = advance_smooth_clock(Some(clock), track_id, 10.17, 100.256, true, 1.0);
        assert!(
            after_jitter.visual_pos >= clock.visual_pos,
            "visual clock must never jump backward on minor audio snapshot jitter"
        );

        // Explicit user seek forward (+12s) snaps immediately
        let after_seek_fwd =
            advance_smooth_clock(Some(after_jitter), track_id, 22.5, 100.272, true, 1.0);
        assert!((after_seek_fwd.visual_pos - 22.5).abs() < 1e-6);

        // Explicit user seek backward (-10s) snaps immediately
        let after_seek_back =
            advance_smooth_clock(Some(after_seek_fwd), track_id, 5.0, 100.288, true, 1.0);
        assert!((after_seek_back.visual_pos - 5.0).abs() < 1e-6);

        // Pause snaps cleanly to exact snapshot
        let paused =
            advance_smooth_clock(Some(after_seek_back), track_id, 5.12, 100.304, false, 1.0);
        assert!((paused.visual_pos - 5.12).abs() < 1e-6);
    }

    #[test]
    fn row_motion_snaps_on_first_entry_zooms_snappily_on_activation_and_dissolves_edges() {
        let viewport = Rect::from_min_max(pos2(0.0, 100.0), pos2(500.0, 700.0));
        let focal_y = viewport.top() + viewport.height() * FOCAL_ANCHOR_RATIO;

        // First visible frame snaps immediately without pop-in from 0.0
        let mut slot = RowMotion::default();
        assert!(!step_row_motion(
            &mut slot,
            (0.91, 0.52),
            0.016,
            false,
            false,
            false
        ));
        assert!((slot.scale - 0.91).abs() < 1e-5);
        assert!((slot.alpha - 0.52).abs() < 1e-5);
        assert!(slot.act.abs() < 1e-5);

        // Activating zooms & brightens in lockstep with `LYRICS_SCROLL_RATE` without dark-dip
        let mut mid_moving = false;
        let mut sim_scroll = 0.0_f32;
        for _ in 0..8 {
            sim_scroll += (1.0 - sim_scroll) * (1.0 - (-0.016_f32 * LYRICS_SCROLL_RATE).exp());
            mid_moving = step_row_motion(&mut slot, (1.00, 1.00), 0.016, true, false, false);
            assert!(
                slot.alpha * karaoke_unsung_ratio(slot.act) >= 0.52 - 1e-4,
                "active transition must never dark-dip unsung luminance"
            );
            let scale_prog = (slot.scale - 0.91) / (1.00 - 0.91);
            assert!(
                (scale_prog - sim_scroll).abs() < 0.05,
                "active zoom ({scale_prog}) and scroll ({sim_scroll}) must stay tightly synchronized"
            );
        }
        assert!(
            mid_moving,
            "motion should still be smoothly settling at 128ms"
        );
        assert!(
            slot.scale > 0.975,
            "active zoom should reach >97.5% within ~128ms, got {}",
            slot.scale
        );
        assert!(
            slot.alpha > 0.88,
            "active alpha should rise cleanly with scroll within ~128ms, got {}",
            slot.alpha
        );
        let mut still_moving = true;
        for _ in 0..48 {
            still_moving = step_row_motion(&mut slot, (1.00, 1.00), 0.016, true, false, false);
        }
        assert!(!still_moving, "row motion must settle cleanly to 0 Hz");
        assert!((slot.scale - 1.00).abs() < 1e-5);
        assert!((slot.alpha - 1.00).abs() < 1e-5);
        assert!((slot.act - 1.00).abs() < 1e-5);

        // Deactivation eases act down smoothly from frame 1 (no cubic hang near 1.0)
        assert!(step_row_motion(
            &mut slot,
            (0.88, 0.25),
            0.05,
            false,
            false,
            false
        ));
        assert!(
            slot.act < 0.70 && slot.act > 0.45,
            "unexpected deactivation act {}",
            slot.act
        );

        // Edge dissolve reaches 0.0 at viewport edges and 1.0 in the focal interior
        assert!(vertical_edge_dissolve(viewport.top(), viewport) < 0.001);
        assert!(vertical_edge_dissolve(viewport.bottom(), viewport) < 0.001);
        assert!(vertical_edge_dissolve(focal_y, viewport) > 0.99);
    }

    #[test]
    fn karaoke_progress_tracks_word_and_line_timings_monotonically() {
        let word_line = LyricLine {
            time_secs: 10.0,
            end_secs: Some(12.0),
            text: "Hello world".into(),
            words: vec![
                LyricWord {
                    time_secs: 10.0,
                    duration_secs: 1.0,
                    text: "Hello ".into(),
                },
                LyricWord {
                    time_secs: 11.0,
                    duration_secs: 1.0,
                    text: "world".into(),
                },
            ],
            is_background: false,
            singer: None,
        };
        let p0 = karaoke_line_progress(&word_line, Some(13.0), 10.0);
        let p1 = karaoke_line_progress(&word_line, Some(13.0), 10.5);
        let p2 = karaoke_line_progress(&word_line, Some(13.0), 11.5);
        let p3 = karaoke_line_progress(&word_line, Some(13.0), 12.2);
        assert!(p0 <= p1 && p1 < p2 && p2 < p3);
        assert!((p3 - 1.0).abs() < 1e-4);

        let plain_line = LyricLine {
            time_secs: 20.0,
            end_secs: None,
            text: "Synced line with natural singing length".into(),
            words: Vec::new(),
            is_background: false,
            singer: None,
        };
        assert!((karaoke_line_progress(&plain_line, Some(24.0), 22.0) - 0.5).abs() < 1e-4);

        // Long instrumental break (20s gap) finishes sweeping in natural vocal duration instead of crawling
        let after_bridge = karaoke_line_progress(&plain_line, Some(45.0), 28.0);
        assert!((after_bridge - 1.0).abs() < 1e-4);

        // Smooth analog glow curve transitions continuously across the feather width
        let g_left = karaoke_glow_t(80.0, 100.0, KARAOKE_FEATHER_PX);
        let g_mid = karaoke_glow_t(100.0, 100.0, KARAOKE_FEATHER_PX);
        let g_right = karaoke_glow_t(120.0, 100.0, KARAOKE_FEATHER_PX);
        assert!((g_left - 1.0).abs() < 1e-4);
        assert!((g_mid - 0.5).abs() < 1e-4);
        assert!(g_right.abs() < 1e-4);
    }

    #[test]
    fn precomputed_word_char_counts_are_utf8_safe_for_vietnamese_cjk_and_emoji() {
        let line = LyricLine {
            time_secs: 1.0,
            end_secs: Some(4.0),
            text: "Lạc Trôi 夜に駆ける 🌸".into(),
            words: vec![
                LyricWord {
                    time_secs: 1.0,
                    duration_secs: 1.0,
                    text: "Lạc ".into(),
                },
                LyricWord {
                    time_secs: 2.0,
                    duration_secs: 1.0,
                    text: "夜に駆ける ".into(),
                },
                LyricWord {
                    time_secs: 3.0,
                    duration_secs: 1.0,
                    text: "🌸".into(),
                },
            ],
            is_background: false,
            singer: Some(1),
        };
        let (counts, total) = precompute_word_char_counts(&line);
        assert_eq!(counts, vec![4, 6, 1]);
        assert_eq!(total, 11);
        let (filled_mid, tot) =
            karaoke_word_char_progress_cached(&line, &counts, total, 2.5).unwrap();
        assert_eq!(tot, 11);
        assert!((filled_mid - 7.0).abs() < 1e-6);
    }

    #[test]
    fn event_driven_pacing_and_interlude_dots_compute_exact_timings() {
        let lines = vec![
            LyricLine {
                time_secs: 10.0,
                end_secs: Some(13.0),
                text: "First".into(),
                words: Vec::new(),
                is_background: false,
                singer: Some(1),
            },
            LyricLine {
                time_secs: 22.0,
                end_secs: Some(25.0),
                text: "Second".into(),
                words: Vec::new(),
                is_background: false,
                singer: Some(2),
            },
        ];
        // Intro interlude before first line
        assert!(active_interlude_progress(&lines, 4.0).is_some());
        // Mid-song instrumental break (13.0 -> 22.0 = 9s gap)
        let mid = active_interlude_progress(&lines, 17.5).expect("interlude active");
        assert_eq!(mid.0, 1);
        assert!(mid.1 > 0.3 && mid.1 < 0.7);
        // Next wake seconds shrinks proportionally at 2.0x speed
        let wake_1x = next_lyric_wake_secs(&lines, Some(0), 18.0, 1.0, false).unwrap();
        let wake_2x = next_lyric_wake_secs(&lines, Some(0), 18.0, 2.0, false).unwrap();
        assert!((wake_1x - 3.86).abs() < 0.05);
        assert!((wake_2x - 1.93).abs() < 0.05);

        // Interlude still fires when an expired background row sits between two verses
        let with_bg = vec![
            lines[0].clone(),
            LyricLine {
                time_secs: 11.0,
                end_secs: None, // untimed background row must still expire finitely
                text: "(Ooh)".into(),
                words: Vec::new(),
                is_background: true,
                singer: Some(1),
            },
            lines[1].clone(),
        ];
        assert!(finite_line_end_secs(&with_bg[1]) < 15.0);
        let mid_bg = active_interlude_progress(&with_bg, 17.5).expect("interlude past bg");
        assert_eq!(mid_bg.0, 2);

        // Short & long untimed bg rows stay aligned with finite_line_end_secs (no 4.5s premature cap)
        let short_bg = LyricLine {
            time_secs: 10.0,
            end_secs: None,
            text: "(yeah)".into(),
            words: Vec::new(),
            is_background: true,
            singer: None,
        };
        let bg_end = finite_line_end_secs(&short_bg);
        assert!((karaoke_line_progress(&short_bg, None, bg_end) - 1.0).abs() < 1e-4);

        let long_bg = LyricLine {
            time_secs: 10.0,
            end_secs: None,
            text: "(backing vocal line spanning forty characters)".into(),
            words: Vec::new(),
            is_background: true,
            singer: None,
        };
        let long_bg_end = finite_line_end_secs(&long_bg);
        assert!(long_bg_end > 14.9);
        assert!(karaoke_line_progress(&long_bg, None, 14.5) < 0.95);
        assert!((karaoke_line_progress(&long_bg, None, long_bg_end) - 1.0).abs() < 1e-4);

        let brief_explicit = LyricLine {
            time_secs: 10.0,
            end_secs: Some(10.15),
            text: "Oh".into(),
            words: Vec::new(),
            is_background: false,
            singer: None,
        };
        assert!((karaoke_line_progress(&brief_explicit, Some(15.0), 10.15) - 1.0).abs() < 1e-4);

        // Content signature changes when retry updates lyrics for the same track_id & line_count
        let lyr_a = TrackLyrics {
            track_id: 99,
            synced: lines.clone(),
            plain: None,
            instrumental: false,
            source: Some("LRCLIB".into()),
            precision: SyncPrecision::Line,
        };
        let mut lyr_b = lyr_a.clone();
        lyr_b.synced[0].text = "Different retry line".into();
        assert_ne!(
            synced_lyrics_content_sig(&lyr_a),
            synced_lyrics_content_sig(&lyr_b)
        );
        assert_ne!(
            plain_lyrics_content_sig("hello world"),
            plain_lyrics_content_sig("hello earth")
        );

        // Word-split boundary changes with identical text & words.len() also invalidate layout cache
        let mut lyr_w1 = lyr_a.clone();
        lyr_w1.synced[0].words = vec![
            LyricWord {
                time_secs: 10.0,
                duration_secs: 0.5,
                text: "Fi".into(),
            },
            LyricWord {
                time_secs: 10.5,
                duration_secs: 0.5,
                text: "rst".into(),
            },
        ];
        let mut lyr_w2 = lyr_w1.clone();
        lyr_w2.synced[0].words[0].text = "Fir".into();
        lyr_w2.synced[0].words[1].text = "st".into();
        assert_ne!(
            synced_lyrics_content_sig(&lyr_w1),
            synced_lyrics_content_sig(&lyr_w2)
        );
        // Word timing-only changes also invalidate layout cache (affecting row spacing)
        let mut lyr_w3 = lyr_w1.clone();
        lyr_w3.synced[0].words[1].duration_secs = 2.0;
        assert_ne!(
            synced_lyrics_content_sig(&lyr_w1),
            synced_lyrics_content_sig(&lyr_w3)
        );

        // Smooth clock re-anchors cleanly onto fresh snapshot after a scheduled sparse sleep
        let c0 = advance_smooth_clock(None, 7, 9.56, 100.0, true, 1.0);
        let c1 = advance_smooth_clock(Some(c0), 7, 9.86, 100.30, true, 1.0);
        assert!(
            (c1.visual_pos - 9.86).abs() < 1e-6,
            "sparse wake after 0.30s sleep must re-anchor instead of lagging at 9.67s"
        );
    }

    #[test]
    fn clear_lyrics_layout_cache_preserves_scroll_and_clock_state() {
        let ctx = egui::Context::default();
        let meta = LyricsScrollMeta {
            track_id: 42,
            manual_until: 120.0,
            cur_off: 315.5,
            last_anim_time: 100.0,
            needs_reset: false,
        };
        let clock = SmoothLyricsClock {
            track_id: 42,
            visual_pos: 18.25,
            last_frame_time: 100.0,
            last_snap_pos: 18.0,
            last_snap_time: 99.75,
        };
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::new(LAYOUT_CACHE_ID),
                Arc::new(LyricsLayoutCache::default()),
            );
            d.insert_temp(
                Id::new(PLAIN_LAYOUT_CACHE_ID),
                Arc::new(PlainLyricsLayoutCache::default()),
            );
            d.insert_temp(Id::new(SCROLL_META_ID), meta);
            d.insert_temp(Id::new(PLAIN_TRACK_ID), 42_u64);
            d.insert_temp(Id::new(PLL_CLOCK_ID), clock);
        });

        clear_lyrics_layout_cache(&ctx);
        ctx.data(|d| {
            assert!(d
                .get_temp::<Arc<LyricsLayoutCache>>(Id::new(LAYOUT_CACHE_ID))
                .is_none());
            assert!(d
                .get_temp::<Arc<PlainLyricsLayoutCache>>(Id::new(PLAIN_LAYOUT_CACHE_ID))
                .is_none());
            let kept_meta = d
                .get_temp::<LyricsScrollMeta>(Id::new(SCROLL_META_ID))
                .expect("scroll meta must survive font replacement");
            assert_eq!(kept_meta.track_id, 42);
            assert!((kept_meta.cur_off - 315.5).abs() < 1e-4);
            assert_eq!(d.get_temp::<u64>(Id::new(PLAIN_TRACK_ID)), Some(42));
            assert_eq!(
                d.get_temp::<SmoothLyricsClock>(Id::new(PLL_CLOCK_ID)),
                Some(clock)
            );
        });

        // Full `clear_lyrics_cache` (on Tray hide / Cover switch) clears state AND resets
        // slot-indexed row animations + row motion cache so returning to Lyrics never replays
        // stale slot fades or stale scales.
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::new(LAYOUT_CACHE_ID),
                Arc::new(LyricsLayoutCache {
                    track_id: 42,
                    line_count: 3,
                    ..Default::default()
                }),
            );
            d.insert_temp(
                Id::new(ROW_MOTION_ID),
                LyricsRowMotionCache {
                    track_id: 42,
                    data_gen: 1,
                    rows: vec![
                        RowMotion {
                            scale: 1.0,
                            alpha: 1.0,
                            act: 1.0,
                            row_lag: 4.0,
                        };
                        3
                    ],
                },
            );
        });
        let slot1 = Id::new(("motly_lyr_row_slot", 1usize));
        assert!(
            (ctx.animate_bool_with_time(slot1.with("hov"), true, 0.0) - 1.0).abs() < 1e-4,
            "seed slot 1 hover before leaving Lyrics"
        );
        clear_lyrics_cache(&ctx);
        assert!(
            ctx.animate_bool_with_time(slot1.with("hov"), false, 0.14)
                .abs()
                < 1e-4,
            "clear_lyrics_cache must reset stale row hover slots to 0.0 immediately"
        );
        ctx.data(|d| {
            assert!(d
                .get_temp::<LyricsScrollMeta>(Id::new(SCROLL_META_ID))
                .is_none());
            assert!(d
                .get_temp::<LyricsRowMotionCache>(Id::new(ROW_MOTION_ID))
                .is_none());
            assert!(d.get_temp::<u64>(Id::new(PLAIN_TRACK_ID)).is_none());
            assert!(d
                .get_temp::<SmoothLyricsClock>(Id::new(PLL_CLOCK_ID))
                .is_none());
        });

        // Pixel-aligned peak float amplitude is always an integer physical-pixel multiple
        // (including zoomed-out 75% `ppp = 0.75` as well as 100%/125%/150%/200%).
        for ppp in [0.75_f32, 1.0, 1.25, 1.5, 2.0] {
            let snapped = snap_to_pixel(LEAD_WORD_FLOAT_PX, ppp);
            assert!(
                ((snapped * ppp) - (snapped * ppp).round()).abs() < 1e-5,
                "snapped float amplitude must land on exact physical pixel boundary at ppp={ppp}"
            );
        }
    }

    #[test]
    fn focused_synced_lyrics_uses_steady_60fps_and_wall_clock_scroll_dt() {
        // Wall-clock scroll dt avoids first-frame jump after a 2s sleep.
        assert!((scroll_step_dt(102.0, 100.0) - 0.016).abs() < 1e-6);
        assert!((scroll_step_dt(100.016, 100.0) - 0.016).abs() < 1e-5);
        assert!((scroll_step_dt(100.0, 0.0) - 0.016).abs() < 1e-6);

        // Focused playing synced lyrics (even with Karaoke OFF) stays smooth 60 FPS when animations are ON.
        assert!(should_smooth_pace_lyrics(
            true, true, true, true, false, false, false, false, false
        ));
        // Reduced Motion (animations OFF) sleeps between line boundaries when Karaoke sweep is inactive.
        assert!(!should_smooth_pace_lyrics(
            false, true, true, true, false, false, false, false, false
        ));
        // Unfocused Karaoke-OFF without active scroll sleeps between line boundaries.
        assert!(!should_smooth_pace_lyrics(
            true, true, false, true, false, false, false, false, false
        ));
        // Paused synced lyrics without active scroll/row motion parks at 0 Hz.
        assert!(!should_smooth_pace_lyrics(
            true, false, true, true, false, false, false, false, false
        ));
    }

    #[test]
    fn gpu_mesh_geometry_aligns_right_and_left_full_wrapped_galleys_with_clean_karaoke_sweep() {
        let ctx = egui::Context::default();
        // Load OS system fonts (MotlySCL disables egui `default_fonts` for low RAM) and
        // run one pass so the font atlas is initialized in headless CI tests.
        crate::ui::theme::apply_theme(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});

        let viewport = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 800.0));
        let row_rect = Rect::from_min_max(pos2(40.0, 260.0), pos2(540.0, 360.0));
        let right_edge = row_rect.right() - ROW_PAD_X;
        let left_edge = row_rect.left() + ROW_PAD_X;
        let text_max_w = row_rect.width() - ROW_PAD_X * 2.0;
        let safe_wrap_w =
            ((text_max_w / MAX_DEPTH_SCALE).floor() / WRAP_BUCKET_PX).floor() * WRAP_BUCKET_PX;
        let wrap_right = resolve_row_wrap_width(safe_wrap_w, LyricAlign::Right, true);
        let wrap_full = resolve_row_wrap_width(safe_wrap_w, LyricAlign::LeftFull, true);
        let sample_text =
            "When the midnight neon lights reflect across the quiet avenue tonight".to_owned();

        let (galley_right, galley_full) = ctx.fonts_mut(|f| {
            let mut job_r = egui::text::LayoutJob::simple(
                sample_text.clone(),
                bold(BASE_FONT_SIZE),
                Color32::WHITE,
                wrap_right,
            );
            job_r.halign = egui::Align::RIGHT;
            let gr = f.layout_job(job_r);

            let mut job_f = egui::text::LayoutJob::simple(
                sample_text.clone(),
                bold(BASE_FONT_SIZE),
                Color32::WHITE,
                wrap_full,
            );
            job_f.halign = egui::Align::LEFT;
            let gf = f.layout_job(job_f);

            (gr, gf)
        });
        let font_sz = ctx.fonts(|f| f.font_image_size());
        let uv_norm = vec2(
            1.0 / font_sz[0].max(1) as f32,
            1.0 / font_sz[1].max(1) as f32,
        );

        assert!(
            galley_right.rows.len() >= 2,
            "test text must wrap into >= 2 rows for Align::RIGHT verification"
        );
        assert!(
            galley_full.rows.len() >= 2,
            "test text must wrap into >= 2 rows for LeftFull verification"
        );

        // 1. Align::RIGHT multi-line mesh at 1.00x stays within bounds and flushes right
        let (origin_r, pivot_r) =
            row_text_origin_and_pivot(row_rect, 10.0, galley_right.size().y, LyricAlign::Right);
        for (row_idx, placed) in galley_right.rows.iter().enumerate() {
            let mut row_mesh = Mesh::with_texture(TextureId::default());
            build_scaled_placed_row_mesh(
                placed,
                origin_r,
                pivot_r,
                MAX_DEPTH_SCALE,
                0.0,
                Color32::WHITE,
                1.0,
                viewport,
                uv_norm,
                &mut row_mesh,
            );
            assert!(!row_mesh.vertices.is_empty());
            let min_x = row_mesh
                .vertices
                .iter()
                .map(|v| v.pos.x)
                .fold(f32::INFINITY, f32::min);
            let max_x = row_mesh
                .vertices
                .iter()
                .map(|v| v.pos.x)
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                max_x <= right_edge + 1.5,
                "Align::RIGHT row {row_idx} overflowed right edge: max_x={max_x}, right_edge={right_edge}"
            );
            assert!(
                min_x >= left_edge - 1.5,
                "Align::RIGHT row {row_idx} overflowed left edge: min_x={min_x}, left_edge={left_edge}"
            );
            assert!(
                (right_edge - max_x).abs() <= 6.0,
                "Align::RIGHT row {row_idx} must flush near right edge: max_x={max_x}, right_edge={right_edge}"
            );
        }

        // 2. LeftFull (`v1000` unison) multi-line mesh flushes left across full column width
        let (origin_f, pivot_f) =
            row_text_origin_and_pivot(row_rect, 10.0, galley_full.size().y, LyricAlign::LeftFull);
        for (row_idx, placed) in galley_full.rows.iter().enumerate() {
            let mut row_mesh = Mesh::with_texture(TextureId::default());
            build_scaled_placed_row_mesh(
                placed,
                origin_f,
                pivot_f,
                MAX_DEPTH_SCALE,
                0.0,
                Color32::WHITE,
                1.0,
                viewport,
                uv_norm,
                &mut row_mesh,
            );
            assert!(!row_mesh.vertices.is_empty());
            let min_x = row_mesh
                .vertices
                .iter()
                .map(|v| v.pos.x)
                .fold(f32::INFINITY, f32::min);
            let max_x = row_mesh
                .vertices
                .iter()
                .map(|v| v.pos.x)
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                min_x >= left_edge - 1.5 && max_x <= right_edge + 1.5,
                "LeftFull row {row_idx} out of bounds: [{min_x}, {max_x}] vs [{left_edge}, {right_edge}]"
            );
            assert!(
                (min_x - left_edge).abs() <= 6.0,
                "LeftFull row {row_idx} must flush near left edge: min_x={min_x}, left_edge={left_edge}"
            );
        }

        // 3. Full multi-line `build_scaled_karaoke_galley_mesh` sweeps monotonically on BOTH
        // Align::RIGHT and LeftFull wrapped galleys, applies non-skewing vertical word float
        // when enabled, and disables float cleanly when `float_lift_px == 0.0` (reduced motion).
        let karaoke_line = LyricLine {
            time_secs: 10.0,
            end_secs: Some(14.0),
            text: sample_text.clone(),
            words: Vec::new(),
            is_background: false,
            singer: Some(2),
        };
        let avg_alpha = |m: &Mesh| -> f32 {
            let sum: f32 = m.vertices.iter().map(|v| f32::from(v.color.a())).sum();
            sum / m.vertices.len().max(1) as f32
        };
        let avg_y = |m: &Mesh| -> f32 {
            let sum: f32 = m.vertices.iter().map(|v| v.pos.y).sum();
            sum / m.vertices.len().max(1) as f32
        };

        for (label, galley, origin, pivot) in [
            ("Align::RIGHT", &galley_right, origin_r, pivot_r),
            ("LeftFull", &galley_full, origin_f, pivot_f),
        ] {
            let m_start = build_scaled_karaoke_galley_mesh(
                galley,
                &karaoke_line,
                &[],
                0,
                None,
                10.0,
                origin,
                pivot,
                MAX_DEPTH_SCALE,
                LEAD_WORD_FLOAT_PX,
                0.42,
                Color32::WHITE,
                1.0,
                viewport,
                uv_norm,
            )
            .expect("start karaoke mesh");
            let m_mid = build_scaled_karaoke_galley_mesh(
                galley,
                &karaoke_line,
                &[],
                0,
                None,
                12.0,
                origin,
                pivot,
                MAX_DEPTH_SCALE,
                LEAD_WORD_FLOAT_PX,
                0.42,
                Color32::WHITE,
                1.0,
                viewport,
                uv_norm,
            )
            .expect("mid karaoke mesh");
            let m_end = build_scaled_karaoke_galley_mesh(
                galley,
                &karaoke_line,
                &[],
                0,
                None,
                14.5,
                origin,
                pivot,
                MAX_DEPTH_SCALE,
                LEAD_WORD_FLOAT_PX,
                0.42,
                Color32::WHITE,
                1.0,
                viewport,
                uv_norm,
            )
            .expect("end karaoke mesh");
            let m_end_reduced = build_scaled_karaoke_galley_mesh(
                galley,
                &karaoke_line,
                &[],
                0,
                None,
                14.5,
                origin,
                pivot,
                MAX_DEPTH_SCALE,
                0.0,
                0.42,
                Color32::WHITE,
                1.0,
                viewport,
                uv_norm,
            )
            .expect("end reduced-motion karaoke mesh");

            for v in &m_mid.vertices {
                assert!(
                    v.pos.x >= left_edge - 1.5 && v.pos.x <= right_edge + 1.5,
                    "{label} karaoke vertex escaped column bounds: x={} vs [{left_edge}, {right_edge}]",
                    v.pos.x
                );
            }
            // Every quad slice in `m_mid` keeps top edge strictly horizontal (zero glyph skew)
            for quad in m_mid.vertices.as_chunks::<4>().0 {
                assert!(
                    (quad[0].pos.y - quad[1].pos.y).abs() < 1e-4,
                    "{label} karaoke word float must not skew glyph quads"
                );
            }
            let a0 = avg_alpha(&m_start);
            let a1 = avg_alpha(&m_mid);
            let a2 = avg_alpha(&m_end);
            assert!(
                a0 < a1 && a1 < a2 && a2 > a0 + 100.0,
                "{label} multi-line karaoke must brighten monotonically: start={a0}, mid={a1}, end={a2}"
            );
            // Sung line floats upward by ~LEAD_WORD_FLOAT_PX relative to reduced-motion mesh
            let dy_float = avg_y(&m_end_reduced) - avg_y(&m_end);
            assert!(
                (dy_float - LEAD_WORD_FLOAT_PX).abs() < 0.25,
                "{label} expected ~{LEAD_WORD_FLOAT_PX}px upward float, got {dy_float}"
            );
        }
    }

    #[test]
    fn synced_lyrics_content_sig_distinguishes_same_byte_len_word_tokens() {
        let make = |word: &str| TrackLyrics {
            track_id: 1,
            synced: vec![LyricLine {
                time_secs: 1.0,
                end_secs: Some(2.0),
                text: "fixed line".to_string(),
                words: vec![LyricWord {
                    time_secs: 1.0,
                    duration_secs: 0.5,
                    text: word.to_string(),
                }],
                is_background: false,
                singer: None,
            }],
            plain: None,
            instrumental: false,
            source: Some("test".to_string()),
            precision: SyncPrecision::Word,
        };
        assert_eq!("ab".len(), "é".len());
        assert_ne!(
            synced_lyrics_content_sig(&make("ab")),
            synced_lyrics_content_sig(&make("é"))
        );
    }
}
