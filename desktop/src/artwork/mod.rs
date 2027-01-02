// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

mod ambient_color;

use ambient_color::build_ambient_cover_64;
pub use ambient_color::{
    build_studio_mesh_64, compute_readable_dim, AmbientCover64, AMBIENT_RGBA_LEN, AMBIENT_TEX_SIDE,
};

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use image::imageops::FilterType;
use tokio::sync::Semaphore;

use crate::api::catalog::compact_artwork_url;
use crate::config::ArtworkMode;

pub const ARTWORK_LRU_CAPACITY: usize = 48;
/// Strict VRAM byte cap dedicated to the thumbnail LRU (`textures`), independent of the
/// single-slot Now Playing hero texture (`hero`/`prev_hero`). Fits all 48 List thumbs
/// (`1.72 MiB`) and ~32 Grid thumbs (`2.0 MiB`) while never evicting visible-frame covers.
pub const MAX_THUMB_VRAM_BYTES: usize = 2 * 1024 * 1024;
pub const THUMB_SIZE_LIST_PX: u32 = 96;
pub const THUMB_SIZE_GRID_PX: u32 = 128;
const HERO_SIZE_COMPACT_PX: u32 = 320;
const HERO_SIZE_FULL_PX: u32 = 500;
const HERO_HIGH_RES_THRESHOLD_PT: f32 = 380.0;
const HERO_CROSSFADE_DURATION: Duration = Duration::from_millis(220);
const HERO_CROSSFADE_SECS: f32 = 0.22;

/// Chooses compact `320×320` (`~400 KiB`) hero decoding for standard windows and crisp `500×500`
/// (`~976 KiB`, matching SoundCloud `-t500x500`) strictly when displayed larger than `380 pt`.
pub fn hero_decode_size_px(display_side_pt: f32) -> u32 {
    if display_side_pt.is_finite() && display_side_pt > HERO_HIGH_RES_THRESHOLD_PT {
        HERO_SIZE_FULL_PX
    } else {
        HERO_SIZE_COMPACT_PX
    }
}
const OFFSCREEN_GRACE_FRAMES: u64 = 6;
const MAX_CONCURRENT_DOWNLOADS: usize = 2;
const MAX_INFLIGHT_DOWNLOADS: usize = 10;
const MAX_FAILED_CACHE: usize = 96;
const FAILED_RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const MAX_PALETTE_CACHE: usize = 160;
const MAX_ARTWORK_BYTES: usize = 8 * 1024 * 1024;

#[inline]
fn mode_allows_fetch(mode_u8: u8, is_hero: bool, priority: bool) -> bool {
    match ArtworkMode::from_u8(mode_u8) {
        ArtworkMode::Full => true,
        ArtworkMode::NowPlayingOnly => is_hero || priority,
        ArtworkMode::Off => false,
    }
}

/// Three harmonious cover-art colors extracted via 12-sector Hue-Buckets, plus a neutral
/// flag so B&W/monochrome covers never acquire invented colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtworkPalette {
    pub dominant: Color32,
    pub secondary: Color32,
    pub tertiary: Color32,
    pub is_neutral: bool,
}

impl ArtworkPalette {
    /// Rich SoundCloud ember + indigo + rose idle mesh palette shown when no track cover is loaded.
    pub const fn idle() -> Self {
        Self {
            dominant: Color32::from_rgb(255, 95, 22),
            secondary: Color32::from_rgb(99, 102, 241),
            tertiary: Color32::from_rgb(236, 72, 153),
            is_neutral: false,
        }
    }

    /// Velvety neutral obsidian/graphite palette for near-black and monochrome dark covers.
    /// Every shade stays strictly `<= 10%` HSV saturation (well under the `16%` neutral ceiling).
    pub const fn neutral_dark() -> Self {
        Self {
            dominant: Color32::from_rgb(30, 31, 33),
            secondary: Color32::from_rgb(44, 45, 48),
            tertiary: Color32::from_rgb(20, 21, 22),
            is_neutral: true,
        }
    }
}

struct LoadedArtwork {
    url: String,
    is_hero: bool,
    priority: bool,
    size_px: u32,
    fetch_gen: u64,
    hero_gen: u64,
    local_art_gen: u64,
    cancelled: bool,
    image: Option<ColorImage>,
    accent: Option<Color32>,
    palette: Option<ArtworkPalette>,
    ambient_64: Option<Arc<AmbientCover64>>,
}

struct CachedThumb {
    handle: TextureHandle,
    rgba_bytes: usize,
    last_seen_frame: u64,
    loaded_at: Instant,
}

#[inline]
fn color_image_rgba_bytes(img: &ColorImage) -> usize {
    img.size[0].saturating_mul(img.size[1]).saturating_mul(4)
}

#[derive(Clone, Copy, Default)]
struct ArtworkColorMeta {
    accent: Option<Color32>,
    palette: Option<ArtworkPalette>,
}

/// Asynchronous cover-art loader backed by a strict 48-entry LRU texture cache
/// (`96×96` in List mode ≈ 36 KB/img, `128×128` in Grid/Wave mode ≈ 64 KB/img, ≤ ~3 MiB
/// max even on wide multi-shelf Discover / Grid views) with buffered viewport eviction
/// (keeps ~1 row above/below scroll area, drops scrolled-away textures) plus at most 1
/// active adaptive hero texture (`320×320` ≈ 400 KiB on normal windows, `500×500` ≈ 976 KiB on
/// large/fullscreen stages, dropped to `0 B` on Now Playing close in all modes) and a unified
/// bounded color metadata LRU (`ArtworkColorMeta`: accent + 12-byte `ArtworkPalette`) for the
/// moving Liquid Glass backdrop.
pub struct ArtworkCache {
    textures: lru::LruCache<String, CachedThumb>,
    thumbs_rgba_bytes: usize,
    /// Unified bounded LRU of extracted accent colors & palettes (single URL key per entry).
    color_meta: lru::LruCache<String, ArtworkColorMeta>,
    hero: Option<(String, u32, TextureHandle)>,
    /// Transient previous hero texture retained strictly for the 220ms track-change crossfade
    /// and dropped immediately to 0 B once complete, disabled, or hidden.
    prev_hero: Option<(TextureHandle, Instant)>,
    /// Tracks the hero URL when the incoming track's cached thumbnail was already shown as a
    /// fallback while its high-res hero was still downloading, preventing a stale flash back
    /// to the previous track's hero when the new high-res hero arrives.
    last_hero_fallback_url: Option<String>,
    /// Single-slot `64×64` Linear-Light pre-blurred cover (`16 KB`) for the active track's
    /// unified Kawarp backdrop across Library & Now Playing (zero per-row LRU growth).
    active_ambient: Option<(String, Arc<AmbientCover64>)>,
    /// Tracks the latest requested compact URL for `active_ambient` so out-of-order thumbnail
    /// completions never overwrite a newer track's or hero's backdrop cover.
    desired_ambient_compact: Option<String>,
    hero_inflight: Option<(String, u32)>,
    inflight: HashSet<String>,
    failed: HashMap<String, Instant>,
    evict_scratch: Vec<String>,
    tx: Sender<LoadedArtwork>,
    rx: Receiver<LoadedArtwork>,
    http_slot: Arc<OnceLock<reqwest::Client>>,
    sem: Arc<Semaphore>,
    /// Dedicated priority lane for the active track's Player Bar thumb and Now Playing
    /// hero cover so restoring from tray never queues behind 18 list thumbnails.
    hero_sem: Arc<Semaphore>,
    /// Single-permit decode gate serializing heavy RGBA image decoding across `sem` + `hero_sem`
    /// so peak temporary decode RAM stays bounded (~64 MiB max) while keeping HTTP downloads parallel.
    decode_sem: Arc<Semaphore>,
    rt: tokio::runtime::Handle,
    window_hidden: Arc<AtomicBool>,
    local_paths: crate::local::LocalPathRegistry,
    local_art_gen: Arc<AtomicU64>,
    mode: ArtworkMode,
    mode_atomic: Arc<AtomicU8>,
    fetch_gen: Arc<AtomicU64>,
    hero_gen: Arc<AtomicU64>,
    thumb_size_px: u32,
    frame_seq: u64,
}

impl ArtworkCache {
    pub fn new(
        rt: tokio::runtime::Handle,
        http_slot: Arc<OnceLock<reqwest::Client>>,
        window_hidden: Arc<AtomicBool>,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self {
            textures: lru::LruCache::new(NonZeroUsize::new(ARTWORK_LRU_CAPACITY).unwrap()),
            thumbs_rgba_bytes: 0,
            color_meta: lru::LruCache::new(NonZeroUsize::new(MAX_PALETTE_CACHE).unwrap()),
            hero: None,
            prev_hero: None,
            last_hero_fallback_url: None,
            active_ambient: None,
            desired_ambient_compact: None,
            hero_inflight: None,
            inflight: HashSet::new(),
            failed: HashMap::new(),
            evict_scratch: Vec::new(),
            tx,
            rx,
            http_slot,
            sem: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOADS)),
            hero_sem: Arc::new(Semaphore::new(1)),
            decode_sem: Arc::new(Semaphore::new(1)),
            rt,
            window_hidden,
            local_paths: crate::local::LocalPathRegistry::new(),
            local_art_gen: Arc::new(AtomicU64::new(0)),
            mode: ArtworkMode::Full,
            mode_atomic: Arc::new(AtomicU8::new(ArtworkMode::Full.as_u8())),
            fetch_gen: Arc::new(AtomicU64::new(0)),
            hero_gen: Arc::new(AtomicU64::new(0)),
            thumb_size_px: THUMB_SIZE_LIST_PX,
            frame_seq: 0,
        }
    }

    /// Binds the shared in-RAM `LocalPathRegistry` used to lazily decode `local-art://<id>`
    /// covers on demand without storing raw filesystem paths in cache keys or URIs.
    pub fn set_local_paths(&mut self, registry: crate::local::LocalPathRegistry) {
        self.local_paths = registry;
    }

    #[cfg(test)]
    #[inline]
    pub fn thumbs_rgba_bytes(&self) -> usize {
        self.thumbs_rgba_bytes
    }

    fn insert_thumb(
        &mut self,
        key: String,
        entry: CachedThumb,
        active_raw_url: Option<&str>,
    ) -> Option<(String, CachedThumb)> {
        self.thumbs_rgba_bytes = self.thumbs_rgba_bytes.saturating_add(entry.rgba_bytes);
        let displaced = self.textures.push(key, entry);
        if let Some((_, ref old)) = displaced {
            self.thumbs_rgba_bytes = self.thumbs_rgba_bytes.saturating_sub(old.rgba_bytes);
        }
        self.evict_for_byte_budget(active_raw_url);
        displaced
    }

    fn pop_thumb(&mut self, key: &str) -> Option<CachedThumb> {
        let removed = self.textures.pop(key);
        if let Some(ref old) = removed {
            self.thumbs_rgba_bytes = self.thumbs_rgba_bytes.saturating_sub(old.rgba_bytes);
        }
        removed
    }

    fn clear_thumbs(&mut self) {
        self.textures.clear();
        self.thumbs_rgba_bytes = 0;
    }

    fn evict_for_byte_budget(&mut self, active_raw_url: Option<&str>) {
        if self.thumbs_rgba_bytes <= MAX_THUMB_VRAM_BYTES {
            return;
        }
        let active_compact = compact_artwork_url(active_raw_url);
        let now_seq = self.frame_seq;
        self.evict_scratch.clear();
        let mut planned_free = 0usize;
        for (k, v) in self.textures.iter().rev() {
            if self.thumbs_rgba_bytes.saturating_sub(planned_free) <= MAX_THUMB_VRAM_BYTES {
                break;
            }
            if active_compact.as_deref() != Some(k.as_str())
                && now_seq.wrapping_sub(v.last_seen_frame) > 1
            {
                planned_free = planned_free.saturating_add(v.rgba_bytes);
                self.evict_scratch.push(k.clone());
            }
        }
        while let Some(victim_key) = self.evict_scratch.pop() {
            self.pop_thumb(&victim_key);
            let drop_meta = if let Some(meta) = self.color_meta.peek_mut(&victim_key) {
                meta.accent = None;
                meta.palette.is_none()
            } else {
                false
            };
            if drop_meta {
                self.color_meta.pop(&victim_key);
            }
        }
    }

    /// Drops cached `local-art://` thumbnails, color palettes, and failed entries (e.g. after
    /// removing a local folder, rescanning, or Factory Reset).
    pub fn clear_local_art_cache(&mut self) {
        self.local_art_gen.fetch_add(1, Ordering::AcqRel);
        let local_keys: Vec<String> = self
            .textures
            .iter()
            .filter(|(k, _)| k.starts_with(crate::local::LOCAL_ART_PREFIX))
            .map(|(k, _)| k.clone())
            .collect();
        for k in local_keys {
            self.pop_thumb(&k);
        }
        let color_keys: Vec<String> = self
            .color_meta
            .iter()
            .filter(|(k, _)| k.starts_with(crate::local::LOCAL_ART_PREFIX))
            .map(|(k, _)| k.clone())
            .collect();
        for k in color_keys {
            self.color_meta.pop(&k);
        }
        if self
            .hero
            .as_ref()
            .is_some_and(|(u, _, _)| u.starts_with(crate::local::LOCAL_ART_PREFIX))
        {
            self.hero = None;
        }
        self.prev_hero = None;
        self.last_hero_fallback_url = None;
        if self
            .hero_inflight
            .as_ref()
            .is_some_and(|(u, _)| u.starts_with(crate::local::LOCAL_ART_PREFIX))
        {
            self.hero_inflight = None;
        }
        if self
            .active_ambient
            .as_ref()
            .is_some_and(|(u, _)| u.starts_with(crate::local::LOCAL_ART_PREFIX))
        {
            self.active_ambient = None;
        }
        if self
            .desired_ambient_compact
            .as_deref()
            .is_some_and(|u| u.starts_with(crate::local::LOCAL_ART_PREFIX))
        {
            self.desired_ambient_compact = None;
        }
        self.inflight
            .retain(|k| !k.starts_with(crate::local::LOCAL_ART_PREFIX));
        self.failed
            .retain(|k, _| !k.starts_with(crate::local::LOCAL_ART_PREFIX));
    }

    /// Clears transient artwork failure cooldowns (e.g. after resuming from system sleep while
    /// offline) so visible covers retry cleanly without waiting out a stale 60s cooldown.
    #[cfg(target_os = "windows")]
    pub fn clear_failed_cooldowns(&mut self) {
        self.failed.clear();
    }

    /// Switches thumbnail decode target (`96` for List, `128` for Grid), dropping stale-sized
    /// GPU thumbnails cleanly without touching the active Now Playing hero texture.
    pub fn set_thumb_size_px(&mut self, size_px: u32) {
        let clamped = size_px.clamp(THUMB_SIZE_LIST_PX, THUMB_SIZE_GRID_PX);
        if self.thumb_size_px == clamped {
            return;
        }
        self.thumb_size_px = clamped;
        self.fetch_gen.fetch_add(1, Ordering::AcqRel);
        self.clear_thumbs();
        self.inflight.clear();
        self.inflight.shrink_to_fit();
    }

    /// Advances the visible frame counter used by buffered viewport eviction and drops any
    /// expired transient `prev_hero` texture immediately even when the hero cover widget is
    /// not painted on the current frame (e.g. Lyrics/Queue subviews or Reduced Motion).
    pub fn begin_frame(&mut self) {
        self.frame_seq = self.frame_seq.wrapping_add(1);
        if self.prev_hero.as_ref().is_some_and(|(_, started)| {
            !crate::ui::theme::animations_enabled()
                || crate::platform::render::is_software_renderer_active()
                || started.elapsed() >= HERO_CROSSFADE_DURATION
        }) {
            self.prev_hero = None;
        }
    }

    /// Returns `true` if any thumbnail texture other than the active track's Player Bar
    /// cover is currently resident in GPU memory.
    pub fn has_non_active_thumbs(&self, active_raw_url: Option<&str>) -> bool {
        if self.textures.is_empty() {
            return false;
        }
        let active_compact = compact_artwork_url(active_raw_url);
        self.textures
            .iter()
            .any(|(k, _)| active_compact.as_deref() != Some(k.as_str()))
    }

    /// Evicts every cached list/grid thumbnail except the active track's Player Bar cover
    /// immediately (regardless of `frame_seq` advances) and cancels pending background
    /// thumbnail fetches. Used after the 28-second debounce in Now Playing / Settings /
    /// Miniplayer so paused/idle views reclaim hidden GPU textures cleanly.
    pub fn evict_all_except_active(&mut self, active_raw_url: Option<&str>) -> usize {
        if self.textures.is_empty() && self.inflight.is_empty() {
            return 0;
        }
        let active_compact = compact_artwork_url(active_raw_url);
        self.evict_scratch.clear();
        for (k, _) in self.textures.iter() {
            if active_compact.as_deref() != Some(k.as_str()) {
                self.evict_scratch.push(k.clone());
            }
        }
        let evicted = self.evict_scratch.len();
        while let Some(key) = self.evict_scratch.pop() {
            self.pop_thumb(&key);
        }
        if evicted > 0 || !self.inflight.is_empty() {
            self.fetch_gen.fetch_add(1, Ordering::AcqRel);
            self.inflight.clear();
            self.inflight.shrink_to_fit();
        }
        evicted
    }

    /// Returns `true` when any cached thumbnail other than the active Player Bar track was
    /// not painted on the current frame (`last_seen_frame != frame_seq`).
    pub fn has_stale_offscreen_thumbs(&self, active_raw_url: Option<&str>) -> bool {
        if self.textures.is_empty() {
            return false;
        }
        let active_compact = compact_artwork_url(active_raw_url);
        let now_seq = self.frame_seq;
        self.textures.iter().any(|(k, v)| {
            active_compact.as_deref() != Some(k.as_str()) && v.last_seen_frame != now_seq
        })
    }

    fn evict_thumbs_older_than(
        &mut self,
        active_raw_url: Option<&str>,
        max_age_frames: u64,
    ) -> usize {
        if self.textures.is_empty() {
            return 0;
        }
        let active_compact = compact_artwork_url(active_raw_url);
        let now_seq = self.frame_seq;
        self.evict_scratch.clear();
        for (k, v) in self.textures.iter() {
            let is_active = active_compact.as_deref() == Some(k.as_str());
            if !is_active && now_seq.wrapping_sub(v.last_seen_frame) > max_age_frames {
                self.evict_scratch.push(k.clone());
            }
        }
        let evicted = self.evict_scratch.len();
        while let Some(key) = self.evict_scratch.pop() {
            self.pop_thumb(&key);
        }
        evicted
    }

    /// Evicts every offscreen thumbnail not painted on the current frame (`last_seen_frame != frame_seq`)
    /// while preserving 100% of currently visible covers and the active Player Bar cover.
    /// Invoked once on quiet Library idle so 0 Hz Library views reclaim scrolled-away covers
    /// immediately instead of keeping up to `ARTWORK_LRU_CAPACITY` textures until 6 more frames paint.
    pub fn evict_unseen_this_frame(&mut self, active_raw_url: Option<&str>) -> usize {
        self.evict_thumbs_older_than(active_raw_url, 0)
    }

    /// Evicts thumbnail GPU textures that have left both the viewport and its 1-row buffer
    /// for more than `OFFSCREEN_GRACE_FRAMES` rendered frames, while preserving the active
    /// track's Player Bar thumbnail and enforcing the 2 MiB thumbnail VRAM byte budget.
    pub fn evict_offscreen(&mut self, active_raw_url: Option<&str>) {
        let _ = self.evict_thumbs_older_than(active_raw_url, OFFSCREEN_GRACE_FRAMES);
        self.evict_for_byte_budget(active_raw_url);
    }

    #[cfg(test)]
    pub fn mode(&self) -> ArtworkMode {
        self.mode
    }

    /// Updates artwork caching mode cleanly and evicts disabled textures immediately from VRAM/RAM.
    pub fn set_mode(&mut self, mode: ArtworkMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.mode_atomic.store(mode.as_u8(), Ordering::Release);
        match mode {
            ArtworkMode::Full => {}
            ArtworkMode::NowPlayingOnly => {
                self.fetch_gen.fetch_add(1, Ordering::AcqRel);
                self.clear_thumbs();
                self.desired_ambient_compact = None;
                self.inflight.clear();
                self.inflight.shrink_to_fit();
            }
            ArtworkMode::Off => {
                self.release_gpu_textures();
                self.color_meta.clear();
                self.failed.clear();
                self.failed.shrink_to_fit();
            }
        }
    }

    /// Drops the Now Playing hero texture (`320×320` or `500×500`) whenever the Now Playing sheet
    /// closes in **any** artwork mode (including `NowPlayingOnly`), while keeping the tiny
    /// single-slot `16 KB` `active_ambient` cover alive for Library's unified static Kawarp
    /// backdrop (freed to `0 B` in [`Self::release_gpu_textures`]).
    pub fn release_hero(&mut self) -> bool {
        let had_hero = self.hero.take().is_some();
        let had_prev = self.prev_hero.take().is_some();
        self.last_hero_fallback_url = None;
        if had_hero || had_prev || self.hero_inflight.is_some() {
            self.hero_gen.fetch_add(1, Ordering::AcqRel);
            self.hero_inflight = None;
        }
        had_hero || had_prev
    }

    /// Drops all decoded thumbnail & hero GPU textures (plus any unread decoded images in the
    /// channel) when hiding to System Tray or switching artwork OFF.
    /// Lightweight 12-byte palettes are preserved so colors resume immediately on show.
    pub fn release_gpu_textures(&mut self) {
        self.fetch_gen.fetch_add(1, Ordering::AcqRel);
        self.hero_gen.fetch_add(1, Ordering::AcqRel);
        self.clear_thumbs();
        self.release_hero();
        self.active_ambient = None;
        self.desired_ambient_compact = None;
        self.inflight.clear();
        self.inflight.shrink_to_fit();
        self.failed.clear();
        self.failed.shrink_to_fit();
        self.evict_scratch.clear();
        self.evict_scratch.shrink_to_fit();
        while self.rx.try_recv().is_ok() {}
    }

    /// Returns `true` strictly during the transient 220ms hero cover crossfade.
    pub fn is_hero_fading(&self) -> bool {
        self.prev_hero
            .as_ref()
            .is_some_and(|(_, started)| started.elapsed() < HERO_CROSSFADE_DURATION)
    }

    /// Uploads newly decoded images onto GPU textures; evicted LRU entries drop immediately.
    /// Returns the count of newly decoded images uploaded on this frame.
    #[cfg(test)]
    pub fn drain_ready(&mut self, ctx: &Context) -> usize {
        self.drain_ready_with_active(ctx, None)
    }

    /// Uploads newly decoded images onto GPU textures while protecting `active_raw_url`
    /// during byte-budget eviction.
    pub fn drain_ready_with_active(
        &mut self,
        ctx: &Context,
        active_raw_url: Option<&str>,
    ) -> usize {
        let mut uploaded = 0usize;
        while let Ok(item) = self.rx.try_recv() {
            if item.url.starts_with(crate::local::LOCAL_ART_PREFIX)
                && item.local_art_gen != self.local_art_gen.load(Ordering::Acquire)
            {
                continue;
            }
            if item.is_hero {
                let current_hero_gen = self.hero_gen.load(Ordering::Acquire);
                if item.hero_gen != current_hero_gen {
                    continue;
                }
                if self
                    .hero_inflight
                    .as_ref()
                    .is_some_and(|(u, sz)| u == &item.url && *sz == item.size_px)
                {
                    self.hero_inflight = None;
                }
                if item.cancelled || self.mode == ArtworkMode::Off {
                    continue;
                }
                if let Some(color_img) = item.image {
                    self.failed.remove(&item.url);
                    let handle = ctx.load_texture(
                        format!("hero:{}", item.url),
                        color_img,
                        TextureOptions::LINEAR,
                    );
                    let displayed_fallback = self
                        .last_hero_fallback_url
                        .as_deref()
                        .is_some_and(|u| u == item.url);
                    self.last_hero_fallback_url = None;
                    let prev_different = self.hero.take().and_then(|(old_url, _, old_handle)| {
                        (old_url != item.url).then_some(old_handle)
                    });
                    if let Some(old_handle) = prev_different {
                        if !displayed_fallback
                            && crate::ui::theme::animations_enabled()
                            && !crate::platform::render::is_software_renderer_active()
                        {
                            self.prev_hero = Some((old_handle, Instant::now()));
                        } else {
                            self.prev_hero = None;
                        }
                    }
                    self.hero = Some((item.url.clone(), item.size_px, handle));
                    uploaded = uploaded.saturating_add(1);
                    if let Some(amb) = item.ambient_64 {
                        self.active_ambient = Some((item.url.clone(), amb));
                        self.desired_ambient_compact = None;
                    }
                } else {
                    // Cooldown failed hero fetches so we do not spam every frame,
                    // while allowing automatic recovery after transient network errors.
                    self.record_failed(item.url.clone());
                }
                self.record_color_meta(&item.url, item.accent, item.palette);
                continue;
            }

            if item.fetch_gen != self.fetch_gen.load(Ordering::Acquire) {
                continue;
            }
            self.inflight.remove(&item.url);
            let thumb_allowed = self.mode == ArtworkMode::Full
                || (self.mode == ArtworkMode::NowPlayingOnly && item.priority);
            if item.cancelled || !thumb_allowed {
                continue;
            }
            if let Some(color_img) = item.image {
                self.failed.remove(&item.url);
                let rgba_bytes = color_image_rgba_bytes(&color_img);
                let handle = ctx.load_texture(&item.url, color_img, TextureOptions::LINEAR);
                let entry = CachedThumb {
                    handle,
                    rgba_bytes,
                    last_seen_frame: self.frame_seq,
                    loaded_at: Instant::now(),
                };
                if self.mode == ArtworkMode::NowPlayingOnly {
                    // Strictly single-slot (`<= 1` `96×96` active track avatar = 36 KiB max).
                    self.clear_thumbs();
                }
                if let Some((evicted_url, _)) =
                    self.insert_thumb(item.url.clone(), entry, active_raw_url)
                {
                    if evicted_url != item.url {
                        let drop_entry = if let Some(meta) = self.color_meta.peek_mut(&evicted_url)
                        {
                            meta.accent = None;
                            meta.palette.is_none()
                        } else {
                            false
                        };
                        if drop_entry {
                            self.color_meta.pop(&evicted_url);
                        }
                    }
                }
                uploaded = uploaded.saturating_add(1);
                if let Some(amb) = item.ambient_64 {
                    if self.desired_ambient_compact.as_deref() == Some(item.url.as_str()) {
                        self.active_ambient = Some((item.url.clone(), amb));
                        self.desired_ambient_compact = None;
                    }
                }
                self.record_color_meta(&item.url, item.accent, item.palette);
            } else {
                self.record_failed(item.url);
            }
        }
        uploaded
    }

    fn record_failed(&mut self, url: String) {
        let now = Instant::now();
        if self.failed.len() >= MAX_FAILED_CACHE {
            self.failed
                .retain(|_, failed_at| now.duration_since(*failed_at) < FAILED_RETRY_COOLDOWN);
            if self.failed.len() >= MAX_FAILED_CACHE {
                self.failed.clear();
            }
        }
        self.failed.insert(url, now);
    }

    fn is_in_failed_cooldown(&mut self, url: &str) -> bool {
        if let Some(&failed_at) = self.failed.get(url) {
            if failed_at.elapsed() < FAILED_RETRY_COOLDOWN {
                return true;
            }
            self.failed.remove(url);
        }
        false
    }

    fn record_color_meta(
        &mut self,
        url: &str,
        accent: Option<Color32>,
        palette: Option<ArtworkPalette>,
    ) {
        if accent.is_none() && palette.is_none() {
            return;
        }
        if let Some(existing) = self.color_meta.get_mut(url) {
            if accent.is_some() {
                existing.accent = accent;
            }
            if palette.is_some() {
                existing.palette = palette;
            }
        } else {
            self.color_meta
                .put(url.to_string(), ArtworkColorMeta { accent, palette });
        }
    }

    /// Returns a cached `96×96` texture handle (promoting it in the LRU) or schedules async download.
    #[cfg(test)]
    pub fn get_or_request(&mut self, ctx: &Context, raw_url: &str) -> Option<&TextureHandle> {
        self.get_or_request_thumb(ctx, raw_url, false)
    }

    /// Returns a cached thumbnail texture along with its smooth arrival fade (`0.0..=1.0`)
    /// computed directly from `loaded_at` on the bounded 48-entry LRU — zero unbounded keys
    /// in `egui::AnimationManager`.
    pub fn get_or_request_with_fade(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        fade_secs: f32,
    ) -> Option<(&TextureHandle, f32)> {
        if self.mode != ArtworkMode::Full {
            return None;
        }
        let url = compact_artwork_url(Some(raw_url))?;
        if self.textures.contains(url.as_ref()) {
            let frame_seq = self.frame_seq;
            return self.textures.get_mut(url.as_ref()).map(|entry| {
                entry.last_seen_frame = frame_seq;
                let fade = if fade_secs > 1e-4 {
                    (entry.loaded_at.elapsed().as_secs_f32() / fade_secs).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                (&entry.handle, fade)
            });
        }
        if self.is_in_failed_cooldown(url.as_ref())
            || self.inflight.contains(url.as_ref())
            || self.inflight.len() >= MAX_INFLIGHT_DOWNLOADS
        {
            return None;
        }

        let owned = url.into_owned();
        self.inflight.insert(owned.clone());
        self.spawn_fetch(ctx.clone(), owned, self.thumb_size_px, false, false);
        None
    }

    fn get_or_request_thumb(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        priority: bool,
    ) -> Option<&TextureHandle> {
        let allowed = self.mode == ArtworkMode::Full
            || (self.mode == ArtworkMode::NowPlayingOnly && priority);
        if !allowed {
            return None;
        }
        let url = compact_artwork_url(Some(raw_url))?;
        if self.textures.contains(url.as_ref()) {
            let frame_seq = self.frame_seq;
            return self.textures.get_mut(url.as_ref()).map(|entry| {
                entry.last_seen_frame = frame_seq;
                &entry.handle
            });
        }
        if self.is_in_failed_cooldown(url.as_ref())
            || self.inflight.contains(url.as_ref())
            || (!priority && self.inflight.len() >= MAX_INFLIGHT_DOWNLOADS)
        {
            return None;
        }

        let owned = url.into_owned();
        if priority {
            self.desired_ambient_compact = Some(owned.clone());
        }
        let decode_px = if self.mode == ArtworkMode::NowPlayingOnly {
            // Cancel any superseded skipped-track fetches queued behind `hero_sem` so rapid
            // track skipping in Ultra-Lite only downloads & decodes the current track's cover.
            self.fetch_gen.fetch_add(1, Ordering::AcqRel);
            self.inflight.clear();
            THUMB_SIZE_LIST_PX
        } else {
            self.thumb_size_px
        };
        self.inflight.insert(owned.clone());
        self.spawn_fetch(ctx.clone(), owned, decode_px, false, priority);
        None
    }

    /// Returns an adaptive hero texture (`320×320` for normal windows, `500×500` for large /
    /// fullscreen stages), keeping any already-loaded compact hero visible while upgrading so
    /// resizing into fullscreen never flashes blank.
    pub fn get_or_request_hero_for_size(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        target_px: u32,
    ) -> Option<&TextureHandle> {
        if self.mode == ArtworkMode::Off {
            return None;
        }
        let desired_px = if target_px > HERO_SIZE_COMPACT_PX {
            HERO_SIZE_FULL_PX
        } else {
            HERO_SIZE_COMPACT_PX
        };
        let hero_url = hero_artwork_url(raw_url);
        let have_same_url = self
            .hero
            .as_ref()
            .is_some_and(|(u, _, _)| u == &hero_url);
        let have_sufficient_res = self
            .hero
            .as_ref()
            .is_some_and(|(u, sz, _)| u == &hero_url && *sz >= desired_px);
        if have_sufficient_res {
            self.last_hero_fallback_url = None;
            return self.hero.as_ref().map(|(_, _, h)| h);
        }
        let already_fetching = self
            .hero_inflight
            .as_ref()
            .is_some_and(|(u, sz)| u == &hero_url && *sz >= desired_px);
        if !already_fetching && !self.is_in_failed_cooldown(&hero_url) {
            self.hero_gen.fetch_add(1, Ordering::AcqRel);
            self.hero_inflight = Some((hero_url.clone(), desired_px));
            self.spawn_fetch(ctx.clone(), hero_url.clone(), desired_px, true, true);
        }
        if have_same_url {
            self.last_hero_fallback_url = None;
            return self.hero.as_ref().map(|(_, _, h)| h);
        }
        if let Some(compact) = compact_artwork_url(Some(raw_url)) {
            if self.textures.contains(compact.as_ref()) {
                if self.last_hero_fallback_url.as_deref() != Some(hero_url.as_str()) {
                    self.last_hero_fallback_url = Some(hero_url);
                }
                self.prev_hero = None;
                let frame_seq = self.frame_seq;
                return self.textures.get_mut(compact.as_ref()).map(|entry| {
                    entry.last_seen_frame = frame_seq;
                    &entry.handle
                });
            }
        }
        if self.last_hero_fallback_url.as_deref() != Some(hero_url.as_str()) {
            self.last_hero_fallback_url = None;
        }
        let _ = self.get_or_request_thumb(ctx, raw_url, true);
        // While the incoming track's high-res hero fetch is still in flight (and no incoming
        // thumbnail is cached yet), keep the previous hero visible instead of flashing a blank
        // placeholder before the B -> C crossfade starts. Once a fetch fails or cools down,
        // `hero_inflight` no longer matches `hero_url` and we fall back to `None` cleanly.
        if self
            .hero_inflight
            .as_ref()
            .is_some_and(|(u, _)| u == &hero_url)
        {
            return self.hero.as_ref().map(|(_, _, h)| h);
        }
        None
    }

    /// Returns `(current_hero_id, optional (prev_hero_id, alpha))` for smooth 220ms track-change
    /// crossfades while dropping `prev_hero` to `0 B` immediately once settled or disabled.
    pub fn get_or_request_hero_with_fade(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        target_px: u32,
        animations_on: bool,
    ) -> (Option<TextureId>, Option<(TextureId, f32)>) {
        if self.mode == ArtworkMode::Off {
            self.prev_hero = None;
            self.last_hero_fallback_url = None;
            return (None, None);
        }
        if !animations_on
            || crate::platform::render::is_software_renderer_active()
            || self
                .prev_hero
                .as_ref()
                .is_some_and(|(_, started)| started.elapsed() >= HERO_CROSSFADE_DURATION)
        {
            self.prev_hero = None;
        }
        let curr_id = self
            .get_or_request_hero_for_size(ctx, raw_url, target_px)
            .map(|h| h.id());
        let fade = match (curr_id, self.prev_hero.as_ref()) {
            (Some(curr), Some((prev_handle, started))) if prev_handle.id() != curr => {
                let t = (started.elapsed().as_secs_f32() / HERO_CROSSFADE_SECS).clamp(0.0, 1.0);
                let alpha = crate::ui::theme::ease_out_cubic(t);
                Some((prev_handle.id(), alpha))
            }
            _ => None,
        };
        (curr_id, fade)
    }

    /// Returns a lightweight thumbnail handle for the currently playing track in Player Bar /
    /// Miniplayer: uses priority-scheduled thumbnail LRU in `Full` mode, a single-slot `96×96`
    /// (`36 KiB`) active thumbnail in `NowPlayingOnly` mode (allowing `500×500` hero art to be
    /// freed immediately when Now Playing closes), and returns `None` in `Off` mode.
    pub fn get_or_request_active_thumb(
        &mut self,
        ctx: &Context,
        raw_url: &str,
    ) -> Option<&TextureHandle> {
        match self.mode {
            ArtworkMode::Full | ArtworkMode::NowPlayingOnly => {
                self.get_or_request_thumb(ctx, raw_url, true)
            }
            ArtworkMode::Off => None,
        }
    }

    /// Kicks off priority fetch for the active track's artwork immediately upon restoring
    /// from tray/minimize (before the first frame's track list schedules bulk thumbnails).
    /// Adds zero background RAM while hidden.
    pub fn prefetch_active_on_restore(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        now_playing_open: bool,
        hero_target_px: u32,
    ) {
        if self.mode == ArtworkMode::Off || self.window_hidden.load(Ordering::Acquire) {
            return;
        }
        if now_playing_open {
            let _ = self.get_or_request_hero_for_size(ctx, raw_url, hero_target_px);
        } else {
            let _ = self.get_or_request_active_thumb(ctx, raw_url);
        }
    }

    /// Returns the extracted dominant accent color for a track's artwork if decoded.
    pub fn accent_for(&mut self, raw_url: Option<&str>) -> Option<Color32> {
        let raw = raw_url?;
        if let Some(compact) = compact_artwork_url(Some(raw)) {
            if let Some(c) = self
                .color_meta
                .peek(compact.as_ref())
                .and_then(|m| m.accent)
            {
                self.color_meta.promote(compact.as_ref());
                return Some(c);
            }
        }
        let hero = hero_artwork_url(raw);
        let accent = self.color_meta.peek(&hero).and_then(|m| m.accent)?;
        self.color_meta.promote(&hero);
        Some(accent)
    }

    /// Returns the 3-color k-means palette for the moving cover-color backdrop if decoded.
    pub fn palette_for(&mut self, raw_url: Option<&str>) -> Option<ArtworkPalette> {
        let raw = raw_url?;
        if let Some(compact) = compact_artwork_url(Some(raw)) {
            if let Some(p) = self
                .color_meta
                .peek(compact.as_ref())
                .and_then(|m| m.palette)
            {
                self.color_meta.promote(compact.as_ref());
                return Some(p);
            }
        }
        let hero = hero_artwork_url(raw);
        let palette = self.color_meta.peek(&hero).and_then(|m| m.palette)?;
        self.color_meta.promote(&hero);
        Some(palette)
    }

    /// Returns the single-slot `64×64` Linear-Light pre-blurred cover (`16 KB`) for the
    /// currently playing track if decoded, matching either its hero URL or thumbnail URL.
    /// Returns the caller's canonical `raw_url` key so upgrading from compact to hero for
    /// the same track never triggers a redundant 1.25s self-crossfade.
    pub fn ambient_cover_for<'a>(
        &self,
        raw_url: Option<&'a str>,
    ) -> Option<(&'a str, Arc<AmbientCover64>)> {
        let raw = raw_url?;
        let (stored_url, buf) = self.active_ambient.as_ref()?;
        let hero = hero_artwork_url(raw);
        if stored_url == &hero {
            return Some((raw, buf.clone()));
        }
        if let Some(compact) = compact_artwork_url(Some(raw)) {
            if stored_url.as_str() == compact.as_ref() {
                return Some((raw, buf.clone()));
            }
        }
        None
    }

    /// Ensures the single-slot `64×64` Kawarp cover exists for the currently playing track
    /// even when its thumbnail was previously cached from a scrolling list (`priority = false`).
    /// Uses the compact `96×96` priority fetch in both `Full` and `NowPlayingOnly` modes so
    /// closing Now Playing never needs to keep a `500×500` hero texture pinned in RAM.
    pub fn ensure_active_ambient(&mut self, ctx: &Context, raw_url: &str) {
        if self.mode == ArtworkMode::Off
            || self.window_hidden.load(Ordering::Acquire)
            || self.ambient_cover_for(Some(raw_url)).is_some()
        {
            self.desired_ambient_compact = None;
            return;
        }
        let hero_url = hero_artwork_url(raw_url);
        if self
            .hero_inflight
            .as_ref()
            .is_some_and(|(u, _)| u == &hero_url)
        {
            self.desired_ambient_compact = None;
            return;
        }
        let Some(compact) = compact_artwork_url(Some(raw_url)) else {
            self.desired_ambient_compact = None;
            return;
        };
        let url = compact.into_owned();
        self.desired_ambient_compact = Some(url.clone());
        if self.inflight.contains(&url) || self.is_in_failed_cooldown(&url) {
            return;
        }
        let decode_px = if self.mode == ArtworkMode::NowPlayingOnly {
            self.fetch_gen.fetch_add(1, Ordering::AcqRel);
            self.inflight.clear();
            THUMB_SIZE_LIST_PX
        } else {
            self.thumb_size_px
        };
        self.inflight.insert(url.clone());
        self.spawn_fetch(ctx.clone(), url, decode_px, false, true);
    }

    fn spawn_fetch(&self, ctx: Context, url: String, size_px: u32, is_hero: bool, priority: bool) {
        let tx = self.tx.clone();
        let http_slot = Arc::clone(&self.http_slot);
        let decode_sem = Arc::clone(&self.decode_sem);
        let sem = if is_hero || priority {
            self.hero_sem.clone()
        } else {
            self.sem.clone()
        };
        let hidden = self.window_hidden.clone();
        let mode_atomic = self.mode_atomic.clone();
        let fetch_gen = self.fetch_gen.clone();
        let expected_gen = fetch_gen.load(Ordering::Acquire);
        let hero_gen = self.hero_gen.clone();
        let expected_hero_gen = hero_gen.load(Ordering::Acquire);
        let local_paths = self.local_paths.clone();
        let local_art_gen = self.local_art_gen.clone();
        let expected_local_gen = local_art_gen.load(Ordering::Acquire);
        let is_local_url = url.starts_with(crate::local::LOCAL_ART_PREFIX);

        self.rt.spawn(async move {
            let is_stale = || {
                (is_hero && hero_gen.load(Ordering::Acquire) != expected_hero_gen)
                    || (!is_hero && fetch_gen.load(Ordering::Acquire) != expected_gen)
                    || (is_local_url
                        && local_art_gen.load(Ordering::Acquire) != expected_local_gen)
                    || hidden.load(Ordering::Acquire)
                    || !mode_allows_fetch(mode_atomic.load(Ordering::Acquire), is_hero, priority)
            };
            let send_cancelled = |url: String| {
                let _ = tx.send(LoadedArtwork {
                    url,
                    is_hero,
                    priority,
                    size_px,
                    fetch_gen: expected_gen,
                    hero_gen: expected_hero_gen,
                    local_art_gen: expected_local_gen,
                    cancelled: true,
                    image: None,
                    accent: None,
                    palette: None,
                    ambient_64: None,
                });
            };
            if is_stale() {
                send_cancelled(url);
                return;
            }
            let Ok(_permit) = sem.acquire().await else {
                let _ = tx.send(LoadedArtwork {
                    url,
                    is_hero,
                    priority,
                    size_px,
                    fetch_gen: expected_gen,
                    hero_gen: expected_hero_gen,
                    local_art_gen: expected_local_gen,
                    cancelled: false,
                    image: None,
                    accent: None,
                    palette: None,
                    ambient_64: None,
                });
                return;
            };
            if is_stale() {
                send_cancelled(url);
                return;
            }

            // Local embedded/folder cover art (`local-art://<id>`): NEVER invoke HTTP.
            if let Some(local_id) = crate::local::parse_local_art_key(&url) {
                let Some(path) = local_paths.resolve(local_id) else {
                    // Registry not hydrated yet (e.g. cold startup session restore): cancel
                    // without recording into 60s `FAILED_RETRY_COOLDOWN`.
                    send_cancelled(url);
                    return;
                };
                // Extract local cover bytes BEFORE acquiring `decode_sem` so slow NAS or
                // cloud-file reads never block downloaded hero artwork from decoding.
                let extracted = tokio::task::spawn_blocking(move || {
                    crate::local::tags::extract_embedded_artwork(&path)
                })
                .await
                .ok()
                .flatten();
                if is_stale() {
                    send_cancelled(url);
                    return;
                }
                let maybe = match extracted {
                    Some(bytes) => {
                        let Ok(_decode_permit) = decode_sem.acquire().await else {
                            send_cancelled(url);
                            return;
                        };
                        if is_stale() {
                            send_cancelled(url);
                            return;
                        }
                        tokio::task::spawn_blocking(move || {
                            decode_artwork_bytes(bytes, size_px, is_hero || priority)
                        })
                        .await
                        .ok()
                        .flatten()
                    }
                    None => None,
                };
                if is_stale() {
                    send_cancelled(url);
                    return;
                }
                let (image, accent, palette, ambient_64) = match maybe {
                    Some((img, acc, pal, amb)) => (Some(img), acc, Some(pal), amb),
                    None => (None, None, None, None),
                };
                let _ = tx.send(LoadedArtwork {
                    url,
                    is_hero,
                    priority,
                    size_px,
                    fetch_gen: expected_gen,
                    hero_gen: expected_hero_gen,
                    local_art_gen: expected_local_gen,
                    cancelled: false,
                    image,
                    accent,
                    palette,
                    ambient_64,
                });
                if !hidden.load(Ordering::Acquire) {
                    ctx.request_repaint();
                }
                return;
            }

            let candidates = artwork_fallback_candidates(&url, is_hero);
            let mut decoded = None;
            for candidate in candidates {
                if is_stale() {
                    send_cancelled(url);
                    return;
                }
                let http = http_slot.get_or_init(crate::api::build_no_redirect_http_client);
                let Ok(mut resp) = crate::api::send_verified_cdn_get(
                    http,
                    &candidate,
                    crate::api::is_allowed_artwork_cdn_url,
                    None,
                    None,
                    2,
                )
                .await
                else {
                    continue;
                };
                if !resp.status().is_success() {
                    continue;
                }
                if resp
                    .content_length()
                    .is_some_and(|len| len > MAX_ARTWORK_BYTES as u64)
                {
                    continue;
                }
                if is_stale() {
                    send_cancelled(url);
                    return;
                }
                let initial_cap = resp
                    .content_length()
                    .map(|len| (len as usize).min(256 * 1024))
                    .unwrap_or(16 * 1024);
                let mut bytes = Vec::with_capacity(initial_cap);
                let mut read_ok = true;
                loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            if is_stale() {
                                send_cancelled(url);
                                return;
                            }
                            if bytes.len().saturating_add(chunk.len()) > MAX_ARTWORK_BYTES {
                                read_ok = false;
                                break;
                            }
                            bytes.extend_from_slice(&chunk);
                        }
                        Ok(None) => break,
                        Err(_) => {
                            read_ok = false;
                            break;
                        }
                    }
                }
                if !read_ok || bytes.is_empty() {
                    continue;
                }
                if is_stale() {
                    send_cancelled(url);
                    return;
                }
                let Ok(_decode_permit) = decode_sem.acquire().await else {
                    send_cancelled(url);
                    return;
                };
                if is_stale() {
                    send_cancelled(url);
                    return;
                }
                let maybe = tokio::task::spawn_blocking(move || {
                    decode_artwork_bytes(bytes, size_px, is_hero || priority)
                })
                .await
                .ok()
                .flatten();
                if maybe.is_some() {
                    decoded = maybe;
                    break;
                }
            }
            if is_stale() {
                send_cancelled(url);
                return;
            }
            let (image, accent, palette, ambient_64) = match decoded {
                Some((img, acc, pal, amb)) => (Some(img), acc, Some(pal), amb),
                None => (None, None, None, None),
            };
            let _ = tx.send(LoadedArtwork {
                url,
                is_hero,
                priority,
                size_px,
                fetch_gen: expected_gen,
                hero_gen: expected_hero_gen,
                local_art_gen: expected_local_gen,
                cancelled: false,
                image,
                accent,
                palette,
                ambient_64,
            });
            if !hidden.load(Ordering::Acquire) {
                ctx.request_repaint();
            }
        });
    }

    /// Injects a synthetic high-resolution demo cover directly into the GPU cache for
    /// offline screenshot verification (`--features demo-capture` only; never in release `.exe`).
    #[cfg(feature = "demo-capture")]
    pub fn insert_demo_cover(
        &mut self,
        ctx: &Context,
        raw_url: &str,
        color_img: ColorImage,
        hero_img: Option<ColorImage>,
        palette: ArtworkPalette,
        accent: Color32,
    ) {
        if let Some(compact) = compact_artwork_url(Some(raw_url)) {
            let compact = compact.into_owned();
            let rgba_bytes = color_image_rgba_bytes(&color_img);
            let handle = ctx.load_texture(&compact, color_img, TextureOptions::LINEAR);
            self.insert_thumb(
                compact.clone(),
                CachedThumb {
                    handle,
                    rgba_bytes,
                    last_seen_frame: self.frame_seq,
                    loaded_at: Instant::now() - Duration::from_secs(1),
                },
                Some(raw_url),
            );
            self.color_meta.put(
                compact,
                ArtworkColorMeta {
                    accent: Some(accent),
                    palette: Some(palette),
                },
            );
        }
        if let Some(hero) = hero_img {
            let hero_url = hero_artwork_url(raw_url);
            let amb = Arc::new(build_ambient_cover_64(&hero));
            let handle = ctx.load_texture(format!("hero:{hero_url}"), hero, TextureOptions::LINEAR);
            self.hero = Some((hero_url.clone(), HERO_SIZE_FULL_PX, handle));
            self.active_ambient = Some((hero_url.clone(), amb));
            self.color_meta.put(
                hero_url,
                ArtworkColorMeta {
                    accent: Some(accent),
                    palette: Some(palette),
                },
            );
        }
    }
}

type DecodedArtwork = (
    ColorImage,
    Option<Color32>,
    ArtworkPalette,
    Option<Arc<AmbientCover64>>,
);

fn decode_artwork_bytes(bytes: Vec<u8>, size_px: u32, build_ambient: bool) -> Option<DecodedArtwork> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    drop(bytes);
    let resized = if dyn_img.width() == size_px && dyn_img.height() == size_px {
        dyn_img.into_rgba8()
    } else {
        let scaled = dyn_img.resize_to_fill(size_px, size_px, FilterType::Triangle);
        drop(dyn_img);
        scaled.into_rgba8()
    };
    let size = [resized.width() as usize, resized.height() as usize];
    let color = ColorImage::from_rgba_unmultiplied(size, resized.as_raw());
    drop(resized);
    let accent = extract_accent_color(&color);
    let palette = extract_artwork_palette(&color);
    let ambient_64 = if build_ambient {
        Some(Arc::new(build_ambient_cover_64(&color)))
    } else {
        None
    };
    Some((color, accent, palette, ambient_64))
}

fn hero_artwork_url(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with(crate::local::LOCAL_ART_PREFIX) {
        return t.to_string();
    }
    let trimmed = normalize_artwork_scheme(t);
    for pat in [
        "-large.",
        "-t200x200.",
        "-t300x300.",
        "-badge.",
        "-small.",
        "-tiny.",
    ] {
        if trimmed.contains(pat) {
            return trimmed.replace(pat, "-t500x500.");
        }
    }
    trimmed
}

fn normalize_artwork_scheme(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        raw.to_string()
    }
}

/// Builds deduplicated fallback URL candidates when SoundCloud CDN lacks a rewritten
/// size variant (e.g. older avatars/tracks returning 404 for `-t200x200.` or `-t500x500.`).
fn artwork_fallback_candidates(url: &str, is_hero: bool) -> Vec<String> {
    let t = url.trim();
    if t.is_empty() || t.contains("..") || t.starts_with(crate::local::LOCAL_ART_PREFIX) {
        return Vec::new();
    }
    let primary = normalize_artwork_scheme(t);
    if !crate::api::is_allowed_artwork_cdn_url(&primary) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(4);
    out.push(primary.clone());
    const VARIANTS: &[&str] = &[
        "-t200x200.",
        "-t500x500.",
        "-t300x300.",
        "-large.",
        "-crop.",
        "-original.",
    ];
    let fallbacks: &[&str] = if is_hero {
        &["-t300x300.", "-large.", "-t200x200."]
    } else {
        &["-large.", "-t300x300.", "-t500x500."]
    };
    if let Some(matched) = VARIANTS.iter().copied().find(|pat| primary.contains(pat)) {
        for &target in fallbacks {
            if target != matched {
                let cand = primary.replace(matched, target);
                if crate::api::is_allowed_artwork_cdn_url(&cand) && !out.contains(&cand) {
                    out.push(cand);
                }
            }
        }
    }
    out
}

#[cfg(test)]
pub fn decode_and_resize_rgba(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img
        .resize_to_fill(THUMB_SIZE_LIST_PX, THUMB_SIZE_LIST_PX, FilterType::Triangle)
        .to_rgba8();
    let size = [resized.width() as usize, resized.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, resized.as_raw()))
}

/// Extracts 3 harmonious colors from a cover via 12-sector Hue-Buckets while preserving
/// strict neutral greyscale tones on B&W and dark covers (`is_neutral == true`).
pub fn extract_artwork_palette(img: &ColorImage) -> ArtworkPalette {
    ambient_color::extract_artwork_palette_hue_bucket(img)
}

/// Extracts a vibrant, dark-mode-readable ambient accent color from a decoded cover image.
pub fn extract_accent_color(img: &ColorImage) -> Option<Color32> {
    if img.pixels.is_empty() {
        return None;
    }
    let step = (img.pixels.len() / 1024).max(1);
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    let mut weight_total = 0.0f32;

    for px in img.pixels.iter().step_by(step) {
        if px.a() < 128 {
            continue;
        }
        let r = px.r() as f32 / 255.0;
        let g = px.g() as f32 / 255.0;
        let b = px.b() as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let chroma = max - min;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;

        if !(0.08..=0.92).contains(&luma) || chroma < 0.14 {
            continue;
        }
        let sat = chroma / max.max(0.001);
        let mid_luma = 1.0 - (luma - 0.52).abs() * 1.6;
        let w = sat * sat * mid_luma.max(0.15);
        sum_r += r * w;
        sum_g += g * w;
        sum_b += b * w;
        weight_total += w;
    }

    if weight_total < 0.5 {
        return None;
    }

    let mut r = sum_r / weight_total;
    let mut g = sum_g / weight_total;
    let mut b = sum_b / weight_total;

    let max_c = r.max(g).max(b);
    if max_c > 0.01 && max_c < 0.72 {
        let boost = 0.78 / max_c;
        r = (r * boost).min(1.0);
        g = (g * boost).min(1.0);
        b = (b * boost).min(1.0);
    }

    Some(Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};

    #[test]
    fn decode_and_resize_produces_96x96_rgba_image() {
        let src: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(300, 300, Rgba([255, 85, 0, 255]));
        let mut encoded = std::io::Cursor::new(Vec::new());
        src.write_to(&mut encoded, image::ImageFormat::Png).unwrap();

        let color = decode_and_resize_rgba(encoded.get_ref()).expect("must decode PNG");
        assert_eq!(color.size, [96, 96]);
        assert_eq!(color.pixels.len(), 96 * 96);
    }

    #[test]
    fn extract_accent_picks_vibrant_color() {
        let img = ColorImage::new([32, 32], vec![Color32::from_rgb(48, 130, 246); 32 * 32]);
        let accent = extract_accent_color(&img).expect("vibrant blue cover yields accent");
        assert!(accent.b() > accent.r() && accent.b() >= 180);

        let gray = ColorImage::new([32, 32], vec![Color32::from_rgb(40, 40, 40); 32 * 32]);
        assert!(extract_accent_color(&gray).is_none());
    }

    #[test]
    fn extract_palette_finds_three_distinct_colors_and_lifts_dark_covers() {
        let mut pixels = Vec::with_capacity(48 * 48);
        for y in 0..48 {
            for _x in 0..48 {
                if y < 20 {
                    pixels.push(Color32::from_rgb(255, 85, 16));
                } else if y < 36 {
                    pixels.push(Color32::from_rgb(56, 189, 248));
                } else {
                    pixels.push(Color32::from_rgb(168, 85, 247));
                }
            }
        }
        let img = ColorImage::new([48, 48], pixels);
        let pal = extract_artwork_palette(&img);
        assert_ne!(pal.dominant, pal.secondary);
        assert_ne!(pal.dominant, pal.tertiary);
        assert_ne!(pal.secondary, pal.tertiary);

        let near_black = ColorImage::new([24, 24], vec![Color32::from_rgb(4, 4, 6); 24 * 24]);
        let neutral = extract_artwork_palette(&near_black);
        assert_eq!(neutral, ArtworkPalette::neutral_dark());
        assert!(neutral.is_neutral);
    }

    #[test]
    fn lru_eviction_caps_entries_strictly() {
        let mut cache: lru::LruCache<String, usize> =
            lru::LruCache::new(NonZeroUsize::new(ARTWORK_LRU_CAPACITY).unwrap());
        for i in 0..64 {
            cache.put(format!("url-{i}"), i);
        }
        assert_eq!(cache.len(), ARTWORK_LRU_CAPACITY);
        assert!(cache.get("url-0").is_none());
        assert!(cache.get("url-63").is_some());
    }

    #[test]
    fn artwork_mode_off_and_now_playing_skip_list_requests() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let http = crate::api::test_no_redirect_http_slot();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache = ArtworkCache::new(rt.handle().clone(), http, hidden);
        let ctx = Context::default();

        cache.set_mode(ArtworkMode::NowPlayingOnly);
        assert_eq!(cache.mode(), ArtworkMode::NowPlayingOnly);
        assert!(cache
            .get_or_request(&ctx, "https://i1.sndcdn.com/artworks-abc-large.jpg")
            .is_none());
        assert!(cache.inflight.is_empty());

        cache.set_mode(ArtworkMode::Off);
        assert_eq!(cache.mode(), ArtworkMode::Off);
        assert!(cache
            .get_or_request_active_thumb(&ctx, "https://i1.sndcdn.com/artworks-abc-large.jpg")
            .is_none());
        assert!(cache.hero_inflight.is_none());
    }

    #[test]
    fn set_mode_off_and_release_gpu_textures_drain_channel_and_clear_failed() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let http = crate::api::test_no_redirect_http_slot();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache = ArtworkCache::new(rt.handle().clone(), http, hidden);

        cache
            .failed
            .insert("https://example.com/bad.jpg".to_string(), Instant::now());
        cache
            .inflight
            .insert("https://example.com/in.jpg".to_string());
        cache.hero_inflight = Some(("https://example.com/hero.jpg".to_string(), HERO_SIZE_COMPACT_PX));
        let _ = cache.tx.send(LoadedArtwork {
            url: "https://example.com/queued.jpg".to_string(),
            is_hero: false,
            priority: false,
            size_px: THUMB_SIZE_LIST_PX,
            fetch_gen: 0,
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: Some(ColorImage::new([4, 4], vec![Color32::RED; 16])),
            accent: Some(Color32::RED),
            palette: None,
            ambient_64: None,
        });

        let gen_before = cache.fetch_gen.load(Ordering::Acquire);
        cache.release_gpu_textures();
        assert!(cache.fetch_gen.load(Ordering::Acquire) > gen_before);
        assert!(cache.inflight.is_empty());
        assert!(cache.hero_inflight.is_none());
        assert!(cache.active_ambient.is_none());
        assert!(cache.failed.is_empty());
        assert!(cache.rx.is_empty());

        let _ = cache.tx.send(LoadedArtwork {
            url: "https://example.com/queued2.jpg".to_string(),
            is_hero: true,
            priority: true,
            size_px: HERO_SIZE_COMPACT_PX,
            fetch_gen: 0,
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: Some(ColorImage::new([4, 4], vec![Color32::BLUE; 16])),
            accent: None,
            palette: None,
            ambient_64: None,
        });
        cache.set_mode(ArtworkMode::Off);
        assert!(cache.rx.is_empty());
        assert!(cache.failed.is_empty());
        assert_eq!(
            cache.mode_atomic.load(Ordering::Acquire),
            ArtworkMode::Off.as_u8()
        );
    }

    #[test]
    fn artwork_fallback_candidates_cover_large_and_upgrade_http() {
        let thumb =
            artwork_fallback_candidates("http://i1.sndcdn.com/artworks-123-t200x200.jpg", false);
        assert_eq!(thumb[0], "https://i1.sndcdn.com/artworks-123-t200x200.jpg");
        assert!(thumb.contains(&"https://i1.sndcdn.com/artworks-123-large.jpg".to_string()));
        assert!(thumb.contains(&"https://i1.sndcdn.com/artworks-123-t500x500.jpg".to_string()));

        let hero =
            artwork_fallback_candidates("https://i1.sndcdn.com/artworks-123-t500x500.jpg", true);
        assert_eq!(hero[0], "https://i1.sndcdn.com/artworks-123-t500x500.jpg");
        assert!(hero.contains(&"https://i1.sndcdn.com/artworks-123-large.jpg".to_string()));

        // Untrusted / SSRF / traversal URLs must be rejected before issuing any network request.
        assert!(artwork_fallback_candidates("http://127.0.0.1/art.jpg", false).is_empty());
        assert!(
            artwork_fallback_candidates("https://169.254.169.254/latest/meta-data", true)
                .is_empty()
        );
        assert!(artwork_fallback_candidates("https://evil.example.com/a-large.jpg", false).is_empty());
        assert!(
            artwork_fallback_candidates("https://i1.sndcdn.com:8443/artworks-1-large.jpg", false)
                .is_empty()
        );
        assert!(
            artwork_fallback_candidates("https://i1.sndcdn.com/art/../secret.jpg", false)
                .is_empty()
        );
    }

    #[test]
    fn priority_hero_lane_is_isolated_from_saturated_list_thumbnail_semaphore() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let http = crate::api::test_no_redirect_http_slot();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache = ArtworkCache::new(rt.handle().clone(), http, hidden.clone());
        let ctx = Context::default();

        // Saturate all bulk thumbnail permits as if 18 list rows were queued on restore.
        let _held: Vec<_> = (0..MAX_CONCURRENT_DOWNLOADS)
            .map(|_| cache.sem.clone().try_acquire_owned().expect("bulk permit"))
            .collect();
        assert_eq!(cache.sem.available_permits(), 0);
        // Priority hero/active-track lane still has full capacity immediately.
        assert!(cache.hero_sem.available_permits() >= 1);

        // Hidden window must never pre-warm artwork (0 background tray RAM/network).
        hidden.store(true, Ordering::Release);
        cache.prefetch_active_on_restore(
            &ctx,
            "https://i1.sndcdn.com/artworks-999-large.jpg",
            true,
            HERO_SIZE_COMPACT_PX,
        );
        assert!(cache.hero_inflight.is_none());
        assert!(cache.inflight.is_empty());
    }

    #[test]
    fn offscreen_eviction_keeps_active_and_buffer_and_size_switch_clears_thumbs() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let http = crate::api::test_no_redirect_http_slot();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache = ArtworkCache::new(rt.handle().clone(), http, hidden);
        let ctx = Context::default();

        let mk = |name: &str| {
            ctx.load_texture(
                name,
                ColorImage::new([4, 4], vec![Color32::WHITE; 16]),
                TextureOptions::LINEAR,
            )
        };

        let active_raw = "https://i1.sndcdn.com/artworks-active-large.jpg";
        let active_key = compact_artwork_url(Some(active_raw)).unwrap().into_owned();
        let visible_key = "https://i1.sndcdn.com/artworks-vis-t200x200.jpg".to_string();
        let offscreen_key = "https://i1.sndcdn.com/artworks-old-t200x200.jpg".to_string();

        cache.begin_frame(); // frame 1
        cache.insert_thumb(
            active_key.clone(),
            CachedThumb {
                handle: mk("active"),
                rgba_bytes: 4 * 4 * 4,
                last_seen_frame: 1,
                loaded_at: Instant::now(),
            },
            None,
        );
        cache.insert_thumb(
            offscreen_key.clone(),
            CachedThumb {
                handle: mk("old"),
                rgba_bytes: 4 * 4 * 4,
                last_seen_frame: 1,
                loaded_at: Instant::now(),
            },
            None,
        );

        for _ in 0..8 {
            cache.begin_frame();
        }
        cache.insert_thumb(
            visible_key.clone(),
            CachedThumb {
                handle: mk("vis"),
                rgba_bytes: 4 * 4 * 4,
                last_seen_frame: cache.frame_seq,
                loaded_at: Instant::now(),
            },
            None,
        );

        cache.evict_offscreen(Some(active_raw));
        assert!(
            cache.textures.contains(&active_key),
            "active track cover must stay"
        );
        assert!(
            cache.textures.contains(&visible_key),
            "visible/buffer cover must stay"
        );
        assert!(
            !cache.textures.contains(&offscreen_key),
            "offscreen stale cover must evict"
        );

        cache.set_thumb_size_px(THUMB_SIZE_GRID_PX);
        assert_eq!(cache.thumb_size_px, THUMB_SIZE_GRID_PX);
        assert!(
            cache.textures.is_empty(),
            "switching 96->128 clears old sized thumbs"
        );
    }

    #[test]
    fn evict_all_except_active_drops_all_hidden_thumbs_even_without_frame_advances() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut cache = ArtworkCache::new(
            rt.handle().clone(),
            crate::api::test_no_redirect_http_slot(),
            Arc::new(AtomicBool::new(false)),
        );
        let ctx = egui::Context::default();
        let mk = |name: &str| {
            ctx.load_texture(
                name,
                ColorImage::filled([2, 2], Color32::WHITE),
                TextureOptions::LINEAR,
            )
        };

        let active_raw = "https://i1.sndcdn.com/artworks-active-large.jpg";
        let active_key = compact_artwork_url(Some(active_raw)).unwrap().into_owned();
        let hidden_a = "https://i1.sndcdn.com/artworks-a-t200x200.jpg".to_string();
        let hidden_b = "https://i1.sndcdn.com/artworks-b-t200x200.jpg".to_string();

        cache.begin_frame();
        for (key, name) in [
            (active_key.clone(), "active"),
            (hidden_a.clone(), "a"),
            (hidden_b.clone(), "b"),
        ] {
            cache.insert_thumb(
                key,
                CachedThumb {
                    handle: mk(name),
                    rgba_bytes: 2 * 2 * 4,
                    last_seen_frame: cache.frame_seq,
                    loaded_at: Instant::now(),
                },
                None,
            );
        }
        cache.hero = Some((active_key.clone(), HERO_SIZE_FULL_PX, mk("hero")));

        // Without advancing frame_seq (paused/idle), evict_offscreen keeps all thumbs.
        cache.evict_offscreen(Some(active_raw));
        assert_eq!(cache.textures.len(), 3);
        assert!(cache.has_non_active_thumbs(Some(active_raw)));

        // After the 28s hidden-list debounce, evict_all_except_active drops all non-active
        // thumbs immediately while preserving the active thumb & hero cover.
        let evicted = cache.evict_all_except_active(Some(active_raw));
        assert_eq!(evicted, 2);
        assert!(!cache.has_non_active_thumbs(Some(active_raw)));
        assert!(cache.textures.contains(&active_key));
        assert!(!cache.textures.contains(&hidden_a));
        assert!(!cache.textures.contains(&hidden_b));
        assert!(cache.hero.is_some());

        // Closing Now Playing drops the 500x500 hero texture while keeping the tiny 16 KB
        // active_ambient cover alive for Library's unified Kawarp backdrop; hiding to Tray
        // (`release_gpu_textures`) releases active_ambient cleanly to 0 B.
        cache.active_ambient = Some((
            active_key.clone(),
            Arc::new(build_studio_mesh_64(ArtworkPalette::idle())),
        ));
        assert!(cache.release_hero());
        assert!(cache.hero.is_none());
        assert!(cache.active_ambient.is_some());
        assert!(!cache.release_hero());
        cache.release_gpu_textures();
        assert!(cache.active_ambient.is_none());
    }

    #[test]
    fn ensure_active_ambient_respects_now_playing_only_cooldown_and_stable_key() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();
        let raw = "https://i1.sndcdn.com/artworks-abc123-large.jpg";
        let hero = hero_artwork_url(raw);
        let compact = compact_artwork_url(Some(raw)).unwrap().into_owned();

        // In NowPlayingOnly mode when compact thumb recently failed, ensure_active_ambient must
        // respect cooldown without queueing a hero fetch or looping every frame.
        cache.set_mode(ArtworkMode::NowPlayingOnly);
        cache.record_failed(compact.clone());
        cache.ensure_active_ambient(&ctx, raw);
        assert!(cache.inflight.is_empty());
        assert!(cache.hero_inflight.is_none());

        // NowPlayingOnly accepts strictly 1 active priority thumb (36 KiB) and drops older ones,
        // while rejecting bulk non-priority thumbnails so Library/Miniplayer stay ultra-light.
        let fg = cache.fetch_gen.load(Ordering::Acquire);
        let mk_img = || Some(ColorImage::new([2, 2], vec![Color32::WHITE; 4]));
        let _ = cache.tx.send(LoadedArtwork {
            url: "https://i1.sndcdn.com/artworks-bulk-t200x200.jpg".to_string(),
            is_hero: false,
            priority: false,
            size_px: THUMB_SIZE_LIST_PX,
            fetch_gen: fg,
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: mk_img(),
            accent: None,
            palette: None,
            ambient_64: None,
        });
        let _ = cache.tx.send(LoadedArtwork {
            url: "https://i1.sndcdn.com/artworks-a-t200x200.jpg".to_string(),
            is_hero: false,
            priority: true,
            size_px: THUMB_SIZE_LIST_PX,
            fetch_gen: fg,
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: mk_img(),
            accent: None,
            palette: None,
            ambient_64: None,
        });
        let _ = cache.tx.send(LoadedArtwork {
            url: "https://i1.sndcdn.com/artworks-b-t200x200.jpg".to_string(),
            is_hero: false,
            priority: true,
            size_px: THUMB_SIZE_LIST_PX,
            fetch_gen: fg,
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: mk_img(),
            accent: None,
            palette: None,
            ambient_64: None,
        });
        assert_eq!(cache.drain_ready(&ctx), 2);
        assert_eq!(cache.textures.len(), 1);
        assert!(cache
            .textures
            .contains("https://i1.sndcdn.com/artworks-b-t200x200.jpg"));
        assert!(!cache
            .textures
            .contains("https://i1.sndcdn.com/artworks-bulk-t200x200.jpg"));

        // Adaptive hero resolution: <= 380 pt decodes compact 320px; > 380 pt decodes crisp 500px.
        assert_eq!(hero_decode_size_px(338.0), HERO_SIZE_COMPACT_PX);
        assert_eq!(hero_decode_size_px(380.0), HERO_SIZE_COMPACT_PX);
        assert_eq!(hero_decode_size_px(440.0), HERO_SIZE_FULL_PX);
        assert_eq!(hero_decode_size_px(500.0), HERO_SIZE_FULL_PX);
        assert_eq!(hero_decode_size_px(f32::NAN), HERO_SIZE_COMPACT_PX);

        // Rapid track skipping in NowPlayingOnly bumps fetch_gen and clears stale inflight slots
        // so skipped tracks queued behind `hero_sem` abort instead of decoding ahead of current.
        let gen_before_skip = cache.fetch_gen.load(Ordering::Acquire);
        cache
            .inflight
            .insert("https://i1.sndcdn.com/artworks-old-t200x200.jpg".to_string());
        let _ = cache.get_or_request_active_thumb(
            &ctx,
            "https://i1.sndcdn.com/artworks-skipped-new-large.jpg",
        );
        assert!(cache.fetch_gen.load(Ordering::Acquire) > gen_before_skip);
        assert!(!cache
            .inflight
            .contains("https://i1.sndcdn.com/artworks-old-t200x200.jpg"));
        assert_eq!(cache.inflight.len(), 1);
        cache.release_gpu_textures();

        // Stable canonical key: compact -> hero upgrade for the same track keeps identical key.
        let cov = Arc::new(build_studio_mesh_64(ArtworkPalette::idle()));
        cache.active_ambient = Some((compact.clone(), cov.clone()));
        let key_from_compact = cache.ambient_cover_for(Some(raw)).unwrap().0;
        cache.active_ambient = Some((hero, cov.clone()));
        let key_from_hero = cache.ambient_cover_for(Some(raw)).unwrap().0;
        assert_eq!(key_from_compact, raw);
        assert_eq!(key_from_compact, key_from_hero);

        // Switching A -> B (in-flight) -> A clears desired_ambient_compact so B's late
        // completion cannot overwrite A's resident cover.
        cache.set_mode(ArtworkMode::Full);
        cache.active_ambient = Some((compact, cov.clone()));
        let other_compact = compact_artwork_url(Some(
            "https://i1.sndcdn.com/artworks-other999-large.jpg",
        ))
        .unwrap()
        .into_owned();
        cache.desired_ambient_compact = Some(other_compact.clone());
        cache.ensure_active_ambient(&ctx, raw);
        assert!(cache.desired_ambient_compact.is_none());
        let _ = cache.tx.send(LoadedArtwork {
            url: other_compact,
            is_hero: false,
            priority: true,
            size_px: THUMB_SIZE_LIST_PX,
            fetch_gen: cache.fetch_gen.load(Ordering::Acquire),
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: Some(ColorImage::new([2, 2], vec![Color32::WHITE; 4])),
            accent: None,
            palette: None,
            ambient_64: Some(cov),
        });
        let _ = cache.drain_ready(&ctx);
        assert_eq!(cache.ambient_cover_for(Some(raw)).unwrap().0, raw);
    }

    #[test]
    fn idle_viewport_eviction_drops_stale_offscreen_thumbs_without_evicting_visible_ones() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();

        let active_raw = "https://i1.sndcdn.com/artworks-active-large.jpg";
        let visible_raw = "https://i1.sndcdn.com/artworks-visible-large.jpg";
        let scrolled_raw = "https://i1.sndcdn.com/artworks-scrolled-large.jpg";
        let active_key = compact_artwork_url(Some(active_raw)).unwrap().into_owned();
        let visible_key = compact_artwork_url(Some(visible_raw)).unwrap().into_owned();
        let scrolled_key = compact_artwork_url(Some(scrolled_raw)).unwrap().into_owned();
        let mk = |name: &str| {
            ctx.load_texture(
                name,
                ColorImage::new([2, 2], vec![Color32::WHITE; 4]),
                TextureOptions::LINEAR,
            )
        };

        cache.begin_frame(); // frame 1: scrolled row was seen
        for (k, name) in [
            (&active_key, "a"),
            (&visible_key, "v"),
            (&scrolled_key, "s"),
        ] {
            cache.insert_thumb(
                k.clone(),
                CachedThumb {
                    handle: mk(name),
                    rgba_bytes: 2 * 2 * 4,
                    last_seen_frame: 1,
                    loaded_at: Instant::now(),
                },
                None,
            );
        }

        // Frame 2 (user stopped scrolling on 0 Hz Library): only visible_key painted on frame 2.
        cache.begin_frame();
        cache.textures.get_mut(&visible_key).unwrap().last_seen_frame = 2;
        assert!(cache.has_stale_offscreen_thumbs(Some(active_raw)));

        // Normal 6-frame grace keeps scrolled_key during scrolling; idle settle evicts it
        // immediately while preserving both active_key and visible_key (0 flicker).
        cache.evict_offscreen(Some(active_raw));
        assert!(cache.textures.contains(&scrolled_key));

        let evicted = cache.evict_unseen_this_frame(Some(active_raw));
        assert_eq!(evicted, 1);
        assert!(!cache.textures.contains(&scrolled_key));
        assert!(cache.textures.contains(&visible_key));
        assert!(cache.textures.contains(&active_key));
        assert!(!cache.has_stale_offscreen_thumbs(Some(active_raw)));
    }

    #[test]
    fn color_meta_preserves_palette_on_accent_clear_and_skips_miss_promotion() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);

        let raw_a = "https://i1.sndcdn.com/artworks-meta-a-large.jpg";
        let raw_b = "https://i1.sndcdn.com/artworks-meta-b-large.jpg";
        let key_a = compact_artwork_url(Some(raw_a)).unwrap().into_owned();
        let key_b = compact_artwork_url(Some(raw_b)).unwrap().into_owned();
        let accent_a = Color32::from_rgb(255, 85, 0);
        let accent_b = Color32::from_rgb(48, 130, 246);
        let pal_a = ArtworkPalette {
            dominant: accent_a,
            secondary: Color32::from_rgb(200, 60, 20),
            tertiary: Color32::from_rgb(120, 40, 10),
            is_neutral: false,
        };

        cache.record_color_meta(&key_a, Some(accent_a), Some(pal_a));
        cache.record_color_meta(&key_b, Some(accent_b), None);

        // Simulate thumb eviction of key_a: accent is cleared while palette survives.
        if let Some(meta) = cache.color_meta.peek_mut(&key_a) {
            meta.accent = None;
        }
        assert_eq!(cache.palette_for(Some(raw_a)), Some(pal_a));
        // Now key_a is MRU and key_b is LRU; move key_b back to MRU first.
        assert_eq!(cache.accent_for(Some(raw_b)), Some(accent_b));
        assert_eq!(
            cache.color_meta.peek_lru().map(|(k, _)| k.as_str()),
            Some(key_a.as_str())
        );

        // Missing accent on key_a must NOT promote key_a ahead of key_b.
        assert_eq!(cache.accent_for(Some(raw_a)), None);
        assert_eq!(
            cache.color_meta.peek_lru().map(|(k, _)| k.as_str()),
            Some(key_a.as_str())
        );
    }

    #[test]
    fn stale_thumbnail_after_thumb_size_switch_does_not_upload_or_clear_inflight() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();
        let url = "https://i1.sndcdn.com/artworks-switch-t200x200.jpg".to_string();
        let old_gen = cache.fetch_gen.load(Ordering::Acquire);

        let _ = cache.tx.send(LoadedArtwork {
            url: url.clone(),
            is_hero: false,
            priority: false,
            size_px: THUMB_SIZE_LIST_PX,
            fetch_gen: old_gen,
            hero_gen: 0,
            local_art_gen: 0,
            cancelled: false,
            image: Some(ColorImage::new([4, 4], vec![Color32::GREEN; 16])),
            accent: Some(Color32::GREEN),
            palette: None,
            ambient_64: None,
        });

        cache.set_thumb_size_px(THUMB_SIZE_GRID_PX);
        cache.inflight.insert(url.clone());

        let uploaded = cache.drain_ready(&ctx);
        assert_eq!(uploaded, 0);
        assert!(cache.inflight.contains(&url));
        assert!(!cache.textures.contains(&url));
    }

    #[test]
    fn byte_budget_evicts_oldest_unseen_thumbs_down_to_2_mib() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();

        // Advance past frame 2 so frame-0 entries are eligible for eviction.
        for i in 0..40usize {
            let url = format!("https://i1.sndcdn.com/artworks-budget-{i}-t200x200.jpg");
            let img = ColorImage::new([128, 128], vec![Color32::GRAY; 128 * 128]);
            let handle = ctx.load_texture(&url, img, TextureOptions::LINEAR);
            cache.insert_thumb(
                url,
                CachedThumb {
                    handle,
                    rgba_bytes: 128 * 128 * 4,
                    last_seen_frame: 0,
                    loaded_at: Instant::now(),
                },
                None,
            );
            if i == 30 {
                cache.begin_frame();
                cache.begin_frame();
            }
        }
        cache.evict_for_byte_budget(None);
        assert!(cache.thumbs_rgba_bytes() <= MAX_THUMB_VRAM_BYTES);
        assert_eq!(cache.thumbs_rgba_bytes(), cache.textures.len() * 128 * 128 * 4);
    }

    #[test]
    fn byte_budget_never_evicts_current_or_previous_frame_or_active_thumb() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();
        cache.begin_frame();
        cache.begin_frame();
        let active_raw = "https://i1.sndcdn.com/artworks-active-large.jpg";
        let active_key = compact_artwork_url(Some(active_raw)).unwrap().into_owned();
        let active_img = ColorImage::new([128, 128], vec![Color32::RED; 128 * 128]);
        let active_handle = ctx.load_texture(&active_key, active_img, TextureOptions::LINEAR);
        cache.insert_thumb(
            active_key.clone(),
            CachedThumb {
                handle: active_handle,
                rgba_bytes: 128 * 128 * 4,
                last_seen_frame: 0,
                loaded_at: Instant::now(),
            },
            Some(active_raw),
        );

        // Insert 36 covers all marked seen on current/previous frame (> 2 MiB total).
        for i in 0..36usize {
            let url = format!("https://i1.sndcdn.com/artworks-vis-{i}-t200x200.jpg");
            let img = ColorImage::new([128, 128], vec![Color32::BLUE; 128 * 128]);
            let handle = ctx.load_texture(&url, img, TextureOptions::LINEAR);
            let seen_frame = if i % 2 == 0 {
                cache.frame_seq
            } else {
                cache.frame_seq - 1
            };
            cache.insert_thumb(
                url,
                CachedThumb {
                    handle,
                    rgba_bytes: 128 * 128 * 4,
                    last_seen_frame: seen_frame,
                    loaded_at: Instant::now(),
                },
                Some(active_raw),
            );
        }
        assert!(cache.textures.contains(&active_key));
        assert_eq!(cache.textures.len(), 37);
    }

    #[test]
    fn push_replacing_existing_key_and_clear_local_art_keep_bytes_exact() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();

        let local_key = format!("{}42", crate::local::LOCAL_ART_PREFIX);
        let img1 = ColorImage::new([96, 96], vec![Color32::RED; 96 * 96]);
        let h1 = ctx.load_texture(&local_key, img1, TextureOptions::LINEAR);
        cache.insert_thumb(
            local_key.clone(),
            CachedThumb {
                handle: h1,
                rgba_bytes: 96 * 96 * 4,
                last_seen_frame: 1,
                loaded_at: Instant::now(),
            },
            None,
        );
        let img2 = ColorImage::new([128, 128], vec![Color32::GREEN; 128 * 128]);
        let h2 = ctx.load_texture(&local_key, img2, TextureOptions::LINEAR);
        cache.insert_thumb(
            local_key.clone(),
            CachedThumb {
                handle: h2,
                rgba_bytes: 128 * 128 * 4,
                last_seen_frame: 1,
                loaded_at: Instant::now(),
            },
            None,
        );
        assert_eq!(cache.thumbs_rgba_bytes(), 128 * 128 * 4);

        cache.clear_local_art_cache();
        assert_eq!(cache.thumbs_rgba_bytes(), 0);
        assert!(!cache.is_hero_fading());
    }

    #[test]
    fn hero_arrival_skips_stale_prev_fade_when_incoming_thumb_was_already_displayed() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hidden = Arc::new(AtomicBool::new(false));
        let mut cache =
            ArtworkCache::new(rt.handle().clone(), crate::api::test_no_redirect_http_slot(), hidden);
        let ctx = Context::default();

        let track_a_raw = "https://i1.sndcdn.com/artworks-track-a-large.jpg";
        let track_b_raw = "https://i1.sndcdn.com/artworks-track-b-large.jpg";
        let track_c_raw = "https://i1.sndcdn.com/artworks-track-c-large.jpg";
        let hero_a_url = hero_artwork_url(track_a_raw);
        let hero_b_url = hero_artwork_url(track_b_raw);
        let hero_c_url = hero_artwork_url(track_c_raw);
        let thumb_b_url = compact_artwork_url(Some(track_b_raw)).unwrap().into_owned();

        // Track A hero is currently loaded.
        let hero_a_handle = ctx.load_texture(
            "hero:a",
            ColorImage::new([4, 4], vec![Color32::RED; 16]),
            TextureOptions::LINEAR,
        );
        cache.hero = Some((hero_a_url, HERO_SIZE_FULL_PX, hero_a_handle));

        // Track B thumbnail is already cached in the LRU (e.g., clicked from Library).
        let thumb_b_handle = ctx.load_texture(
            "thumb:b",
            ColorImage::new([4, 4], vec![Color32::GREEN; 16]),
            TextureOptions::LINEAR,
        );
        cache.insert_thumb(
            thumb_b_url,
            CachedThumb {
                handle: thumb_b_handle,
                rgba_bytes: 4 * 4 * 4,
                last_seen_frame: cache.frame_seq,
                loaded_at: Instant::now(),
            },
            None,
        );

        // Switching to Track B renders thumb B immediately as fallback.
        let (curr_id, fade) =
            cache.get_or_request_hero_with_fade(&ctx, track_b_raw, HERO_SIZE_FULL_PX, true);
        assert!(curr_id.is_some());
        assert!(fade.is_none());

        // When Track B's high-res hero subsequently arrives, it must NOT flash back to Track A.
        let gen_b = cache.hero_gen.load(Ordering::Acquire);
        let _ = cache.tx.send(LoadedArtwork {
            url: hero_b_url,
            is_hero: true,
            priority: true,
            size_px: HERO_SIZE_FULL_PX,
            fetch_gen: 0,
            hero_gen: gen_b,
            local_art_gen: 0,
            cancelled: false,
            image: Some(ColorImage::new([4, 4], vec![Color32::GREEN; 16])),
            accent: Some(Color32::GREEN),
            palette: None,
            ambient_64: None,
        });
        assert_eq!(cache.drain_ready(&ctx), 1);
        assert!(
            !cache.is_hero_fading(),
            "must not crossfade back to track A after track B thumbnail was already shown"
        );

        // By contrast, switching to Track C with no cached thumbnail keeps Track B's hero
        // visible while Track C's hero is in flight (no blank placeholder flash) and then
        // crossfades smoothly from B -> C when Track C's hero arrives.
        let hero_b_id = cache.hero.as_ref().map(|(_, _, h)| h.id());
        let (curr_c, fade_c) =
            cache.get_or_request_hero_with_fade(&ctx, track_c_raw, HERO_SIZE_FULL_PX, true);
        assert_eq!(curr_c, hero_b_id);
        assert!(fade_c.is_none());
        let gen_c = cache.hero_gen.load(Ordering::Acquire);
        let _ = cache.tx.send(LoadedArtwork {
            url: hero_c_url,
            is_hero: true,
            priority: true,
            size_px: HERO_SIZE_FULL_PX,
            fetch_gen: 0,
            hero_gen: gen_c,
            local_art_gen: 0,
            cancelled: false,
            image: Some(ColorImage::new([4, 4], vec![Color32::BLUE; 16])),
            accent: Some(Color32::BLUE),
            palette: None,
            ambient_64: None,
        });
        assert_eq!(cache.drain_ready(&ctx), 1);
        assert!(
            cache.is_hero_fading(),
            "direct hero B -> hero C transition without fallback thumb should crossfade smoothly"
        );
    }
}
