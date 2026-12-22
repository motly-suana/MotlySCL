// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-allocation per-provider circuit breaker for lyrics lookups.
//!
//! Prevents dead mirrors or rate-limited upstreams from slowing down every track
//! switch: after 3 consecutive transient failures (`429`, `5xx`, timeout, network/TLS),
//! a provider enters `Open` for 5 minutes (or a clamped `Retry-After` interval), then
//! allows a single `HalfOpen` probe to recover automatically.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const BREAKER_FAILURE_THRESHOLD: u32 = 3;
const BREAKER_COOLDOWN: Duration = Duration::from_secs(5 * 60);
const MIN_RETRY_AFTER: Duration = Duration::from_secs(30);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum LyricsProviderId {
    Lrclib = 0,
    LyricsPlus = 1,
    NetEase = 2,
    Lyrist = 3,
    LyricsOvh = 4,
}

const PROVIDER_COUNT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug, Clone, Copy)]
struct ProviderBreaker {
    consecutive_failures: u32,
    state: CircuitState,
    opened_at: Option<Instant>,
    cooldown: Duration,
    probe_in_flight: bool,
}

impl Default for ProviderBreaker {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderBreaker {
    const fn new() -> Self {
        Self {
            consecutive_failures: 0,
            state: CircuitState::Closed,
            opened_at: None,
            cooldown: BREAKER_COOLDOWN,
            probe_in_flight: false,
        }
    }

    fn can_attempt(&mut self, now: Instant) -> bool {
        match self.state {
            CircuitState::Closed => true,
            CircuitState::Open => {
                if self
                    .opened_at
                    .is_some_and(|opened| now.saturating_duration_since(opened) >= self.cooldown)
                {
                    self.state = CircuitState::HalfOpen;
                    self.probe_in_flight = true;
                    true
                } else {
                    false
                }
            }
            CircuitState::HalfOpen => {
                if self.probe_in_flight {
                    false
                } else {
                    self.probe_in_flight = true;
                    true
                }
            }
        }
    }

    fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.state = CircuitState::Closed;
        self.opened_at = None;
        self.cooldown = BREAKER_COOLDOWN;
        self.probe_in_flight = false;
    }

    /// Releases a `HalfOpen` probe without tripping the breaker (e.g. clean `404 Not Found`
    /// or canceled lookup where the upstream itself is healthy).
    fn record_neutral(&mut self) {
        self.probe_in_flight = false;
        if self.state == CircuitState::HalfOpen {
            self.state = CircuitState::Closed;
            self.consecutive_failures = 0;
            self.opened_at = None;
            self.cooldown = BREAKER_COOLDOWN;
        }
    }

    fn record_transient_failure(&mut self, now: Instant, retry_after: Option<Duration>) {
        self.probe_in_flight = false;
        let custom_cooldown = retry_after
            .map(|d| d.clamp(MIN_RETRY_AFTER, MAX_RETRY_AFTER))
            .unwrap_or(BREAKER_COOLDOWN);

        if self.state == CircuitState::Open {
            // Never shorten an active Open cooldown on late failures from already-in-flight
            // hedged requests; only extend if the new backoff pushes the deadline further out.
            let new_deadline = now + custom_cooldown;
            let cur_deadline = self.opened_at.map(|o| o + self.cooldown);
            if cur_deadline.is_none_or(|cur| new_deadline > cur) {
                self.opened_at = Some(now);
                self.cooldown = custom_cooldown;
            }
            return;
        }

        if self.state == CircuitState::HalfOpen {
            self.state = CircuitState::Open;
            self.opened_at = Some(now);
            self.cooldown = custom_cooldown;
            self.consecutive_failures = BREAKER_FAILURE_THRESHOLD;
            return;
        }

        // Explicit `429 Retry-After` opens immediately so we politely honor upstream limits.
        if retry_after.is_some() {
            self.consecutive_failures = BREAKER_FAILURE_THRESHOLD;
            self.state = CircuitState::Open;
            self.opened_at = Some(now);
            self.cooldown = custom_cooldown;
            return;
        }

        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if self.consecutive_failures >= BREAKER_FAILURE_THRESHOLD {
            self.state = CircuitState::Open;
            self.opened_at = Some(now);
            self.cooldown = custom_cooldown;
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> CircuitState {
        self.state
    }
}

static BREAKERS: OnceLock<Mutex<[ProviderBreaker; PROVIDER_COUNT]>> = OnceLock::new();

fn breakers_lock() -> &'static Mutex<[ProviderBreaker; PROVIDER_COUNT]> {
    BREAKERS.get_or_init(|| Mutex::new([ProviderBreaker::new(); PROVIDER_COUNT]))
}

pub fn can_attempt(id: LyricsProviderId) -> bool {
    let mut guard = breakers_lock().lock().unwrap_or_else(|e| e.into_inner());
    guard[id as usize].can_attempt(Instant::now())
}

pub fn record_success(id: LyricsProviderId) {
    let mut guard = breakers_lock().lock().unwrap_or_else(|e| e.into_inner());
    guard[id as usize].record_success();
}

pub fn record_neutral(id: LyricsProviderId) {
    let mut guard = breakers_lock().lock().unwrap_or_else(|e| e.into_inner());
    guard[id as usize].record_neutral();
}

pub fn record_transient_failure(id: LyricsProviderId, retry_after: Option<Duration>) {
    let mut guard = breakers_lock().lock().unwrap_or_else(|e| e.into_inner());
    guard[id as usize].record_transient_failure(Instant::now(), retry_after);
}

/// Resets a single provider's breaker (e.g. when user updates the custom LyricsPlus mirror URL).
pub fn reset_provider(id: LyricsProviderId) {
    let mut guard = breakers_lock().lock().unwrap_or_else(|e| e.into_inner());
    guard[id as usize] = ProviderBreaker::new();
}

/// Resets all provider circuit breakers (used on manual Retry or Factory Reset).
pub fn reset_circuit_breakers() {
    let mut guard = breakers_lock().lock().unwrap_or_else(|e| e.into_inner());
    *guard = [ProviderBreaker::new(); PROVIDER_COUNT];
}

/// Parses an integer delta-seconds `Retry-After` HTTP header value; non-numeric HTTP-date
/// values return `None` and safely fall back to the default 5-minute breaker cooldown.
pub fn parse_retry_after(resp: &reqwest::Response) -> Option<Duration> {
    let val = resp.headers().get(reqwest::header::RETRY_AFTER)?;
    let secs = val.to_str().ok()?.trim().parse::<u64>().ok()?;
    Some(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaker_opens_after_three_failures_and_recovers_after_cooldown() {
        let mut b = ProviderBreaker::new();
        let t0 = Instant::now();
        assert!(b.can_attempt(t0));
        b.record_transient_failure(t0, None);
        assert_eq!(b.state(), CircuitState::Closed);
        b.record_transient_failure(t0 + Duration::from_secs(1), None);
        assert_eq!(b.state(), CircuitState::Closed);
        b.record_transient_failure(t0 + Duration::from_secs(2), None);
        assert_eq!(b.state(), CircuitState::Open);

        // Blocked during cooldown
        assert!(!b.can_attempt(t0 + Duration::from_secs(60)));

        // Single HalfOpen probe allowed once cooldown expires
        let t_after = t0 + BREAKER_COOLDOWN + Duration::from_secs(3);
        assert!(b.can_attempt(t_after));
        assert_eq!(b.state(), CircuitState::HalfOpen);
        assert!(!b.can_attempt(t_after + Duration::from_secs(1)));

        // Success closes the circuit again
        b.record_success();
        assert_eq!(b.state(), CircuitState::Closed);
        assert!(b.can_attempt(t_after + Duration::from_secs(2)));
    }

    #[test]
    fn breaker_honors_retry_after_immediately_and_reopens_on_failed_probe() {
        let mut b = ProviderBreaker::new();
        let t0 = Instant::now();
        b.record_transient_failure(t0, Some(Duration::from_secs(45)));
        assert_eq!(b.state(), CircuitState::Open);
        assert!(!b.can_attempt(t0 + Duration::from_secs(30)));
        assert!(b.can_attempt(t0 + Duration::from_secs(46)));
        assert_eq!(b.state(), CircuitState::HalfOpen);

        b.record_transient_failure(t0 + Duration::from_secs(47), None);
        assert_eq!(b.state(), CircuitState::Open);
    }

    #[test]
    fn late_failure_never_shortens_active_open_cooldown() {
        let mut b = ProviderBreaker::new();
        let t0 = Instant::now();
        // Server requests 15-minute Retry-After backoff
        b.record_transient_failure(t0, Some(Duration::from_secs(900)));
        assert_eq!(b.state(), CircuitState::Open);

        // Late hedged network timeout (default 5-min cooldown) arrives 2s later: must NOT shorten!
        b.record_transient_failure(t0 + Duration::from_secs(2), None);
        assert!(!b.can_attempt(t0 + Duration::from_secs(400)));
        assert!(b.can_attempt(t0 + Duration::from_secs(901)));
    }
}
