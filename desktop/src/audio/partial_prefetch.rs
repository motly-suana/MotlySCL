// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Partial Next-Track Prefetch gate (`PrefetchGate`) and scheduling helpers.
//!
//! Coordinates two-phase next-track streaming without duplicating sockets, FDs, or byte 0:
//! 1. **Prefix Warm Phase (`HOLDING`)**: downloads only the opening `~22 s` (HLS) or `512 KiB`
//!    (progressive, `768 KiB` HLS cap) using `HLS_PREFETCH_SEGMENTS = 1`, flushes `.part` to
//!    disk, **drops the HTTP response/socket** (0 idle sockets / TLS buffers), and signals
//!    `prefix_ready` so streaming head analysis (`BPM`, `Camelot`, `LUFS`, silence edge) runs
//!    immediately and instant playback handover is armed.
//! 2. **Instant Handover / Promote Phase (`RELEASED`)**: on manual Next click, natural track
//!    end, or sample-accurate AutoMix pre-warm, `release_full_download()` wakes the parked
//!    download task in 0 ms to continue appending from `next_seg_idx` or `Range: bytes={off}-`
//!    into the exact same `.part` file until EOF -> commits cleanly into `AudioCache`.
//! 3. **Strict 1-Slot Bound (`CANCELLED`)**: switching `next_track_hint` or stopping cancels
//!    the gate immediately and deletes the old `.part` file.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};

use tokio::sync::Notify;

/// Target HLS prefix duration (~22s gives 14s AutoMix analysis + 8s playback cushion).
pub const PARTIAL_PREFETCH_TARGET_SECS: f64 = 22.0;

/// Hard byte ceiling for HLS partial prefix (`768 KiB`).
pub const PARTIAL_PREFETCH_HLS_MAX_BYTES: u64 = 768 * 1024;

/// Progressive HTTP Range partial prefix size (`512 KiB`, `bytes=0-524287`).
pub const PARTIAL_PREFETCH_PROG_BYTES: u64 = 512 * 1024;

/// Stall timeout (seconds) when prefix download stops making progress.
pub const PARTIAL_PREFETCH_STALL_TIMEOUT_SECS: u64 = 8;

/// Minimum stable playback seconds before background partial prefetch arms on a fresh track
/// (prevents wasted network requests when skipping rapidly through a queue).
pub const ANTI_SKIP_DEBOUNCE_SECS: f64 = 5.0;

/// Minimum remaining-time window (seconds) that always permits arming next-track prefetch.
pub const PARTIAL_PREFETCH_WINDOW_MIN_SECS: f64 = 25.0;

/// Codec-aware minimum flushed prefix bytes before live playback can start safely.
pub const CODEC_READY_BYTES_OPUS: u64 = 48 * 1024;
pub const CODEC_READY_BYTES_DEFAULT: u64 = 96 * 1024;

const STATE_HOLDING: u8 = 0;
const STATE_RELEASED: u8 = 1;
const STATE_CANCELLED: u8 = 2;

/// Outcome returned when a parked partial-prefetch HTTP task wakes from [`PrefetchGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateWaitOutcome {
    ResumeFull,
    Cancelled,
}

/// Lock-free async pause/resume gate embedded in `DiskStreamSink` for partial next-track prefetch.
pub struct PrefetchGate {
    state: AtomicU8,
    prefix_ready: AtomicBool,
    prefix_bytes: AtomicU64,
    #[cfg(test)]
    prefix_secs_bits: AtomicU64,
    prefix_notify: Notify,
    gate_notify: Notify,
}

impl Default for PrefetchGate {
    fn default() -> Self {
        Self::new()
    }
}

impl PrefetchGate {
    pub fn new() -> Self {
        Self {
            state: AtomicU8::new(STATE_HOLDING),
            prefix_ready: AtomicBool::new(false),
            prefix_bytes: AtomicU64::new(0),
            #[cfg(test)]
            prefix_secs_bits: AtomicU64::new(0.0_f64.to_bits()),
            prefix_notify: Notify::new(),
            gate_notify: Notify::new(),
        }
    }

    #[inline]
    pub fn is_holding(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_HOLDING
    }

    #[cfg(test)]
    #[inline]
    pub fn is_released(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_RELEASED
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_CANCELLED
    }

    #[inline]
    pub fn is_prefix_ready(&self) -> bool {
        self.prefix_ready.load(Ordering::Acquire)
    }

    #[inline]
    pub fn prefix_bytes(&self) -> u64 {
        self.prefix_bytes.load(Ordering::Acquire)
    }

    #[cfg(test)]
    #[inline]
    pub fn prefix_secs(&self) -> f64 {
        f64::from_bits(self.prefix_secs_bits.load(Ordering::Acquire))
    }

    /// Called by the stream downloader after flushing the opening prefix (`~22 s` / `512–768 KiB`)
    /// to disk and closing the active HTTP response body.
    pub fn mark_prefix_ready(&self, bytes: u64, _secs: f64) {
        self.prefix_bytes.store(bytes, Ordering::Release);
        #[cfg(test)]
        {
            let clean_secs = if _secs.is_finite() {
                _secs.max(0.0)
            } else {
                0.0
            };
            self.prefix_secs_bits
                .store(clean_secs.to_bits(), Ordering::Release);
        }
        self.prefix_ready.store(true, Ordering::Release);
        self.prefix_notify.notify_waiters();
    }

    /// Awaits until either `mark_prefix_ready` fires or the gate is cancelled (arm-before-check).
    pub async fn wait_prefix_ready(&self) -> bool {
        loop {
            let notified = self.prefix_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return false;
            }
            if self.is_prefix_ready() {
                return true;
            }
            notified.await;
        }
    }

    /// Called by the stream downloader after closing its prefix HTTP socket. Parks at zero
    /// network/CPU cost until either [`release_full_download`] or [`cancel`] fires.
    pub async fn wait_resume_or_cancel(&self) -> GateWaitOutcome {
        loop {
            let notified = self.gate_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            match self.state.load(Ordering::Acquire) {
                STATE_RELEASED => return GateWaitOutcome::ResumeFull,
                STATE_CANCELLED => return GateWaitOutcome::Cancelled,
                _ => {}
            }
            notified.await;
        }
    }

    /// Transitions `HOLDING -> RELEASED`, waking the parked downloader to continue appending
    /// the remainder of the track into the same `.part` file.
    pub fn release_full_download(&self) {
        let _ = self.state.compare_exchange(
            STATE_HOLDING,
            STATE_RELEASED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.gate_notify.notify_waiters();
    }

    /// Cancels a holding gate, waking both prefix waiters and parked download tasks immediately.
    /// Once a prefetch has already been promoted (`STATE_RELEASED`), cancellation is ignored so
    /// a stale prefetch handle can never abort the now-active playing track (which aborts via `LiveDownload::abort`).
    pub fn cancel(&self) {
        let _ = self.state.compare_exchange(
            STATE_HOLDING,
            STATE_CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.gate_notify.notify_waiters();
        self.prefix_notify.notify_waiters();
    }
}

/// Codec-aware minimum flushed prefix bytes required before live decoding begins.
#[inline]
pub fn codec_ready_bytes(is_opus: bool) -> u64 {
    if is_opus {
        CODEC_READY_BYTES_OPUS
    } else {
        CODEC_READY_BYTES_DEFAULT
    }
}

/// Returns `true` when the active track should arm partial prefetch for the next queue item.
///
/// Works even when `TransitionMode::Off` (provided `enable_partial_prefetch` is enabled),
/// while guarding against rapid manual-skipping spam via `ANTI_SKIP_DEBOUNCE_SECS` (`5.0 s`).
pub fn can_arm_partial_prefetch(
    enable_partial_prefetch: bool,
    transition_enabled: bool,
    song_pos_secs: f64,
    remaining_secs: f64,
    fade_secs: f32,
    has_outgoing_or_armed: bool,
    loading_gen: u64,
) -> bool {
    if loading_gen != 0 || has_outgoing_or_armed {
        return false;
    }
    if !enable_partial_prefetch && !transition_enabled {
        return false;
    }
    let lead_window = if transition_enabled {
        (f64::from(fade_secs.max(1.5)) + 16.0).max(PARTIAL_PREFETCH_WINDOW_MIN_SECS)
    } else {
        PARTIAL_PREFETCH_WINDOW_MIN_SECS
    };
    if remaining_secs <= lead_window {
        return true;
    }
    // When partial prefetch is enabled, warm the opening prefix once the user has settled
    // into the current track for >= 5 s so manual Next clicks start instantaneously.
    enable_partial_prefetch && song_pos_secs >= ANTI_SKIP_DEBOUNCE_SECS
}

/// Scans `haystack` for `needle` (used to detect fast-start MP4 `moov` inside the 512 KiB prefix).
pub fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn gate_holds_signals_prefix_and_resumes_cleanly() {
        let gate = Arc::new(PrefetchGate::new());
        assert!(gate.is_holding());

        let g2 = Arc::clone(&gate);
        let waiter = tokio::spawn(async move { g2.wait_resume_or_cancel().await });

        gate.mark_prefix_ready(524_288, 22.5);
        assert!(gate.wait_prefix_ready().await);
        assert_eq!(gate.prefix_bytes(), 524_288);
        assert!((gate.prefix_secs() - 22.5).abs() < 1e-6);

        gate.release_full_download();
        assert_eq!(waiter.await.unwrap(), GateWaitOutcome::ResumeFull);
        assert!(gate.is_released());
        // A stale cancel after promotion must not overwrite STATE_RELEASED or fail commit.
        gate.cancel();
        assert!(gate.is_released());
        assert!(!gate.is_cancelled());
    }

    #[tokio::test]
    async fn gate_cancel_unblocks_both_prefix_and_resume_waiters() {
        let gate = Arc::new(PrefetchGate::new());
        let g1 = Arc::clone(&gate);
        let g2 = Arc::clone(&gate);
        let t1 = tokio::spawn(async move { g1.wait_prefix_ready().await });
        let t2 = tokio::spawn(async move { g2.wait_resume_or_cancel().await });

        gate.cancel();
        assert!(!t1.await.unwrap());
        assert_eq!(t2.await.unwrap(), GateWaitOutcome::Cancelled);
    }

    #[test]
    fn arm_partial_prefetch_debounces_rapid_skips_and_works_when_transitions_off() {
        // Rapid skip (only 1.2s played, 180s left) -> do NOT arm yet
        assert!(!can_arm_partial_prefetch(
            true, false, 1.2, 180.0, 0.0, false, 0
        ));
        // Settled playback (6s played) with transitions OFF -> arms partial prefetch
        assert!(can_arm_partial_prefetch(
            true, false, 6.0, 175.0, 0.0, false, 0
        ));
        // Near end of track -> arms even right after a seek near the end
        assert!(can_arm_partial_prefetch(
            true, false, 0.5, 20.0, 0.0, false, 0
        ));
        // Disabled partial prefetch AND disabled transitions -> never arms
        assert!(!can_arm_partial_prefetch(
            false, false, 30.0, 15.0, 0.0, false, 0
        ));
        // Loading or active transition -> never arms
        assert!(!can_arm_partial_prefetch(
            true, true, 30.0, 15.0, 5.0, true, 0
        ));
        assert!(!can_arm_partial_prefetch(
            true, true, 30.0, 15.0, 5.0, false, 7
        ));
    }
}
