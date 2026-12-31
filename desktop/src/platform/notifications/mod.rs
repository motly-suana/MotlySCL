// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-idle-RAM, 3-OS native track-change system notifications (Issue #116).
//!
//! Architecture & leak-prevention invariants:
//! - **0 B RAM / 0% CPU when disabled** (strictly opt-in, default OFF; disabled by Ultra-Lite).
//! - **Single-flight coalesced Tokio worker** (`pending` + `worker_active` + `Notify`):
//!   zero dedicated OS threads, zero task pile-up on rapid skips, 500 ms debounce on track
//!   changes (0 ms on explicit test button), panic-safe RAII worker guard, and 0 tasks at rest.
//! - **Playback-start identity deduplication**: tracks are identified per playback start (not raw
//!   audio `load_gen`), so uncached seeks and duplicate progressive `TrackLoadReady` emissions
//!   never double-notify while deliberate replays and crossfades always notify cleanly.
//! - **Transient `64×64` cover art**: fetched lazily through MotlySCL's neutral, no-redirect HTTP
//!   client under strict SoundCloud CDN allowlist (`512 KiB` cap, `1.5s` timeout, `image::Limits`),
//!   then released automatically after delivery (Linux in-memory D-Bus `image-data` with 0 temp
//!   files; Windows single-slot `OwnedHicon` auto-destroyed after ~8 s / replacement / shutdown;
//!   macOS OS-managed `UNNotificationAttachment` purged on disable/exit).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
pub(crate) mod windows;

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use image::imageops::FilterType;
use tokio::sync::Notify;

use crate::api::catalog::compact_artwork_url;
use crate::config::{AppConfig, ArtworkMode, TrackNotificationScope};
use crate::i18n::{tr, Language};

const DEBOUNCE_DELAY: Duration = Duration::from_millis(500);
const ARTWORK_FETCH_TIMEOUT: Duration = Duration::from_millis(1_500);
const MAX_NOTIF_ARTWORK_BYTES: usize = 512 * 1024;
pub(crate) const NOTIF_ARTWORK_SIZE_PX: u32 = 64;
const MAX_TITLE_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 180;
#[cfg(target_os = "windows")]
const WIN_BALLOON_ICON_TTL: Duration = Duration::from_secs(8);

pub(crate) struct TransientThumbnail {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct PendingNotification {
    title: String,
    body: String,
    artwork_url: Option<String>,
    deadline: Instant,
    seq: u64,
    playback_id: Option<u64>,
    is_test: bool,
}

#[cfg(target_os = "linux")]
type PlatformState = linux::PlatformState;
#[cfg(target_os = "windows")]
type PlatformState = windows::PlatformState;
#[cfg(target_os = "macos")]
type PlatformState = macos::PlatformState;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
#[derive(Default)]
struct PlatformState;

struct NotificationInner {
    rt: tokio::runtime::Handle,
    no_redirect_http: Arc<OnceLock<reqwest::Client>>,
    window_hidden: Arc<AtomicBool>,
    window_focused: Arc<AtomicBool>,
    enabled: AtomicBool,
    scope: AtomicU8,
    include_artwork: AtomicBool,
    artwork_mode_off: AtomicBool,
    next_playback_id: AtomicU64,
    last_notified_id: AtomicU64,
    next_seq: AtomicU64,
    cancel_seq: AtomicU64,
    worker_active: AtomicBool,
    pending: Mutex<Option<PendingNotification>>,
    wake: Arc<Notify>,
    platform: PlatformState,
}

impl NotificationInner {
    fn has_newer_pending(&self, seq: u64) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|p| p.seq > seq)
    }

    fn current_scope_allows(&self) -> bool {
        let scope = TrackNotificationScope::from_u8(self.scope.load(Ordering::Acquire));
        let hidden = self.window_hidden.load(Ordering::Acquire);
        let focused = self.window_focused.load(Ordering::Acquire);
        scope_allows_notification(scope, hidden, focused)
    }

    fn artwork_allowed(&self) -> bool {
        !self.artwork_mode_off.load(Ordering::Acquire)
            && self.include_artwork.load(Ordering::Acquire)
    }
}

/// Panic-safe RAII guard ensuring `worker_active` is always reset (and Windows balloon HICON
/// released) even if an unexpected unwind occurs inside the notification worker task.
struct WorkerActiveGuard {
    inner: Arc<NotificationInner>,
    disarmed: bool,
}

impl WorkerActiveGuard {
    fn new(inner: Arc<NotificationInner>) -> Self {
        Self {
            inner,
            disarmed: false,
        }
    }

    fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for WorkerActiveGuard {
    fn drop(&mut self) {
        if !self.disarmed {
            #[cfg(target_os = "windows")]
            self.inner.platform.release_balloon_icon();
            self.inner.worker_active.store(false, Ordering::Release);
        }
    }
}

/// Thread-safe, cheap-to-clone controller shared between `MotlyApp` and `HeadlessController`.
#[derive(Clone)]
pub struct NotificationController {
    inner: Arc<NotificationInner>,
}

impl NotificationController {
    pub fn new(
        rt: tokio::runtime::Handle,
        no_redirect_http: Arc<OnceLock<reqwest::Client>>,
        window_hidden: Arc<AtomicBool>,
        window_focused: Arc<AtomicBool>,
        cfg: &AppConfig,
    ) -> Self {
        Self {
            inner: Arc::new(NotificationInner {
                rt,
                no_redirect_http,
                window_hidden,
                window_focused,
                enabled: AtomicBool::new(cfg.enable_track_notifications),
                scope: AtomicU8::new(cfg.track_notification_scope.as_u8()),
                include_artwork: AtomicBool::new(cfg.track_notification_artwork),
                artwork_mode_off: AtomicBool::new(cfg.artwork_mode == ArtworkMode::Off),
                next_playback_id: AtomicU64::new(1),
                last_notified_id: AtomicU64::new(0),
                next_seq: AtomicU64::new(1),
                cancel_seq: AtomicU64::new(0),
                worker_active: AtomicBool::new(false),
                pending: Mutex::new(None),
                wake: Arc::new(Notify::new()),
                platform: PlatformState::default(),
            }),
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn attach_win_tray_target(&self, target: Arc<windows::WinTrayNotifyTarget>) {
        self.inner.platform.attach_target(target);
    }

    /// Synchronizes live settings atomically and immediately releases platform resources if disabled.
    pub fn sync_config(&self, cfg: &AppConfig) {
        let was_enabled = self
            .inner
            .enabled
            .swap(cfg.enable_track_notifications, Ordering::AcqRel);
        self.inner
            .scope
            .store(cfg.track_notification_scope.as_u8(), Ordering::Release);
        self.inner
            .include_artwork
            .store(cfg.track_notification_artwork, Ordering::Release);
        self.inner
            .artwork_mode_off
            .store(cfg.artwork_mode == ArtworkMode::Off, Ordering::Release);

        if was_enabled && !cfg.enable_track_notifications {
            self.cancel_and_clear();
        } else if !was_enabled && cfg.enable_track_notifications {
            #[cfg(target_os = "macos")]
            macos::request_authorization_once();
        }
    }

    /// Allocates a strictly monotonic playback-start identity whenever a new track (or deliberate
    /// replay / crossfade) begins so callers can pair track metadata with its exact identity;
    /// seeks and duplicate progressive `TrackLoadReady` events keep the same ID and never re-notify.
    pub fn begin_track_playback(&self) -> u64 {
        self.inner.next_playback_id.fetch_add(1, Ordering::AcqRel)
    }

    /// Enqueues a debounced track-change notification if enabled, unseen for `playback_id`,
    /// and permitted by the configured window/tray visibility scope.
    pub fn notify_track_if_eligible(
        &self,
        title: &str,
        artist: &str,
        artwork_url: Option<&str>,
        playback_id: u64,
    ) {
        if !self.inner.enabled.load(Ordering::Acquire) {
            return;
        }
        // Validate non-empty title BEFORE claiming `playback_id` so incomplete metadata never
        // consumes the track's notification slot before the real title arrives.
        let clean_title = sanitize_notification_text(title, MAX_TITLE_CHARS);
        if clean_title.is_empty() {
            return;
        }
        // Claim `playback_id` monotonically BEFORE checking scope so a second `TrackLoadReady`
        // emitted when progressive download finishes never fires late after the user switches tabs.
        if !claim_generation(&self.inner.last_notified_id, playback_id) {
            return;
        }
        if !self.inner.current_scope_allows() {
            return;
        }

        let clean_body = sanitize_notification_text(artist, MAX_BODY_CHARS);
        let art = artwork_url
            .map(str::trim)
            .filter(|u| !u.is_empty() && !u.starts_with(crate::local::LOCAL_ART_PREFIX))
            .map(str::to_string);

        self.enqueue(PendingNotification {
            title: clean_title,
            body: clean_body,
            artwork_url: art,
            deadline: Instant::now() + DEBOUNCE_DELAY,
            seq: self.inner.next_seq.fetch_add(1, Ordering::AcqRel),
            playback_id: Some(playback_id),
            is_test: false,
        });
    }

    /// Sends an immediate, silent test notification (bypasses scope, dedup, and debounce).
    pub fn send_test(&self, lang: Language) {
        #[cfg(target_os = "macos")]
        macos::request_authorization_once();

        let s = tr(lang);
        let title = sanitize_notification_text(s.perf_notif_test_title, MAX_TITLE_CHARS);
        let body = sanitize_notification_text(s.perf_notif_test_body, MAX_BODY_CHARS);
        self.enqueue(PendingNotification {
            title,
            body,
            artwork_url: None,
            deadline: Instant::now(),
            seq: self.inner.next_seq.fetch_add(1, Ordering::AcqRel),
            playback_id: None,
            is_test: true,
        });
    }

    /// Cancels any pending notification and synchronously releases OS notification resources.
    pub fn shutdown(&self) {
        self.inner.enabled.store(false, Ordering::Release);
        self.cancel_and_clear();
    }

    fn cancel_and_clear(&self) {
        let next = self.inner.next_seq.fetch_add(1, Ordering::AcqRel);
        self.inner.cancel_seq.fetch_max(next, Ordering::AcqRel);
        {
            let mut guard = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            *guard = None;
        }
        clear_platform(&self.inner);
        self.inner.wake.notify_one();
    }

    fn enqueue(&self, item: PendingNotification) {
        {
            let mut guard = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            // Keep a newer queued track if an older playback start raced in late.
            let keep_existing = !item.is_test
                && guard
                    .as_ref()
                    .is_some_and(|prev| !prev.is_test && prev.playback_id > item.playback_id);
            if !keep_existing {
                *guard = Some(item);
            }
        }
        self.inner.wake.notify_one();
        if self
            .inner
            .worker_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let inner = Arc::clone(&self.inner);
            self.inner.rt.spawn(async move {
                run_single_flight_worker(inner).await;
            });
        }
    }
}

async fn run_single_flight_worker(inner: Arc<NotificationInner>) {
    let mut active_guard = WorkerActiveGuard::new(Arc::clone(&inner));
    #[cfg(target_os = "windows")]
    let mut win_icon_expiry: Option<(Instant, u64)> = None;

    loop {
        let step = {
            let mut guard = inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                None => {
                    // Clearing `worker_active` while holding `pending` prevents lost wakeups:
                    // any concurrent `enqueue()` either inserts before we lock (so we see `Some`)
                    // or locks after we store `false` (so its CAS spawns a new worker).
                    #[cfg(target_os = "windows")]
                    {
                        if let Some((exp, icon_cancel_seq)) = win_icon_expiry {
                            if inner.cancel_seq.load(Ordering::Acquire) != icon_cancel_seq {
                                // `cancel_and_clear` already released the icon; exit to 0 tasks now.
                                inner.worker_active.store(false, Ordering::Release);
                                active_guard.disarm();
                                break;
                            }
                            let now = Instant::now();
                            if exp > now {
                                Err(exp - now)
                            } else {
                                inner.platform.release_balloon_icon();
                                inner.worker_active.store(false, Ordering::Release);
                                active_guard.disarm();
                                break;
                            }
                        } else {
                            inner.worker_active.store(false, Ordering::Release);
                            active_guard.disarm();
                            break;
                        }
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        inner.worker_active.store(false, Ordering::Release);
                        active_guard.disarm();
                        break;
                    }
                }
                Some(p) => {
                    let now = Instant::now();
                    if p.deadline > now {
                        Err(p.deadline - now)
                    } else {
                        Ok(guard.take().expect("pending notification present"))
                    }
                }
            }
        };

        match step {
            Err(wait) => {
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = inner.wake.notified() => {}
                }
            }
            Ok(item) => {
                if item.seq < inner.cancel_seq.load(Ordering::Acquire) {
                    continue;
                }
                if !item.is_test
                    && (!inner.enabled.load(Ordering::Acquire) || !inner.current_scope_allows())
                {
                    continue;
                }

                let mut thumb = if let Some(ref url) = item.artwork_url {
                    if inner.artwork_allowed() {
                        fetch_transient_thumbnail(&inner.no_redirect_http, url).await
                    } else {
                        None
                    }
                } else {
                    None
                };

                if item.seq < inner.cancel_seq.load(Ordering::Acquire)
                    || (!item.is_test
                        && (!inner.enabled.load(Ordering::Acquire)
                            || !inner.current_scope_allows()))
                    || inner.has_newer_pending(item.seq)
                {
                    drop(thumb);
                    continue;
                }

                // Re-check artwork flags in case the user disabled Cover Art while fetching.
                if !inner.artwork_allowed() {
                    thumb = None;
                }

                #[cfg(target_os = "windows")]
                let cancel_before_send = inner.cancel_seq.load(Ordering::Acquire);
                #[cfg(target_os = "windows")]
                let outcome = deliver_platform(&inner, &item, thumb).await;
                #[cfg(not(target_os = "windows"))]
                deliver_platform(&inner, &item, thumb).await;

                #[cfg(target_os = "windows")]
                match outcome {
                    windows::WinSendOutcome::SentWithIcon => {
                        win_icon_expiry =
                            Some((Instant::now() + WIN_BALLOON_ICON_TTL, cancel_before_send));
                    }
                    windows::WinSendOutcome::SentNoIcon => {
                        win_icon_expiry = None;
                    }
                    windows::WinSendOutcome::Failed => {
                        // Preserve any existing `win_icon_expiry` so a previously retained
                        // `OwnedHicon` still expires cleanly at its TTL instead of leaking.
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
async fn deliver_platform(
    inner: &Arc<NotificationInner>,
    item: &PendingNotification,
    thumb: Option<TransientThumbnail>,
) {
    linux::send(
        &inner.platform,
        &item.title,
        &item.body,
        thumb,
        item.seq,
        &inner.cancel_seq,
    )
    .await;
}

#[cfg(target_os = "windows")]
async fn deliver_platform(
    inner: &Arc<NotificationInner>,
    item: &PendingNotification,
    thumb: Option<TransientThumbnail>,
) -> windows::WinSendOutcome {
    let inner_cloned = Arc::clone(inner);
    let title = item.title.clone();
    let body = item.body.clone();
    let is_test = item.is_test;
    let seq = item.seq;
    // Run Win32 `Shell_NotifyIconW` RPC on the blocking pool so a momentarily stalled Explorer
    // never blocks Tokio async worker threads (audio streaming HTTP / timers).
    tokio::task::spawn_blocking(move || {
        windows::send(
            &inner_cloned.platform,
            &title,
            &body,
            thumb,
            is_test,
            seq,
            &inner_cloned.cancel_seq,
            &inner_cloned.enabled,
        )
    })
    .await
    .unwrap_or(windows::WinSendOutcome::Failed)
}

#[cfg(target_os = "macos")]
async fn deliver_platform(
    inner: &Arc<NotificationInner>,
    item: &PendingNotification,
    thumb: Option<TransientThumbnail>,
) {
    let inner_cloned = Arc::clone(inner);
    let title = item.title.clone();
    let body = item.body.clone();
    let seq = item.seq;
    let is_test = item.is_test;
    let _ = tokio::task::spawn_blocking(move || {
        macos::send_fenced(
            &inner_cloned.platform,
            &title,
            &body,
            thumb,
            seq,
            is_test,
            &inner_cloned.cancel_seq,
            &inner_cloned.enabled,
        );
    })
    .await;
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
async fn deliver_platform(
    _inner: &Arc<NotificationInner>,
    _item: &PendingNotification,
    _thumb: Option<TransientThumbnail>,
) {
}

fn clear_platform(inner: &NotificationInner) {
    #[cfg(target_os = "linux")]
    linux::clear(&inner.platform, &inner.rt);
    #[cfg(target_os = "windows")]
    windows::clear(&inner.platform);
    #[cfg(target_os = "macos")]
    macos::clear(&inner.platform);
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let _ = inner;
}

fn claim_generation(slot: &AtomicU64, generation: u64) -> bool {
    if generation == 0 {
        return false;
    }
    let mut cur = slot.load(Ordering::Acquire);
    loop {
        if generation <= cur {
            return false;
        }
        match slot.compare_exchange_weak(cur, generation, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(actual) => cur = actual,
        }
    }
}

pub(crate) fn scope_allows_notification(
    scope: TrackNotificationScope,
    window_hidden: bool,
    window_focused: bool,
) -> bool {
    match scope {
        TrackNotificationScope::Always => true,
        TrackNotificationScope::InBackground => window_hidden || !window_focused,
        TrackNotificationScope::TrayOnly => window_hidden,
    }
}

/// Strips control chars, collapses whitespace, and caps length cleanly at `max_chars`
/// Unicode scalar values (appending `…` if truncated).
pub(crate) fn sanitize_notification_text(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(raw.len().min(max_chars.saturating_mul(2)));
    let mut chars = 0usize;
    let mut prev_space = true;
    let mut truncated = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                if chars >= max_chars {
                    truncated = true;
                    break;
                }
                out.push(' ');
                chars += 1;
                prev_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if chars >= max_chars {
            truncated = true;
            break;
        }
        out.push(ch);
        chars += 1;
        prev_space = false;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    if truncated && max_chars >= 2 && !out.is_empty() {
        if out.chars().count() >= max_chars {
            out.pop();
            while out.ends_with(' ') {
                out.pop();
            }
        }
        out.push('…');
    }
    out
}

/// Strictly validates notification artwork URLs against SoundCloud's CDN host allowlist.
/// Rejects `..` on the raw trimmed URL BEFORE `url::Url::parse`.
pub(crate) fn is_allowed_notification_artwork_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return false;
    }
    let Ok(parsed) = url::Url::parse(trimmed) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    if parsed.port().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host_lc = host.to_ascii_lowercase();
    host_lc == "sndcdn.com" || host_lc.ends_with(".sndcdn.com")
}

/// Builds up to 2 compact HTTPS CDN candidates (`-t200x200.` then `-large.`) for fast,
/// low-bandwidth transient notification thumbnail decoding.
pub(crate) fn notification_artwork_candidates(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return Vec::new();
    }
    let upgraded = if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        trimmed.to_string()
    };
    if !is_allowed_notification_artwork_url(&upgraded) {
        return Vec::new();
    }
    let primary = compact_artwork_url(Some(&upgraded))
        .map(|c| c.into_owned())
        .unwrap_or(upgraded);
    let mut out = Vec::with_capacity(2);
    if is_allowed_notification_artwork_url(&primary) {
        out.push(primary.clone());
        if primary.contains("-t200x200.") {
            let fallback = primary.replace("-t200x200.", "-large.");
            if fallback != primary && is_allowed_notification_artwork_url(&fallback) {
                out.push(fallback);
            }
        }
    }
    out
}

async fn fetch_transient_thumbnail(
    http_slot: &OnceLock<reqwest::Client>,
    raw_url: &str,
) -> Option<TransientThumbnail> {
    let candidates = notification_artwork_candidates(raw_url);
    if candidates.is_empty() {
        return None;
    }
    let http = http_slot
        .get_or_init(crate::api::build_no_redirect_http_client)
        .clone();

    tokio::time::timeout(ARTWORK_FETCH_TIMEOUT, async move {
        for candidate in candidates {
            let Ok(mut resp) = http.get(&candidate).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            if resp
                .content_length()
                .is_some_and(|len| len > MAX_NOTIF_ARTWORK_BYTES as u64)
            {
                continue;
            }
            let init_cap = resp
                .content_length()
                .map(|len| (len as usize).min(64 * 1024))
                .unwrap_or(16 * 1024);
            let mut bytes = Vec::with_capacity(init_cap);
            let mut ok = true;
            loop {
                match resp.chunk().await {
                    Ok(Some(chunk)) => {
                        if bytes.len().saturating_add(chunk.len()) > MAX_NOTIF_ARTWORK_BYTES {
                            ok = false;
                            break;
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok || bytes.is_empty() {
                continue;
            }
            let decoded = tokio::task::spawn_blocking(move || decode_transient_thumbnail(bytes))
                .await
                .ok()
                .flatten();
            if decoded.is_some() {
                return decoded;
            }
        }
        None
    })
    .await
    .ok()
    .flatten()
}

pub(crate) fn decode_transient_thumbnail(bytes: Vec<u8>) -> Option<TransientThumbnail> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    drop(bytes);
    let rgba =
        if dyn_img.width() == NOTIF_ARTWORK_SIZE_PX && dyn_img.height() == NOTIF_ARTWORK_SIZE_PX {
            dyn_img.into_rgba8()
        } else {
            let scaled = dyn_img.resize_to_fill(
                NOTIF_ARTWORK_SIZE_PX,
                NOTIF_ARTWORK_SIZE_PX,
                FilterType::Triangle,
            );
            drop(dyn_img);
            scaled.into_rgba8()
        };
    let width = rgba.width();
    let height = rgba.height();
    let raw = rgba.into_raw();
    Some(TransientThumbnail {
        width,
        height,
        rgba: raw,
    })
}

/// Converts tightly packed straight RGBA8 pixels to premultiplied BGRA8 for Win32 32-bit
/// alpha DIB icons (preventing additive bright halos on translucent PNG/WebP cover artwork).
#[cfg(any(target_os = "windows", test))]
pub(crate) fn rgba_to_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3];
        match a {
            255 => {
                out.push(px[2]);
                out.push(px[1]);
                out.push(px[0]);
                out.push(255);
            }
            0 => out.extend_from_slice(&[0, 0, 0, 0]),
            _ => {
                let a16 = u16::from(a);
                out.push(((u16::from(px[2]) * a16 + 127) / 255) as u8);
                out.push(((u16::from(px[1]) * a16 + 127) / 255) as u8);
                out.push(((u16::from(px[0]) * a16 + 127) / 255) as u8);
                out.push(a);
            }
        }
    }
    out
}

/// Encodes UTF-8 text into a fixed-size NUL-terminated UTF-16 buffer (never splitting
/// surrogate pairs and appending `…` when truncated).
#[cfg(any(target_os = "windows", test))]
pub(crate) fn encode_utf16_fixed<const N: usize>(text: &str) -> [u16; N] {
    let mut buf = [0u16; N];
    if N <= 1 {
        return buf;
    }
    let max_units = N - 1;
    let total_units: usize = text.chars().map(char::len_utf16).sum();
    let needs_ellipsis = total_units > max_units && max_units >= 2;
    let budget = if needs_ellipsis {
        max_units - 1
    } else {
        max_units
    };
    let mut pos = 0usize;
    let mut tmp = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut tmp);
        if pos + encoded.len() > budget {
            break;
        }
        buf[pos..pos + encoded.len()].copy_from_slice(encoded);
        pos += encoded.len();
    }
    if needs_ellipsis && pos < max_units {
        buf[pos] = '…' as u16;
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_matrix_matches_window_visibility_and_focus() {
        use TrackNotificationScope::{Always, InBackground, TrayOnly};

        // Visible + focused
        assert!(!scope_allows_notification(InBackground, false, true));
        assert!(!scope_allows_notification(TrayOnly, false, true));
        assert!(scope_allows_notification(Always, false, true));

        // Visible + unfocused
        assert!(scope_allows_notification(InBackground, false, false));
        assert!(!scope_allows_notification(TrayOnly, false, false));
        assert!(scope_allows_notification(Always, false, false));

        // Hidden to tray / minimized
        assert!(scope_allows_notification(InBackground, true, false));
        assert!(scope_allows_notification(TrayOnly, true, false));
        assert!(scope_allows_notification(Always, true, false));
    }

    #[test]
    fn claim_generation_is_strictly_monotonic_and_deduplicates_stream_ready() {
        let slot = AtomicU64::new(0);
        assert!(!claim_generation(&slot, 0));
        assert!(claim_generation(&slot, 5));
        // Second `TrackLoadReady` emitted on progressive download completion is rejected.
        assert!(!claim_generation(&slot, 5));
        assert!(!claim_generation(&slot, 4));
        assert!(claim_generation(&slot, 6));
    }

    #[test]
    fn artwork_url_guard_rejects_ssrf_and_path_traversal_and_picks_compact_variants() {
        assert!(!is_allowed_notification_artwork_url(""));
        assert!(!is_allowed_notification_artwork_url(
            "https://i1.sndcdn.com/artworks-123/../secret.jpg"
        ));
        assert!(!is_allowed_notification_artwork_url(
            "http://i1.sndcdn.com/artworks-123-large.jpg"
        ));
        assert!(!is_allowed_notification_artwork_url(
            "https://evil.example.com/artworks-123-large.jpg"
        ));
        assert!(!is_allowed_notification_artwork_url(
            "https://user:pass@i1.sndcdn.com/artworks-123-large.jpg"
        ));
        assert!(!is_allowed_notification_artwork_url(
            "https://i1.sndcdn.com:8443/artworks-123-large.jpg"
        ));
        assert!(is_allowed_notification_artwork_url(
            "https://i1.sndcdn.com/artworks-123-t200x200.jpg"
        ));

        let cands =
            notification_artwork_candidates("http://i1.sndcdn.com/artworks-abc-t500x500.jpg");
        assert_eq!(
            cands,
            vec![
                "https://i1.sndcdn.com/artworks-abc-t200x200.jpg".to_string(),
                "https://i1.sndcdn.com/artworks-abc-large.jpg".to_string(),
            ]
        );
        assert!(notification_artwork_candidates("https://127.0.0.1/a.png").is_empty());
    }

    #[test]
    fn sanitize_and_utf16_fixed_preserve_multibyte_and_surrogates() {
        assert_eq!(
            sanitize_notification_text("  Track\n\tName \x07  ", 40),
            "Track Name"
        );
        assert_eq!(sanitize_notification_text("abcdefgh", 5), "abcd…");

        // 4-byte emoji takes 2 UTF-16 code units; buffer of 6 units (5 chars + NUL) must not split.
        let encoded = encode_utf16_fixed::<6>("🎵🎵🎵");
        assert_eq!(encoded[5], 0);
        let decoded = String::from_utf16(&encoded[..5]).expect("valid UTF-16 without split pair");
        assert_eq!(decoded, "🎵🎵…");

        let exact = encode_utf16_fixed::<6>("hello");
        assert_eq!(exact[5], 0);
        assert_eq!(String::from_utf16(&exact[..5]).unwrap(), "hello");
    }

    #[test]
    fn rgba_to_bgra_swaps_red_and_blue_channels() {
        let bgra = rgba_to_bgra(&[
            10, 20, 30, 255, // opaque
            100, 200, 50, 128, // translucent -> premultiplied
            255, 255, 255, 0, // fully transparent -> zeroed RGB
        ]);
        assert_eq!(bgra, vec![30, 20, 10, 255, 25, 100, 50, 128, 0, 0, 0, 0]);
    }

    #[test]
    fn decode_transient_thumbnail_resizes_png_to_64x64_and_rejects_corrupt_bytes() {
        use image::codecs::png::PngEncoder;
        use image::{ExtendedColorType, ImageEncoder};

        let mut png_bytes = Vec::new();
        let pixels = vec![0xFFu8; 4 * 4 * 4];
        PngEncoder::new(&mut png_bytes)
            .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
            .expect("encode 4x4 png");

        let thumb = decode_transient_thumbnail(png_bytes).expect("decode valid png");
        assert_eq!(thumb.width, NOTIF_ARTWORK_SIZE_PX);
        assert_eq!(thumb.height, NOTIF_ARTWORK_SIZE_PX);
        assert_eq!(
            thumb.rgba.len(),
            (NOTIF_ARTWORK_SIZE_PX * NOTIF_ARTWORK_SIZE_PX * 4) as usize
        );
        assert!(decode_transient_thumbnail(b"not-a-valid-image".to_vec()).is_none());
    }

    #[test]
    fn disabled_controller_spawns_nothing_and_duplicate_generation_is_suppressed() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("tokio runtime");
        let http_slot = Arc::new(OnceLock::new());
        let hidden = Arc::new(AtomicBool::new(false));
        let focused = Arc::new(AtomicBool::new(true));
        let mut cfg = AppConfig::default();

        // Default is strictly opt-in OFF: zero worker spawned, nothing queued.
        let ctrl = NotificationController::new(
            rt.handle().clone(),
            http_slot,
            hidden.clone(),
            focused.clone(),
            &cfg,
        );
        ctrl.notify_track_if_eligible("Song A", "Artist A", None, 1);
        assert!(!ctrl.inner.worker_active.load(Ordering::Acquire));
        assert!(ctrl.inner.pending.lock().unwrap().is_none());

        // Enable in InBackground mode while focused: gen=10 is claimed and suppressed,
        // so a late second TrackLoadReady(gen=10) after unfocusing still must NOT notify.
        cfg.enable_track_notifications = true;
        cfg.track_notification_scope = TrackNotificationScope::InBackground;
        ctrl.sync_config(&cfg);
        ctrl.notify_track_if_eligible("Song B", "Artist B", None, 10);
        assert!(!ctrl.inner.worker_active.load(Ordering::Acquire));
        assert!(ctrl.inner.pending.lock().unwrap().is_none());

        focused.store(false, Ordering::Release);
        ctrl.notify_track_if_eligible("Song B", "Artist B", None, 10);
        assert!(!ctrl.inner.worker_active.load(Ordering::Acquire));
        assert!(ctrl.inner.pending.lock().unwrap().is_none());

        ctrl.shutdown();
    }

    #[test]
    fn empty_title_does_not_consume_playback_id_and_newer_pending_wins() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("tokio runtime");
        let http_slot = Arc::new(OnceLock::new());
        let hidden = Arc::new(AtomicBool::new(true));
        let focused = Arc::new(AtomicBool::new(false));
        let mut cfg = AppConfig::default();
        cfg.enable_track_notifications = true;
        cfg.track_notification_scope = TrackNotificationScope::Always;

        let ctrl =
            NotificationController::new(rt.handle().clone(), http_slot, hidden, focused, &cfg);
        let id1 = ctrl.begin_track_playback();
        // Empty title must NOT claim `id1`.
        ctrl.notify_track_if_eligible("   \n ", "Artist", None, id1);
        assert_eq!(ctrl.inner.last_notified_id.load(Ordering::Acquire), 0);

        // Once the real title arrives, `id1` claims cleanly.
        ctrl.notify_track_if_eligible("Track 1", "Artist 1", None, id1);
        assert_eq!(ctrl.inner.last_notified_id.load(Ordering::Acquire), id1);

        // A seek keeps the same playback_id and must NOT enqueue a second notification.
        let prev_seq = ctrl
            .inner
            .pending
            .lock()
            .unwrap()
            .as_ref()
            .expect("queued")
            .seq;
        ctrl.notify_track_if_eligible("Track 1", "Artist 1", None, id1);
        assert_eq!(
            ctrl.inner
                .pending
                .lock()
                .unwrap()
                .as_ref()
                .expect("queued")
                .seq,
            prev_seq
        );

        // Deliberate new track / replay advances playback_id and replaces pending.
        let id2 = ctrl.begin_track_playback();
        assert!(id2 > id1);
        ctrl.notify_track_if_eligible("Track 2", "Artist 2", None, id2);
        assert_eq!(
            ctrl.inner
                .pending
                .lock()
                .unwrap()
                .as_ref()
                .expect("queued")
                .playback_id,
            Some(id2)
        );

        // A late older enqueue must never overwrite the newer playback_id.
        ctrl.enqueue(PendingNotification {
            title: "Stale Track 1".to_string(),
            body: "Artist 1".to_string(),
            artwork_url: None,
            deadline: Instant::now() + DEBOUNCE_DELAY,
            seq: ctrl.inner.next_seq.fetch_add(1, Ordering::AcqRel),
            playback_id: Some(id1),
            is_test: false,
        });
        assert_eq!(
            ctrl.inner
                .pending
                .lock()
                .unwrap()
                .as_ref()
                .expect("queued")
                .title,
            "Track 2"
        );

        ctrl.shutdown();
    }
}
