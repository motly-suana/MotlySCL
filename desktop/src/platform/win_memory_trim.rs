// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

//! Active memory-reclaim state machine for long-running visible Windows sessions.
//!
//! Designed with zero permanent background OS threads: the pure state machine
//! (`ActiveTrimController`) is polled opportunistically inside the existing event loop
//! and dispatches a single one-shot `spawn_blocking` call only when growth exceeds
//! threshold while the UI is calm and system RAM pressure stays below 85%.
//! Freezes completely to `0 Hz` once settled and idle or while hidden/occluded.

use std::time::{Duration, Instant};

/// Wait past initial Windows Defender scanning after startup before first active trim.
pub const START_DELAY: Duration = Duration::from_secs(18);
/// Polling cadence while actively observing a visible session.
pub const LOOK_EVERY: Duration = Duration::from_secs(5);
/// Skip trimming when working set changed by more than 2 MiB between consecutive samples.
pub const MOVING_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;
/// Trigger active trim once working set grows at least 6 MiB above the settled baseline.
pub const GROWN_THRESHOLD_BYTES: u64 = 6 * 1024 * 1024;
/// Margin used after `SETTLE_WAIT` to detect whether trimmed pages immediately faulted back.
pub const REBOUND_MARGIN_BYTES: u64 = 3 * 1024 * 1024;
/// Delay after trimming before evaluating whether working set stayed reduced.
pub const SETTLE_WAIT: Duration = Duration::from_secs(20);
/// Minimum cooldown between trims when a previous trim rebounded.
pub const BACKOFF_MIN: Duration = Duration::from_secs(30);
/// Maximum exponential backoff ceiling (10 minutes) to avoid trim/page-fault loops.
pub const BACKOFF_MAX: Duration = Duration::from_secs(600);
/// Freeze active polling to `0 Hz` once settled, paused, and inactive for 30 seconds.
pub const IDLE_FREEZE_AFTER: Duration = Duration::from_secs(30);
/// Never trim when global physical RAM load is at or above 85% (avoids SSD paging).
pub const MAX_SYSTEM_MEMORY_LOAD_PCT: u32 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrimProbe {
    pub private_working_set_bytes: u64,
    pub system_memory_load_pct: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryProbeResult {
    Ready(TrimProbe),
    /// Host OS does not report `PrivateWorkingSetSize` (e.g. Windows older than 10 22H2).
    Unsupported,
    /// Transient query failure (e.g. `GlobalMemoryStatusEx` returned 0); retry later.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimDecision {
    Skip,
    TriggerTrim,
    DisablePermanently,
}

/// Deterministic, zero-allocation state machine for active visible-window memory reclaim.
/// Compiled and unit-tested across all OSes so state transitions are verified on Linux CI.
#[derive(Debug)]
pub struct ActiveTrimController {
    next_check: Option<Instant>,
    last_sample_bytes: Option<u64>,
    settled_bytes: Option<u64>,
    awaiting_settle_before_bytes: Option<u64>,
    backoff: Duration,
    last_activity_at: Instant,
    hidden: bool,
    disabled: bool,
}

impl ActiveTrimController {
    pub fn new(now: Instant) -> Self {
        Self {
            next_check: Some(now + START_DELAY),
            last_sample_bytes: None,
            settled_bytes: None,
            awaiting_settle_before_bytes: None,
            backoff: BACKOFF_MIN,
            last_activity_at: now,
            hidden: false,
            disabled: false,
        }
    }

    pub fn notify_activity(&mut self, now: Instant) {
        self.last_activity_at = now;
        if self.disabled || self.hidden {
            return;
        }
        if self.next_check.is_none() {
            self.next_check = Some(now + LOOK_EVERY);
        }
    }

    pub fn set_hidden_or_occluded(&mut self, hidden: bool, now: Instant) {
        if self.hidden == hidden {
            return;
        }
        self.hidden = hidden;
        if self.disabled {
            self.next_check = None;
            return;
        }
        if hidden {
            self.next_check = None;
            self.awaiting_settle_before_bytes = None;
            self.last_sample_bytes = None;
        } else {
            self.last_activity_at = now;
            self.next_check = Some(now + LOOK_EVERY);
        }
    }

    /// Cancels pending post-trim settle bookkeeping when an off-thread trim did not run
    /// (e.g. host RAM load jumped above 85% before execution or dispatch failed), avoiding
    /// a false rebound backoff penalty while still respecting idle freeze when paused.
    pub fn on_trim_skipped(&mut self, now: Instant, playing: bool) {
        if self.awaiting_settle_before_bytes.take().is_none() {
            return;
        }
        if self.disabled || self.hidden {
            return;
        }
        self.next_check = if self.should_idle_freeze(now, playing) {
            None
        } else {
            Some(now + BACKOFF_MIN)
        };
    }

    /// Defers the next check by [`LOOK_EVERY`] without querying OS memory counters when
    /// the UI or audio engine is already known to be busy.
    pub fn defer_while_busy(&mut self, now: Instant) {
        if self.disabled || self.hidden {
            self.next_check = None;
            return;
        }
        self.next_check = Some(now + LOOK_EVERY);
    }

    #[inline]
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.disabled || self.hidden {
            None
        } else {
            self.next_check
        }
    }

    #[inline]
    fn should_idle_freeze(&self, now: Instant, playing: bool) -> bool {
        !playing
            && self.awaiting_settle_before_bytes.is_none()
            && now.saturating_duration_since(self.last_activity_at) >= IDLE_FREEZE_AFTER
    }

    /// Evaluates one probe sample at `now`.
    ///
    /// Invariant: every return path either clears `next_check` to `None` or advances it
    /// strictly past `now`, guaranteeing zero busy-spin in `ControlFlow::WaitUntil`.
    pub fn evaluate(
        &mut self,
        now: Instant,
        probe_res: MemoryProbeResult,
        busy: bool,
        playing: bool,
    ) -> TrimDecision {
        if self.disabled || self.hidden {
            self.next_check = None;
            return TrimDecision::Skip;
        }

        let probe = match probe_res {
            MemoryProbeResult::Unsupported => {
                self.disabled = true;
                self.next_check = None;
                self.awaiting_settle_before_bytes = None;
                return TrimDecision::DisablePermanently;
            }
            MemoryProbeResult::Unavailable => {
                self.next_check = if self.should_idle_freeze(now, playing) {
                    None
                } else {
                    Some(now + LOOK_EVERY)
                };
                return TrimDecision::Skip;
            }
            MemoryProbeResult::Ready(p) => p,
        };

        let used = probe.private_working_set_bytes;
        if used == 0 {
            self.disabled = true;
            self.next_check = None;
            self.awaiting_settle_before_bytes = None;
            return TrimDecision::DisablePermanently;
        }

        if busy {
            self.next_check = Some(now + LOOK_EVERY);
            return TrimDecision::Skip;
        }

        if let Some(before_bytes) = self.awaiting_settle_before_bytes.take() {
            self.last_sample_bytes = Some(used);
            if used.saturating_add(REBOUND_MARGIN_BYTES) > before_bytes {
                self.backoff = self.backoff.saturating_mul(2).min(BACKOFF_MAX);
                self.next_check = if self.should_idle_freeze(now, playing) {
                    None
                } else {
                    Some(now + self.backoff)
                };
            } else {
                self.settled_bytes = Some(used);
                self.backoff = BACKOFF_MIN;
                self.next_check = if self.should_idle_freeze(now, playing) {
                    None
                } else {
                    Some(now + LOOK_EVERY)
                };
            }
            return TrimDecision::Skip;
        }

        if probe.system_memory_load_pct >= MAX_SYSTEM_MEMORY_LOAD_PCT {
            self.next_check = if self.should_idle_freeze(now, playing) {
                None
            } else {
                Some(now + LOOK_EVERY)
            };
            return TrimDecision::Skip;
        }

        let prev_sample = self.last_sample_bytes.replace(used);
        if let Some(prev) = prev_sample {
            if used.abs_diff(prev) > MOVING_THRESHOLD_BYTES {
                self.next_check = Some(now + LOOK_EVERY);
                return TrimDecision::Skip;
            }
        } else {
            // Require two stable consecutive samples before the first trim decision.
            self.next_check = Some(now + LOOK_EVERY);
            return TrimDecision::Skip;
        }

        let should_trim = match self.settled_bytes {
            None => true,
            Some(settled) => used >= settled.saturating_add(GROWN_THRESHOLD_BYTES),
        };
        if should_trim {
            self.awaiting_settle_before_bytes = Some(used);
            self.next_check = Some(now + SETTLE_WAIT);
            return TrimDecision::TriggerTrim;
        }

        if self.should_idle_freeze(now, playing) {
            self.next_check = None;
        } else {
            self.next_check = Some(now + LOOK_EVERY);
        }
        TrimDecision::Skip
    }
}

/// Returns `true` when Windows physical RAM load is strictly below `85%`.
/// On query failure, fails closed (`false`) so we never risk forcing pagefile thrashing.
#[cfg(target_os = "windows")]
pub fn is_system_memory_load_safe() -> bool {
    system_memory_load_pct().is_some_and(|pct| pct < MAX_SYSTEM_MEMORY_LOAD_PCT)
}

#[cfg(target_os = "windows")]
fn system_memory_load_pct() -> Option<u32> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    // SAFETY: `MEMORYSTATUSEX` is a plain C struct zero-initialized with exact `dwLength`.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status) != 0 {
            Some(status.dwMemoryLoad)
        } else {
            None
        }
    }
}

/// Queries the process private working set (Windows 10 22H2+) and global memory load.
#[cfg(target_os = "windows")]
pub fn probe_process_memory() -> MemoryProbeResult {
    use windows_sys::Win32::Foundation::{
        GetLastError, ERROR_BAD_LENGTH, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: `PROCESS_MEMORY_COUNTERS_EX2` is zero-initialized with its exact byte size in `cb`.
    let pws = unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let ok = K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            pmc.cb,
        );
        if ok == 0 {
            let err = GetLastError();
            if err == ERROR_BAD_LENGTH
                || err == ERROR_INSUFFICIENT_BUFFER
                || err == ERROR_INVALID_PARAMETER
            {
                return MemoryProbeResult::Unsupported;
            }
            return MemoryProbeResult::Unavailable;
        }
        if pmc.PrivateWorkingSetSize == 0 {
            return MemoryProbeResult::Unsupported;
        }
        pmc.PrivateWorkingSetSize as u64
    };

    let Some(load_pct) = system_memory_load_pct() else {
        return MemoryProbeResult::Unavailable;
    };

    MemoryProbeResult::Ready(TrimProbe {
        private_working_set_bytes: pws,
        system_memory_load_pct: load_pct,
    })
}

/// Advises Windows to release idle working-set pages when physical memory load stays below 85%.
#[cfg(target_os = "windows")]
pub fn execute_working_set_trim() -> bool {
    if !is_system_memory_load_safe() {
        return false;
    }
    use windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    // SAFETY: `GetCurrentProcess()` returns the current process pseudo-handle (no close needed).
    unsafe { SetProcessWorkingSetSizeEx(GetCurrentProcess(), usize::MAX, usize::MAX, 0) != 0 }
}

#[cfg(target_os = "windows")]
const TRIM_STATE_IDLE: u8 = 0;
#[cfg(target_os = "windows")]
const TRIM_STATE_INFLIGHT: u8 = 1;
#[cfg(target_os = "windows")]
const TRIM_STATE_DONE_TRIMMED: u8 = 2;
#[cfg(target_os = "windows")]
const TRIM_STATE_DONE_SKIPPED: u8 = 3;

/// Event-loop driver wrapping [`ActiveTrimController`] with lock-free off-thread dispatch
/// (`AtomicU8` outcome handoff + panic-safe guard), keeping `runner.rs` free of trim plumbing.
#[cfg(target_os = "windows")]
pub struct WinTrimDriver {
    ctrl: ActiveTrimController,
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
    busy_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cancel_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    prev_playing: bool,
}

#[cfg(target_os = "windows")]
impl WinTrimDriver {
    pub fn new(now: Instant) -> Self {
        Self {
            ctrl: ActiveTrimController::new(now),
            state: std::sync::Arc::new(std::sync::atomic::AtomicU8::new(TRIM_STATE_IDLE)),
            busy_flag: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            cancel_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            prev_playing: false,
        }
    }

    pub fn reset(&mut self, now: Instant) {
        self.ctrl = ActiveTrimController::new(now);
        self.cancel_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.busy_flag
            .store(true, std::sync::atomic::Ordering::Release);
        self.prev_playing = false;
    }

    pub fn notify_activity(&mut self, now: Instant) {
        self.ctrl.notify_activity(now);
    }

    pub fn set_hidden_or_occluded(&mut self, hidden: bool, now: Instant) {
        if hidden && !self.ctrl.hidden {
            self.prev_playing = false;
            self.cancel_gen
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            self.busy_flag
                .store(true, std::sync::atomic::Ordering::Release);
        }
        self.ctrl.set_hidden_or_occluded(hidden, now);
    }

    #[inline]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.ctrl.next_deadline()
    }

    pub fn tick(
        &mut self,
        now: Instant,
        occluded: bool,
        playing: bool,
        busy_hint: bool,
        rt: Option<&tokio::runtime::Handle>,
    ) {
        use std::sync::atomic::{AtomicU8, Ordering};
        use std::sync::Arc;

        self.set_hidden_or_occluded(occluded, now);
        self.busy_flag.store(occluded || busy_hint, Ordering::Release);
        if playing && !self.prev_playing {
            self.ctrl.notify_activity(now);
        }
        self.prev_playing = playing;

        match self.state.load(Ordering::Acquire) {
            TRIM_STATE_DONE_TRIMMED => {
                let _ = self.state.compare_exchange(
                    TRIM_STATE_DONE_TRIMMED,
                    TRIM_STATE_IDLE,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            TRIM_STATE_DONE_SKIPPED
                if self
                    .state
                    .compare_exchange(
                        TRIM_STATE_DONE_SKIPPED,
                        TRIM_STATE_IDLE,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok() =>
            {
                self.ctrl.on_trim_skipped(now, playing);
            }
            _ => {}
        }

        if occluded || !self.ctrl.next_deadline().is_some_and(|d| now >= d) {
            return;
        }

        let busy =
            busy_hint || self.state.load(Ordering::Acquire) != TRIM_STATE_IDLE || rt.is_none();
        if busy {
            self.ctrl.defer_while_busy(now);
            return;
        }

        let probe = probe_process_memory();
        if self.ctrl.evaluate(now, probe, false, playing) == TrimDecision::TriggerTrim {
            if let Some(rt) = rt {
                if self
                    .state
                    .compare_exchange(
                        TRIM_STATE_IDLE,
                        TRIM_STATE_INFLIGHT,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok()
                {
                    let trim_state = Arc::clone(&self.state);
                    let worker_busy = Arc::clone(&self.busy_flag);
                    let expected_gen = self.cancel_gen.load(Ordering::Acquire);
                    let worker_gen = Arc::clone(&self.cancel_gen);
                    rt.spawn_blocking(move || {
                        struct TrimStateGuard {
                            state: Arc<AtomicU8>,
                            outcome: u8,
                        }
                        impl Drop for TrimStateGuard {
                            fn drop(&mut self) {
                                self.state.store(self.outcome, Ordering::Release);
                            }
                        }
                        let mut guard = TrimStateGuard {
                            state: trim_state,
                            outcome: TRIM_STATE_DONE_SKIPPED,
                        };
                        if worker_gen.load(Ordering::Acquire) == expected_gen
                            && !worker_busy.load(Ordering::Acquire)
                            && execute_working_set_trim()
                        {
                            guard.outcome = TRIM_STATE_DONE_TRIMMED;
                        }
                    });
                } else {
                    self.ctrl.on_trim_skipped(now, playing);
                }
            } else {
                self.ctrl.on_trim_skipped(now, playing);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn ready(mib: u64, load_pct: u32) -> MemoryProbeResult {
        MemoryProbeResult::Ready(TrimProbe {
            private_working_set_bytes: mib * MIB,
            system_memory_load_pct: load_pct,
        })
    }

    #[test]
    fn unsupported_or_zero_pws_disables_permanently_with_none_deadline() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        assert_eq!(ctrl.next_deadline(), Some(t0 + START_DELAY));

        let t1 = t0 + START_DELAY;
        assert_eq!(
            ctrl.evaluate(t1, MemoryProbeResult::Unsupported, false, true),
            TrimDecision::DisablePermanently
        );
        assert_eq!(ctrl.next_deadline(), None);
        ctrl.notify_activity(t1 + Duration::from_secs(10));
        assert_eq!(ctrl.next_deadline(), None);

        let mut ctrl2 = ActiveTrimController::new(t0);
        assert_eq!(
            ctrl2.evaluate(t1, ready(0, 40), false, true),
            TrimDecision::DisablePermanently
        );
        assert_eq!(ctrl2.next_deadline(), None);
    }

    #[test]
    fn unavailable_probe_advances_deadline_preventing_spin() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        assert_eq!(
            ctrl.evaluate(t1, MemoryProbeResult::Unavailable, false, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t1 + LOOK_EVERY));
    }

    #[test]
    fn skips_when_system_load_at_or_above_85_percent() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        assert_eq!(
            ctrl.evaluate(t1, ready(80, 50), false, true),
            TrimDecision::Skip
        );
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(80, 85), false, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t2 + LOOK_EVERY));
    }

    #[test]
    fn skips_when_busy_animating_crossfading_or_inflight() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        assert_eq!(
            ctrl.evaluate(t1, ready(80, 40), false, true),
            TrimDecision::Skip
        );
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(80, 40), true, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t2 + LOOK_EVERY));
    }

    #[test]
    fn skips_when_rss_moving_faster_than_2_mib() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        assert_eq!(
            ctrl.evaluate(t1, ready(60, 40), false, true),
            TrimDecision::Skip
        );
        let t2 = t1 + LOOK_EVERY;
        // +5 MiB delta > 2 MiB moving threshold -> skip
        assert_eq!(
            ctrl.evaluate(t2, ready(65, 40), false, true),
            TrimDecision::Skip
        );
        let t3 = t2 + LOOK_EVERY;
        // Stable within <= 2 MiB -> now triggers
        assert_eq!(
            ctrl.evaluate(t3, ready(66, 40), false, true),
            TrimDecision::TriggerTrim
        );
        assert_eq!(ctrl.next_deadline(), Some(t3 + SETTLE_WAIT));
    }

    #[test]
    fn triggers_after_start_delay_and_on_6_mib_growth() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        // First sample establishes stability baseline; second stable sample triggers initial trim
        assert_eq!(
            ctrl.evaluate(t1, ready(84, 45), false, true),
            TrimDecision::Skip
        );
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(85, 45), false, true),
            TrimDecision::TriggerTrim
        );
        // After SETTLE_WAIT, RAM dropped to 30 MiB -> settled = 30 MiB
        let t3 = t2 + SETTLE_WAIT;
        assert_eq!(
            ctrl.evaluate(t3, ready(30, 45), false, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t3 + LOOK_EVERY));

        // +4 MiB (< 6 MiB) -> skip
        let t4 = t3 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t4, ready(34, 45), false, true),
            TrimDecision::Skip
        );
        // +5 MiB (< 6 MiB) -> skip
        let t5 = t4 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t5, ready(35, 45), false, true),
            TrimDecision::Skip
        );
        // +6 MiB (>= 6 MiB, delta from 35 is 1 MiB <= 2 MiB) -> trigger
        let t6 = t5 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t6, ready(36, 45), false, true),
            TrimDecision::TriggerTrim
        );
    }

    #[test]
    fn doubles_backoff_on_rebound_and_resets_on_effective_trim() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        let _ = ctrl.evaluate(t1, ready(70, 40), false, true);
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(70, 40), false, true),
            TrimDecision::TriggerTrim
        );

        // Rebound: 68 + 3 = 71 > 70 -> backoff doubles 30s -> 60s
        let t3 = t2 + SETTLE_WAIT;
        assert_eq!(
            ctrl.evaluate(t3, ready(68, 40), false, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t3 + Duration::from_secs(60)));

        // Trigger again after backoff -> rebounds again -> 60s -> 120s
        let t4 = t3 + Duration::from_secs(60);
        assert_eq!(
            ctrl.evaluate(t4, ready(69, 40), false, true),
            TrimDecision::TriggerTrim
        );
        let t5 = t4 + SETTLE_WAIT;
        assert_eq!(
            ctrl.evaluate(t5, ready(68, 40), false, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t5 + Duration::from_secs(120)));

        // Effective trim -> resets backoff back to 30s and clears awaiting_settle
        let t6 = t5 + Duration::from_secs(120);
        assert_eq!(
            ctrl.evaluate(t6, ready(68, 40), false, true),
            TrimDecision::TriggerTrim
        );
        let t7 = t6 + SETTLE_WAIT;
        assert_eq!(
            ctrl.evaluate(t7, ready(32, 40), false, true),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), Some(t7 + LOOK_EVERY));
        assert_eq!(ctrl.backoff, BACKOFF_MIN);
        assert_eq!(ctrl.settled_bytes, Some(32 * MIB));
    }

    #[test]
    fn freezes_at_zero_hz_when_settled_and_idle_then_wakes_on_activity() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        let _ = ctrl.evaluate(t1, ready(70, 40), false, false);
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(70, 40), false, false),
            TrimDecision::TriggerTrim
        );
        // After SETTLE_WAIT (>= 30s since last_activity_at at t0) and !playing -> freezes to 0 Hz immediately.
        let t3 = t2 + SETTLE_WAIT;
        assert_eq!(
            ctrl.evaluate(t3, ready(28, 40), false, false),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), None);

        // Activity wakes polling cleanly
        let t5 = t3 + Duration::from_secs(120);
        ctrl.notify_activity(t5);
        assert_eq!(ctrl.next_deadline(), Some(t5 + LOOK_EVERY));
    }

    #[test]
    fn freezes_when_idle_and_paused_even_above_85_pct_or_after_rebound() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t_idle = t0 + IDLE_FREEZE_AFTER + Duration::from_secs(5);
        assert_eq!(
            ctrl.evaluate(t_idle, ready(80, 90), false, false),
            TrimDecision::Skip
        );
        assert_eq!(ctrl.next_deadline(), None);

        let mut ctrl2 = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        let _ = ctrl2.evaluate(t1, ready(70, 40), false, false);
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl2.evaluate(t2, ready(70, 40), false, false),
            TrimDecision::TriggerTrim
        );
        // Rebound while paused & inactive >= 30s -> freezes cleanly to 0 Hz after bookkeeping.
        let t3 = t2 + SETTLE_WAIT;
        assert_eq!(
            ctrl2.evaluate(t3, ready(69, 40), false, false),
            TrimDecision::Skip
        );
        assert_eq!(ctrl2.next_deadline(), None);
        assert_eq!(ctrl2.backoff, Duration::from_secs(60));
    }

    #[test]
    fn pauses_while_hidden_and_resumes_cleanly() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + Duration::from_secs(5);
        ctrl.set_hidden_or_occluded(true, t1);
        assert_eq!(ctrl.next_deadline(), None);
        ctrl.notify_activity(t1 + Duration::from_secs(1));
        assert_eq!(ctrl.next_deadline(), None);

        let t2 = t1 + Duration::from_secs(60);
        ctrl.set_hidden_or_occluded(false, t2);
        assert_eq!(ctrl.next_deadline(), Some(t2 + LOOK_EVERY));
    }

    #[test]
    fn on_trim_skipped_clears_settle_without_rebound_backoff_and_respects_idle_freeze() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        let _ = ctrl.evaluate(t1, ready(70, 40), false, true);
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(70, 40), false, true),
            TrimDecision::TriggerTrim
        );
        assert!(ctrl.awaiting_settle_before_bytes.is_some());

        // Load-gated skip during active playback cancels settle and keeps BACKOFF_MIN (not 60s).
        let t3 = t2 + Duration::from_secs(1);
        ctrl.on_trim_skipped(t3, true);
        assert!(ctrl.awaiting_settle_before_bytes.is_none());
        assert_eq!(ctrl.backoff, BACKOFF_MIN);
        assert_eq!(ctrl.next_deadline(), Some(t3 + BACKOFF_MIN));

        // Duplicate/stale on_trim_skipped when no settle is pending is a no-op.
        ctrl.on_trim_skipped(t3 + Duration::from_secs(5), true);
        assert_eq!(ctrl.next_deadline(), Some(t3 + BACKOFF_MIN));

        // Trigger again while paused & past IDLE_FREEZE_AFTER: skip freezes cleanly at 0 Hz.
        let mut ctrl_idle = ActiveTrimController::new(t0);
        let _ = ctrl_idle.evaluate(t1, ready(70, 40), false, false);
        assert_eq!(
            ctrl_idle.evaluate(t2, ready(70, 40), false, false),
            TrimDecision::TriggerTrim
        );
        let t_idle = t0 + IDLE_FREEZE_AFTER + Duration::from_secs(5);
        ctrl_idle.on_trim_skipped(t_idle, false);
        assert!(ctrl_idle.awaiting_settle_before_bytes.is_none());
        assert_eq!(ctrl_idle.backoff, BACKOFF_MIN);
        assert_eq!(ctrl_idle.next_deadline(), None);
    }

    #[test]
    fn settle_completes_and_freezes_idle_even_if_system_load_reaches_85_pct() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        let _ = ctrl.evaluate(t1, ready(70, 40), false, false);
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(70, 40), false, false),
            TrimDecision::TriggerTrim
        );
        // Host RAM jumps to 90% during SETTLE_WAIT while paused & idle >= 30s:
        // settle bookkeeping still finishes cleanly and freezes at 0 Hz (no 5s infinite wake loop).
        let t3 = t2 + SETTLE_WAIT;
        assert_eq!(
            ctrl.evaluate(t3, ready(30, 90), false, false),
            TrimDecision::Skip
        );
        assert!(ctrl.awaiting_settle_before_bytes.is_none());
        assert_eq!(ctrl.settled_bytes, Some(30 * MIB));
        assert_eq!(ctrl.next_deadline(), None);
    }

    #[test]
    fn defer_while_busy_advances_deadline_without_losing_settle_state() {
        let t0 = Instant::now();
        let mut ctrl = ActiveTrimController::new(t0);
        let t1 = t0 + START_DELAY;
        let _ = ctrl.evaluate(t1, ready(70, 40), false, true);
        let t2 = t1 + LOOK_EVERY;
        assert_eq!(
            ctrl.evaluate(t2, ready(70, 40), false, true),
            TrimDecision::TriggerTrim
        );
        let t3 = t2 + SETTLE_WAIT;
        ctrl.defer_while_busy(t3);
        assert!(ctrl.awaiting_settle_before_bytes.is_some());
        assert_eq!(ctrl.next_deadline(), Some(t3 + LOOK_EVERY));
    }
}
