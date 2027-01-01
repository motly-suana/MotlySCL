// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Sample-accurate Dual-Deck Audio Bus (`DjDeckBusSource` + `DeckBusHandle`) feeding a
//! single Post-Mix Master Bus (`EqSource -> MasterFxSource`) on `rodio::Mixer`.
//!
//! Real-time audio callback invariants:
//! - Uses bounded `std::sync::mpsc::sync_channel` (`try_recv` / `try_send`) — zero new crates,
//!   zero blocking locks, zero heap allocations, and zero `free()` calls inside `Iterator::next()`.
//! - Both decks are guaranteed `2ch` stereo at `output_sample_rate` before entering
//!   `PerDeckDjStrip` and the sample-accurate summer (`1ch` mono is expanded `(s, s)` inline;
//!   `>2ch` is downmixed before `SincResamplerSource`).
//! - `EchoOutBuffer` (`<= 40 KiB`) is strictly pre-allocated off-RT and sent in via `DeckCmd`,
//!   frozen cleanly on `Pause`, flushed immediately on `Stop`/`Seek`/`Manual Next`, and
//!   returned via `reclaim_tx` for off-RT deallocation.

use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{Player, Source};

use crate::audio::dj_mix::model::TransitionAutomationLut;
use crate::audio::dj_mix::strip::{DeckStripControl, EchoOutBuffer, PerDeckDjStrip};
use crate::audio::fx_chain::{MasterFxHandles, PlayerGainControl};
use crate::audio::transition::glide_speed_ratio;

const CMD_CHANNEL_CAP: usize = 64;
const EVENT_CHANNEL_CAP: usize = 32;
const RECLAIM_CHANNEL_CAP: usize = 64;
const PENDING_RECLAIM_CAP: usize = 16;
const NUDGE_UPDATE_BLOCK_FRAMES: u64 = 64;

/// Boxed audio source normalized to `output_sample_rate` with `1ch` (mono) or `2ch` (stereo).
pub type DeckAudioSource = Box<dyn Source<Item = f32> + Send>;

struct DeckSlot {
    deck_id: u64,
    source: DeckAudioSource,
    channels: u16,
    static_gain: f32,
    frames_played: u64,
}

impl DeckSlot {
    fn new(deck_id: u64, source: DeckAudioSource, static_gain: f32) -> Self {
        let channels = source.channels().get().clamp(1, 2);
        Self {
            deck_id,
            source,
            channels,
            static_gain: if static_gain.is_finite() {
                static_gain.clamp(0.5, 2.0)
            } else {
                1.0
            },
            frames_played: 0,
        }
    }

    /// Pulls one guaranteed stereo frame `(l, r)` from this deck, expanding mono `(s, s)` inline.
    #[inline]
    fn next_stereo_frame(&mut self) -> Option<(f32, f32)> {
        let frame = if self.channels == 1 {
            let s = self.source.next()?;
            (s, s)
        } else {
            let l = self.source.next()?;
            let r = self.source.next().unwrap_or(0.0);
            (l, r)
        };
        self.frames_played = self.frames_played.saturating_add(1);
        Some(frame)
    }
}

/// Pre-warmed incoming deck waiting for exact `trigger_at_out_frame` inside `DjDeckBusSource`.
///
/// `source` and `lut` are stored as `Option` so `launch_armed_transition` can move them out
/// and retire the emptied `Box<ArmedIncomingDeck>` through `reclaim_tx` (zero RT `free()`).
pub struct ArmedIncomingDeck {
    pub arm_id: u64,
    pub deck_id: u64,
    pub cancel_epoch: u64,
    pub source: Option<DeckAudioSource>,
    pub trigger_at_out_frame: u64,
    pub fade_frames: u64,
    pub lut: Option<Box<TransitionAutomationLut>>,
    pub echo_buf: Option<Box<EchoOutBuffer>>,
    pub in_nudge: Option<Arc<AtomicU32>>,
    pub initial_in_nudge: f32,
}

/// Commands delivered lock-free from control/UI threads to the RT `DjDeckBusSource`.
pub enum DeckCmd {
    /// Immediately installs a new primary deck, flushing any outgoing/armed decks and echo tails.
    /// Pause state lives strictly in `SharedBusState::paused` (written only by control threads)
    /// so RT command application can never overwrite a concurrent `pause()`/`play()`.
    LoadPrimary {
        deck_id: u64,
        source: DeckAudioSource,
        static_gain: f32,
    },
    /// Arms a pre-warmed Deck B to launch sample-accurately at `trigger_at_out_frame`.
    ArmIncoming(Box<ArmedIncomingDeck>),
    /// Cancels any armed incoming deck and flushes any outgoing deck + echo tail immediately.
    /// If `cancel_epoch` is `Some(epoch)`, acts as a global transition cancel (bumping RT's
    /// `last_cancel_epoch`, clearing any armed deck, restoring `expected_primary_deck_id` if
    /// promoted, flushing outgoing/echo, and retiring an unmatched primary only if it matches
    /// `target_armed_deck_id`). If `cancel_epoch` is `None` (targeted reschedule/recovery for a
    /// specific `target_armed_deck_id = Some(b_id)`), bumps `cancel_epoch` on `SharedBusState`
    /// (rejecting any late unpolled pre-cancel `ArmIncoming`), while on RT touching ONLY `b_id`
    /// — leaving an already-latched different `self.armed`, active outgoing tail, or unrelated
    /// primary intact.
    CancelTransition {
        expected_primary_deck_id: Option<u64>,
        target_armed_deck_id: Option<u64>,
        cancel_epoch: Option<u64>,
    },
    /// Updates the live transition automation LUT (and optional fade duration) in place.
    UpdateLiveLut {
        lut: Box<TransitionAutomationLut>,
        fade_frames: Option<u64>,
    },
    /// Stops playback and flushes all decks & echo tails (only if `expected_deck_id` matches when `Some`).
    ClearAll { expected_deck_id: Option<u64> },
}

/// Events emitted lock-free from the RT audio callback to `audio-watcher` / `transition_ctrl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckEvent {
    /// Sample-accurate handoff occurred: Deck B is now Primary (frame 0) and Deck A is Outgoing.
    TransitionStarted { arm_id: u64, deck_id: u64 },
    /// Outgoing deck fade and any Echo-Out tail have completely finished and been reclaimed.
    OutgoingFinished { arm_id: u64 },
}

/// Heavy objects transferred off the real-time audio thread so `free()` never runs in `next()`.
/// Inner fields exist solely to retain ownership until dropped off-RT in `drain_reclaimed()`.
#[allow(dead_code)]
pub enum DeckReclaimItem {
    Source(DeckAudioSource),
    Echo(Box<EchoOutBuffer>),
    Lut(Box<TransitionAutomationLut>),
    Armed(Box<ArmedIncomingDeck>),
}

struct ActiveTransition {
    arm_id: u64,
    fade_frames: u64,
    xfade_frame: u64,
    lut: Box<TransitionAutomationLut>,
    in_nudge: Option<Arc<std::sync::atomic::AtomicU32>>,
    initial_in_nudge: f32,
}

struct SharedBusState {
    sample_rate: u32,
    paused: AtomicBool,
    shutdown: AtomicBool,
    primary_deck_id: AtomicU64,
    primary_frames: AtomicU64,
    primary_eof: AtomicBool,
    primary_static_gain_bits: AtomicU32,
    has_outgoing_or_tail: AtomicBool,
    has_armed: AtomicBool,
    /// Monotonic cancellation epoch bumped on every `cancel_transition` / targeted cancel
    /// so a stale `ArmIncoming` racing after cancellation is deterministically rejected.
    cancel_epoch: AtomicU64,
    /// Highest epoch published specifically by global `cancel_transition()` (never bumped by
    /// `cancel_transition_targeted_no_drain`). Lets RT evict an armed deck even if `cmd_tx`
    /// is full without falsely discarding a valid armed deck on a targeted stale-deck cancel.
    global_cancel_epoch: AtomicU64,
    /// Latched `true` by the RT audio callback the instant an armed deck promotes to primary
    /// until `AudioEngine::on_deck_transition_started` swaps `self.player`, preventing a
    /// racing watcher tick from observing `primary_deck_id != old_deck_id` as spurious EOF.
    /// `pending_transition_arm_id` / `pending_transition_deck_id` mirror the promoted deck so
    /// `drain_events()` can synthesize `TransitionStarted` even if `event_tx` overflowed.
    pending_transition_commit: AtomicBool,
    pending_transition_arm_id: AtomicU64,
    pending_transition_deck_id: AtomicU64,
    /// Single-writer (RT) seqlock counter for `(pending_transition_arm_id, pending_transition_deck_id)`:
    /// odd while RT is publishing a new transition, even when quiescent. Prevents torn reads in `drain_events()`.
    pending_transition_seq: AtomicU64,
    /// Number of state-mutating deck commands (`LoadPrimary`, `CancelTransition`, `ClearAll`)
    /// currently queued in `cmd_rx` awaiting RT application. Incremented before `try_send`,
    /// decremented on send error or in RT strictly AFTER applying the state transition, so
    /// `is_primary_empty()` never fires spurious EOF during out-of-order concurrent enqueues.
    in_flight_cmds: AtomicU64,
    /// Fast-path doorbell set (`Release`) whenever a command is pushed into `cmd_tx` so the
    /// RT audio callback avoids polling `mpsc::Receiver::try_recv` 48,000 times/sec during
    /// steady-state playback.
    has_pending_cmd: AtomicBool,
    next_deck_id: AtomicU64,
    next_arm_id: AtomicU64,
}

impl SharedBusState {
    fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8_000),
            paused: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            primary_deck_id: AtomicU64::new(0),
            primary_frames: AtomicU64::new(0),
            primary_eof: AtomicBool::new(true),
            primary_static_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            has_outgoing_or_tail: AtomicBool::new(false),
            has_armed: AtomicBool::new(false),
            cancel_epoch: AtomicU64::new(0),
            global_cancel_epoch: AtomicU64::new(0),
            pending_transition_commit: AtomicBool::new(false),
            pending_transition_arm_id: AtomicU64::new(0),
            pending_transition_deck_id: AtomicU64::new(0),
            pending_transition_seq: AtomicU64::new(0),
            in_flight_cmds: AtomicU64::new(0),
            has_pending_cmd: AtomicBool::new(false),
            next_deck_id: AtomicU64::new(1),
            next_arm_id: AtomicU64::new(1),
        }
    }

    /// Clears `pending_transition_commit` strictly BEFORE zeroing the mirrored IDs so any
    /// concurrent `drain_events()` seqlock reader observing `still_pending == true` can never
    /// observe half-zeroed IDs.
    #[inline]
    fn clear_pending_transition(&self) {
        self.pending_transition_commit
            .store(false, Ordering::Release);
        self.pending_transition_arm_id.store(0, Ordering::Release);
        self.pending_transition_deck_id.store(0, Ordering::Release);
    }
}

/// Control handle shared across `AudioEngine` & `ManagedPlayer` for a live `DjDeckBusSource`.
#[derive(Clone)]
pub struct DeckBusHandle {
    state: Arc<SharedBusState>,
    cmd_tx: SyncSender<DeckCmd>,
    event_rx: Arc<Mutex<Receiver<DeckEvent>>>,
    reclaim_rx: Arc<Mutex<Receiver<DeckReclaimItem>>>,
    master_gain: Arc<PlayerGainControl>,
    fx: MasterFxHandles,
    /// Keeps the underlying persistent `rodio::Player` alive on `rodio::Mixer`.
    host_player: Arc<Mutex<Option<Player>>>,
}

impl DeckBusHandle {
    /// Creates a connected `(DjDeckBusSource, DeckBusHandle)` pair using bounded stdlib `sync_channel`s.
    pub fn create(
        sample_rate: u32,
        master_gain: Arc<PlayerGainControl>,
        fx: MasterFxHandles,
    ) -> (DjDeckBusSource, Self) {
        let sr = sample_rate.max(8_000);
        let (cmd_tx, cmd_rx) = mpsc::sync_channel(CMD_CHANNEL_CAP);
        let (event_tx, event_rx) = mpsc::sync_channel(EVENT_CHANNEL_CAP);
        let (reclaim_tx, reclaim_rx) = mpsc::sync_channel(RECLAIM_CHANNEL_CAP);
        let state = Arc::new(SharedBusState::new(sr));

        let source = DjDeckBusSource {
            state: Arc::clone(&state),
            cmd_rx,
            event_tx,
            reclaim_tx,
            pending_reclaim: Vec::with_capacity(PENDING_RECLAIM_CAP),
            fx: fx.clone(),
            primary: None,
            outgoing: None,
            armed: None,
            transition: None,
            primary_strip: PerDeckDjStrip::new(sr, 1.0),
            outgoing_strip: PerDeckDjStrip::new(sr, 1.0),
            pending_right: None,
            block_counter: 0,
            last_cancel_epoch: 0,
        };

        let handle = Self {
            state,
            cmd_tx,
            event_rx: Arc::new(Mutex::new(event_rx)),
            reclaim_rx: Arc::new(Mutex::new(reclaim_rx)),
            master_gain,
            fx,
            host_player: Arc::new(Mutex::new(None)),
        };

        (source, handle)
    }

    pub fn attach_host_player(&self, player: Player) {
        if let Ok(mut guard) = self.host_player.lock() {
            *guard = Some(player);
        }
    }

    pub fn alloc_deck_id(&self) -> u64 {
        self.state.next_deck_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn alloc_arm_id(&self) -> u64 {
        self.state.next_arm_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn sample_rate(&self) -> u32 {
        self.state.sample_rate
    }

    pub fn master_gain(&self) -> &Arc<PlayerGainControl> {
        &self.master_gain
    }

    pub fn set_master_gain(&self, gain: f32) {
        self.master_gain.set_gain(gain);
    }

    pub fn set_paused(&self, paused: bool) {
        self.state.paused.store(paused, Ordering::Release);
        self.fx.set_bus_paused(paused);
    }

    pub fn resume_with_fade(&self) {
        self.master_gain.trigger_resume_fade();
        self.state.paused.store(false, Ordering::Release);
        self.fx.set_bus_paused(false);
    }

    pub fn is_paused(&self) -> bool {
        self.state.paused.load(Ordering::Acquire)
    }

    pub fn current_cancel_epoch(&self) -> u64 {
        self.state.cancel_epoch.load(Ordering::Acquire)
    }

    pub fn primary_static_gain(&self) -> f32 {
        let g = f32::from_bits(self.state.primary_static_gain_bits.load(Ordering::Acquire));
        if g.is_finite() && g > 0.01 {
            g.clamp(0.5, 2.0)
        } else {
            1.0
        }
    }

    /// Used by Edit DJ Mix Live Preview (PR 2) and unit tests.
    #[allow(dead_code)]
    pub fn current_primary_id(&self) -> u64 {
        self.state.primary_deck_id.load(Ordering::Acquire)
    }

    pub fn primary_frames(&self) -> u64 {
        self.state.primary_frames.load(Ordering::Acquire)
    }

    pub fn primary_pos(&self, deck_id: u64) -> Duration {
        if self.state.primary_deck_id.load(Ordering::Acquire) != deck_id {
            return Duration::ZERO;
        }
        let frames = self.state.primary_frames.load(Ordering::Acquire);
        Duration::from_secs_f64(frames as f64 / f64::from(self.state.sample_rate))
    }

    pub fn is_primary_empty(&self, deck_id: u64) -> bool {
        if self.state.pending_transition_commit.load(Ordering::Acquire) {
            return false;
        }
        if self.state.in_flight_cmds.load(Ordering::Acquire) > 0 {
            return false;
        }
        if self.state.primary_deck_id.load(Ordering::Acquire) != deck_id {
            // RT thread sets `pending_transition_commit = true` BEFORE storing the new
            // `primary_deck_id`, so re-checking both guards prevents false EOF during promotion
            // or concurrent `LoadPrimary`/`CancelTransition` enqueue.
            if self.state.pending_transition_commit.load(Ordering::Acquire)
                || self.state.in_flight_cmds.load(Ordering::Acquire) > 0
            {
                return false;
            }
            return true;
        }
        self.state.primary_eof.load(Ordering::Acquire)
    }

    pub fn clear_pending_transition_commit(&self) {
        self.state.clear_pending_transition();
    }

    pub fn has_outgoing_or_tail(&self) -> bool {
        self.state.has_outgoing_or_tail.load(Ordering::Acquire)
    }

    pub fn has_armed(&self) -> bool {
        self.state.has_armed.load(Ordering::Acquire)
    }

    /// Enqueues a new primary deck without acquiring reclaim locks or dropping reclaimed
    /// objects inside caller locks (callers invoke [`DeckBusHandle::drain_reclaimed`] after
    /// releasing locks).
    pub fn load_primary(
        &self,
        deck_id: u64,
        source: DeckAudioSource,
        start_paused: bool,
        static_gain: f32,
    ) -> Result<(), DeckAudioSource> {
        // When `start_paused = true`, pause BEFORE enqueueing so frame 0 can never leak.
        // When `start_paused = false`, keep any prior pause intact until AFTER `LoadPrimary`
        // + `has_pending_cmd` are published so RT applies `LoadPrimary` before unpausing
        // (preventing a 1-frame leak from an old paused deck).
        let prev_paused = start_paused.then(|| {
            let prev = self.state.paused.swap(true, Ordering::AcqRel);
            self.fx.set_bus_paused(true);
            prev
        });
        self.state.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
        match self.cmd_tx.try_send(DeckCmd::LoadPrimary {
            deck_id,
            source,
            static_gain,
        }) {
            Ok(()) => {
                self.state.has_pending_cmd.store(true, Ordering::Release);
                if !start_paused {
                    self.state.paused.store(false, Ordering::Release);
                    self.fx.set_bus_paused(false);
                }
                Ok(())
            }
            Err(mpsc::TrySendError::Full(DeckCmd::LoadPrimary { source, .. }))
            | Err(mpsc::TrySendError::Disconnected(DeckCmd::LoadPrimary { source, .. })) => {
                self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                if let Some(prev) = prev_paused {
                    self.state.paused.store(prev, Ordering::Release);
                    self.fx.set_bus_paused(prev);
                }
                Err(source)
            }
            Err(_) => unreachable!(),
        }
    }

    pub fn arm_incoming(
        &self,
        armed: Box<ArmedIncomingDeck>,
    ) -> Result<(), Box<ArmedIncomingDeck>> {
        self.drain_reclaimed();
        if armed.cancel_epoch < self.state.cancel_epoch.load(Ordering::Acquire) {
            return Err(armed);
        }
        match self.cmd_tx.try_send(DeckCmd::ArmIncoming(armed)) {
            Ok(()) => {
                self.state.has_pending_cmd.store(true, Ordering::Release);
                Ok(())
            }
            Err(mpsc::TrySendError::Full(DeckCmd::ArmIncoming(a)))
            | Err(mpsc::TrySendError::Disconnected(DeckCmd::ArmIncoming(a))) => Err(a),
            Err(_) => unreachable!(),
        }
    }

    pub fn cancel_transition(
        &self,
        expected_primary_deck_id: Option<u64>,
        target_armed_deck_id: Option<u64>,
    ) {
        self.drain_reclaimed();
        let cancel_epoch = self.state.cancel_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.state
            .global_cancel_epoch
            .fetch_max(cancel_epoch, Ordering::AcqRel);
        self.state.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
        match self.cmd_tx.try_send(DeckCmd::CancelTransition {
            expected_primary_deck_id,
            target_armed_deck_id,
            cancel_epoch: Some(cancel_epoch),
        }) {
            Ok(()) => self.state.has_pending_cmd.store(true, Ordering::Release),
            Err(err) => {
                self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                if matches!(err, mpsc::TrySendError::Disconnected(_)) {
                    self.clear_pending_transition_commit();
                }
            }
        }
    }

    /// Lock-free targeted cancel for rescheduling/recovering one specific armed deck without
    /// acquiring `reclaim_rx` mutexes (safe to enqueue before publishing `PrefetchState::Ready`
    /// so FIFO ordering beats any subsequent `ArmIncoming`). Also bumps `cancel_epoch` so any
    /// late unpolled pre-cancel `ArmIncoming` (such as an in-flight prewarm worker that published
    /// `PrefetchState::Armed` but had not yet called `bus.arm_incoming()`) is deterministically
    /// rejected, while preserving an already-latched `self.armed` with a different `deck_id`.
    /// Callers should invoke `drain_reclaimed()` after releasing their locks.
    pub fn cancel_transition_targeted_no_drain(
        &self,
        expected_primary_deck_id: Option<u64>,
        armed_deck_id: u64,
    ) {
        self.state.cancel_epoch.fetch_add(1, Ordering::AcqRel);
        self.state.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
        match self.cmd_tx.try_send(DeckCmd::CancelTransition {
            expected_primary_deck_id,
            target_armed_deck_id: Some(armed_deck_id),
            cancel_epoch: None,
        }) {
            Ok(()) => self.state.has_pending_cmd.store(true, Ordering::Release),
            Err(err) => {
                self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                if matches!(err, mpsc::TrySendError::Disconnected(_)) {
                    self.clear_pending_transition_commit();
                }
            }
        }
    }

    /// Used by Edit DJ Mix Live Preview (PR 2) to update transition curves on the fly.
    #[allow(dead_code)]
    pub fn update_live_lut(&self, lut: Box<TransitionAutomationLut>, fade_secs: Option<f32>) {
        self.drain_reclaimed();
        let fade_frames = fade_secs.filter(|s| s.is_finite() && *s > 0.0).map(|s| {
            ((f64::from(s.max(0.25)) * f64::from(self.state.sample_rate)).round() as u64).max(1)
        });
        if self
            .cmd_tx
            .try_send(DeckCmd::UpdateLiveLut { lut, fade_frames })
            .is_ok()
        {
            self.state.has_pending_cmd.store(true, Ordering::Release);
        }
    }

    pub fn clear_all(&self) {
        self.drain_reclaimed();
        self.state.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
        match self.cmd_tx.try_send(DeckCmd::ClearAll {
            expected_deck_id: None,
        }) {
            Ok(()) => self.state.has_pending_cmd.store(true, Ordering::Release),
            Err(_) => {
                self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    pub fn stop_if_deck(&self, deck_id: u64) {
        self.drain_reclaimed();
        if self.state.in_flight_cmds.load(Ordering::Acquire) == 0
            && self.state.primary_deck_id.load(Ordering::Acquire) != deck_id
        {
            return;
        }
        self.state.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
        match self.cmd_tx.try_send(DeckCmd::ClearAll {
            expected_deck_id: Some(deck_id),
        }) {
            Ok(()) => self.state.has_pending_cmd.store(true, Ordering::Release),
            Err(_) => {
                self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    /// Drains pending RT events off-thread (never blocks). If `event_tx` ever overflowed and
    /// dropped `TransitionStarted` while `pending_transition_commit` remained latched, synthesizes
    /// the missing commit event from `SharedBusState` so `audio-watcher` can never deadlock EOF.
    pub fn drain_events(&self) -> Vec<DeckEvent> {
        let mut out = Vec::new();
        if let Ok(rx) = self.event_rx.lock() {
            while let Ok(ev) = rx.try_recv() {
                out.push(ev);
            }
        }
        for _ in 0..3 {
            let seq1 = self.state.pending_transition_seq.load(Ordering::Acquire);
            if seq1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            if !self.state.pending_transition_commit.load(Ordering::Acquire) {
                break;
            }
            let arm_id = self.state.pending_transition_arm_id.load(Ordering::Acquire);
            let deck_id = self
                .state
                .pending_transition_deck_id
                .load(Ordering::Acquire);
            let still_pending = self.state.pending_transition_commit.load(Ordering::Acquire);
            let seq2 = self.state.pending_transition_seq.load(Ordering::Acquire);
            if seq1 == seq2 && still_pending && arm_id != 0 && deck_id != 0 {
                if !out.iter().any(|ev| {
                    matches!(
                        *ev,
                        DeckEvent::TransitionStarted {
                            arm_id: a,
                            deck_id: d
                        } if a == arm_id && d == deck_id
                    )
                }) {
                    out.push(DeckEvent::TransitionStarted { arm_id, deck_id });
                }
                break;
            }
        }
        out
    }

    /// Drops retired decks, LUTs, and `EchoOutBuffer`s strictly off the audio callback thread.
    pub fn drain_reclaimed(&self) -> usize {
        let mut count = 0;
        if let Ok(rx) = self.reclaim_rx.lock() {
            while let Ok(item) = rx.try_recv() {
                drop(item);
                count += 1;
            }
        }
        count
    }

    /// Detaches and terminates the persistent bus cleanly (e.g. Tray idle suspend / device switch).
    pub fn shutdown(&self) {
        self.state.shutdown.store(true, Ordering::Release);
        self.state.paused.store(true, Ordering::Release);
        self.state.in_flight_cmds.fetch_add(1, Ordering::AcqRel);
        match self.cmd_tx.try_send(DeckCmd::ClearAll {
            expected_deck_id: None,
        }) {
            Ok(()) => self.state.has_pending_cmd.store(true, Ordering::Release),
            Err(_) => {
                self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
            }
        }
        if let Ok(mut guard) = self.host_player.lock() {
            if let Some(p) = guard.take() {
                p.stop();
                drop(p);
            }
        }
        self.drain_reclaimed();
    }
}

/// Real-time sample-accurate Dual-Deck mixer implementing `rodio::Source`.
///
/// Always outputs `2ch` stereo at `output_sample_rate` into a single downstream
/// `EqSource -> MasterFxSource` Master Bus.
pub struct DjDeckBusSource {
    state: Arc<SharedBusState>,
    cmd_rx: Receiver<DeckCmd>,
    event_tx: SyncSender<DeckEvent>,
    reclaim_tx: SyncSender<DeckReclaimItem>,
    pending_reclaim: Vec<DeckReclaimItem>,
    fx: MasterFxHandles,
    primary: Option<DeckSlot>,
    outgoing: Option<DeckSlot>,
    armed: Option<Box<ArmedIncomingDeck>>,
    transition: Option<ActiveTransition>,
    primary_strip: PerDeckDjStrip,
    outgoing_strip: PerDeckDjStrip,
    pending_right: Option<f32>,
    block_counter: u32,
    last_cancel_epoch: u64,
}

impl DjDeckBusSource {
    #[inline]
    fn retire_item(&mut self, item: DeckReclaimItem) {
        if let Err(err) = self.reclaim_tx.try_send(item) {
            let returned = match err {
                mpsc::TrySendError::Full(v) | mpsc::TrySendError::Disconnected(v) => v,
            };
            // Park inside bounded pre-allocated vector rather than calling free() in RT callback.
            if self.pending_reclaim.len() < self.pending_reclaim.capacity() {
                self.pending_reclaim.push(returned);
            } else {
                // Bounded safety fallback if both reclaim queue (64) and overflow (16) fill
                // (e.g., control thread stalled/disconnected): drop here to avoid unbounded RAM.
                drop(returned);
            }
        }
    }

    fn flush_pending_reclaim(&mut self) {
        while let Some(item) = self.pending_reclaim.pop() {
            if let Err(mpsc::TrySendError::Full(returned)) = self.reclaim_tx.try_send(item) {
                self.pending_reclaim.push(returned);
                break;
            }
        }
    }

    #[inline]
    fn sync_deck_amplified(&self) {
        let amplified = self.primary.as_ref().is_some_and(|p| p.static_gain > 1.001);
        self.fx.deck_amplified.store(amplified, Ordering::Release);
    }

    fn emit_event(&self, ev: DeckEvent) {
        // Strictly lock-free non-blocking send: NEVER invoke a Mutex/Condvar from RT callback.
        let _ = self.event_tx.try_send(ev);
    }

    fn clear_outgoing_and_transition(&mut self, emit_finished: bool) {
        if let Some(old_out) = self.outgoing.take() {
            self.retire_item(DeckReclaimItem::Source(old_out.source));
        }
        if let Some(echo) = self.outgoing_strip.take_echo() {
            self.retire_item(DeckReclaimItem::Echo(echo));
        }
        self.outgoing_strip.reset(1.0);
        if let Some(tr) = self.transition.take() {
            if let Some(ref nb) = tr.in_nudge {
                nb.store(1.0f32.to_bits(), Ordering::Relaxed);
            }
            let arm_id = tr.arm_id;
            self.retire_item(DeckReclaimItem::Lut(tr.lut));
            self.fx.crossfade_active.store(false, Ordering::Release);
            if emit_finished {
                self.emit_event(DeckEvent::OutgoingFinished { arm_id });
            }
        }
        self.state
            .has_outgoing_or_tail
            .store(false, Ordering::Release);
    }

    fn clear_armed(&mut self) {
        if let Some(arm) = self.armed.take() {
            self.retire_item(DeckReclaimItem::Armed(arm));
        }
        self.state.has_armed.store(false, Ordering::Release);
    }

    #[inline]
    fn primary_matches_deck_id(&self, id: u64) -> bool {
        self.primary.as_ref().is_some_and(|p| p.deck_id == id)
            || (self.primary.is_none() && self.state.primary_deck_id.load(Ordering::Acquire) == id)
    }

    fn poll_commands(&mut self) {
        loop {
            match self.cmd_rx.try_recv() {
                Ok(DeckCmd::LoadPrimary {
                    deck_id,
                    source,
                    static_gain,
                }) => {
                    self.clear_armed();
                    self.clear_outgoing_and_transition(false);
                    if let Some(old_p) = self.primary.take() {
                        self.retire_item(DeckReclaimItem::Source(old_p.source));
                    }
                    if let Some(echo) = self.primary_strip.take_echo() {
                        self.retire_item(DeckReclaimItem::Echo(echo));
                    }
                    let slot = DeckSlot::new(deck_id, source, static_gain);
                    let clamped_gain = slot.static_gain;
                    self.primary_strip.reset(clamped_gain);
                    self.primary = Some(slot);
                    self.sync_deck_amplified();
                    self.state.clear_pending_transition();
                    // Publish frames/EOF/gain strictly BEFORE `primary_deck_id` so `primary_pos(new_id)`
                    // can never observe the previous deck's elapsed frame counter.
                    self.state
                        .primary_static_gain_bits
                        .store(clamped_gain.to_bits(), Ordering::Release);
                    self.state.primary_frames.store(0, Ordering::Release);
                    self.state.primary_eof.store(false, Ordering::Release);
                    self.state.primary_deck_id.store(deck_id, Ordering::Release);
                    self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                }
                Ok(DeckCmd::ArmIncoming(armed)) => {
                    // Reject any arm that raced behind a newer `CancelTransition`.
                    if armed.cancel_epoch < self.last_cancel_epoch
                        || armed.cancel_epoch < self.state.cancel_epoch.load(Ordering::Acquire)
                    {
                        self.retire_item(DeckReclaimItem::Armed(armed));
                        continue;
                    }
                    self.clear_armed();
                    self.armed = Some(armed);
                    self.state.has_armed.store(true, Ordering::Release);
                }
                Ok(DeckCmd::CancelTransition {
                    expected_primary_deck_id,
                    target_armed_deck_id,
                    cancel_epoch,
                }) => {
                    if let Some(epoch) = cancel_epoch {
                        if epoch > self.last_cancel_epoch {
                            self.last_cancel_epoch = epoch;
                        }
                        self.clear_armed();
                    } else if let Some(b_id) = target_armed_deck_id {
                        // Targeted reschedule/recovery: only touch the exact armed deck or its
                        // just-promoted primary (including if promoted Deck B already hit EOF
                        // leaving `self.primary == None`), leaving any newer armed deck intact.
                        if self.armed.as_ref().is_some_and(|a| a.deck_id == b_id) {
                            self.clear_armed();
                        }
                        if !self.primary_matches_deck_id(b_id) {
                            self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                            continue;
                        }
                    }

                    // If Deck B promoted on RT right before cancellation arrived, Deck A (`exp`)
                    // is still alive in `self.outgoing`: restore Deck A back to `self.primary`
                    // before flushing transition resources so we never reclaim both decks!
                    let restored_expected = if let Some(exp) = expected_primary_deck_id {
                        let primary_matches_target = target_armed_deck_id.map_or_else(
                            || !self.primary_matches_deck_id(exp),
                            |b_id| self.primary_matches_deck_id(b_id),
                        );
                        let outgoing_is_exp =
                            self.outgoing.as_ref().is_some_and(|o| o.deck_id == exp);
                        if primary_matches_target && outgoing_is_exp {
                            if let Some(orphan_b) = self.primary.take() {
                                self.retire_item(DeckReclaimItem::Source(orphan_b.source));
                            }
                            if let Some(restored_a) = self.outgoing.take() {
                                let a_frames = restored_a.frames_played;
                                let a_gain = restored_a.static_gain;
                                self.primary = Some(restored_a);
                                self.sync_deck_amplified();
                                // Publish Deck A's frames/EOF/gain strictly BEFORE `primary_deck_id`
                                // so `primary_pos(exp)` never reads Deck B's counter.
                                self.state
                                    .primary_static_gain_bits
                                    .store(a_gain.to_bits(), Ordering::Release);
                                self.state.primary_frames.store(a_frames, Ordering::Release);
                                self.state.primary_eof.store(false, Ordering::Release);
                                self.state.primary_deck_id.store(exp, Ordering::Release);
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };

                    self.clear_outgoing_and_transition(false);
                    let reset_gain = self.primary.as_ref().map_or(1.0, |p| p.static_gain);
                    self.primary_strip.reset(reset_gain);

                    if !restored_expected {
                        // Retire an unmatched primary ONLY if it is the exact orphaned armed deck
                        // owned by this cancellation — never retire a newer unrelated `LoadPrimary`.
                        if let Some(b_id) = target_armed_deck_id {
                            if self.primary.as_ref().is_some_and(|p| p.deck_id == b_id) {
                                if let Some(orphan) = self.primary.take() {
                                    self.retire_item(DeckReclaimItem::Source(orphan.source));
                                }
                                self.sync_deck_amplified();
                                self.state.primary_frames.store(0, Ordering::Release);
                                self.state.primary_eof.store(true, Ordering::Release);
                            }
                        }
                    }
                    // Always clear `pending_transition_commit` strictly AFTER restore/retire
                    // (including when `expected_primary_deck_id` is `None`) before releasing
                    // the in-flight command guard.
                    self.state.clear_pending_transition();
                    self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                }
                Ok(DeckCmd::UpdateLiveLut {
                    lut: new_lut,
                    fade_frames,
                }) => {
                    if let Some(ref mut tr) = self.transition {
                        let old = std::mem::replace(&mut tr.lut, new_lut);
                        if let Some(ff) = fade_frames {
                            tr.fade_frames = ff.max(1);
                        }
                        self.retire_item(DeckReclaimItem::Lut(old));
                    } else if let Some(ref mut arm) = self.armed {
                        if let Some(ff) = fade_frames {
                            arm.fade_frames = ff.max(1);
                        }
                        let old = arm.lut.replace(new_lut);
                        if let Some(old) = old {
                            self.retire_item(DeckReclaimItem::Lut(old));
                        }
                    } else {
                        self.retire_item(DeckReclaimItem::Lut(new_lut));
                    }
                }
                Ok(DeckCmd::ClearAll { expected_deck_id }) => {
                    let matches = expected_deck_id.is_none_or(|exp| {
                        self.primary.as_ref().is_some_and(|p| p.deck_id == exp)
                            || self.state.primary_deck_id.load(Ordering::Acquire) == exp
                    });
                    if matches {
                        self.clear_armed();
                        self.clear_outgoing_and_transition(false);
                        if let Some(old_p) = self.primary.take() {
                            self.retire_item(DeckReclaimItem::Source(old_p.source));
                        }
                        if let Some(echo) = self.primary_strip.take_echo() {
                            self.retire_item(DeckReclaimItem::Echo(echo));
                        }
                        self.primary_strip.reset(1.0);
                        self.sync_deck_amplified();
                        self.state.clear_pending_transition();
                        self.state
                            .primary_static_gain_bits
                            .store(1.0_f32.to_bits(), Ordering::Release);
                        self.state.primary_frames.store(0, Ordering::Release);
                        self.state.primary_eof.store(true, Ordering::Release);
                    }
                    self.state.in_flight_cmds.fetch_sub(1, Ordering::AcqRel);
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    /// Promotes `self.armed` to `self.primary` and demotes old `primary` to `self.outgoing`
    /// on the exact trigger stereo frame (sample-accurate handoff!).
    fn launch_armed_transition(&mut self) {
        let Some(mut arm) = self.armed.take() else {
            return;
        };
        self.state.has_armed.store(false, Ordering::Release);
        let (Some(in_source), Some(lut)) = (arm.source.take(), arm.lut.take()) else {
            self.retire_item(DeckReclaimItem::Armed(arm));
            return;
        };
        let arm_id = arm.arm_id;
        let deck_id = arm.deck_id;
        let fade_frames = arm.fade_frames.max(1);
        let echo_buf = arm.echo_buf.take();
        let in_nudge = arm.in_nudge.take();
        let initial_in_nudge = arm.initial_in_nudge;
        // Reclaim the emptied `Box<ArmedIncomingDeck>` off-RT (zero `free()` in audio callback).
        self.retire_item(DeckReclaimItem::Armed(arm));

        self.clear_outgoing_and_transition(false);

        let old_primary = self.primary.take();
        let out_static = old_primary.as_ref().map_or(1.0, |p| p.static_gain);
        let initial_sample = lut.eval(0.0);

        self.outgoing = old_primary;
        self.outgoing_strip
            .reset(initial_sample.out_vol * out_static);
        if let Some(old_echo) = self.outgoing_strip.attach_echo(echo_buf) {
            self.retire_item(DeckReclaimItem::Echo(old_echo));
        }

        let slot = DeckSlot::new(deck_id, in_source, lut.static_in_gain_lin);
        let clamped_in_gain = slot.static_gain;
        self.primary = Some(slot);
        self.sync_deck_amplified();
        self.primary_strip
            .reset(initial_sample.in_vol * clamped_in_gain);

        // Seqlock write protocol (single RT writer): odd = publishing, even = consistent snapshot.
        // Publish `pending_transition_commit = true` BEFORE changing `primary_deck_id` (to shield
        // `is_primary_empty()`), and only advance `pending_transition_seq` to even AFTER resetting
        // `primary_frames = 0`, `primary_eof = false`, and `primary_deck_id = deck_id` so a
        // recovered `TransitionStarted` from `drain_events()` can never observe Deck A's clock.
        let seq = self.state.pending_transition_seq.load(Ordering::Relaxed);
        self.state
            .pending_transition_seq
            .store(seq.wrapping_add(1), Ordering::Release);
        self.state
            .pending_transition_arm_id
            .store(arm_id, Ordering::Release);
        self.state
            .pending_transition_deck_id
            .store(deck_id, Ordering::Release);
        self.state
            .pending_transition_commit
            .store(true, Ordering::Release);
        self.state
            .primary_static_gain_bits
            .store(clamped_in_gain.to_bits(), Ordering::Release);
        self.state.primary_frames.store(0, Ordering::Release);
        self.state.primary_eof.store(false, Ordering::Release);
        self.state.primary_deck_id.store(deck_id, Ordering::Release);
        self.state
            .has_outgoing_or_tail
            .store(self.outgoing.is_some(), Ordering::Release);
        self.state
            .pending_transition_seq
            .store(seq.wrapping_add(2), Ordering::Release);

        self.transition = Some(ActiveTransition {
            arm_id,
            fade_frames,
            xfade_frame: 0,
            lut,
            in_nudge,
            initial_in_nudge,
        });

        self.fx.set_post_mix_crossfade_ceiling();
        self.fx.crossfade_active.store(true, Ordering::Release);
        self.emit_event(DeckEvent::TransitionStarted { arm_id, deck_id });
    }

    #[inline]
    fn produce_stereo_frame(&mut self) -> Option<(f32, f32)> {
        if self.state.shutdown.load(Ordering::Relaxed) {
            return None;
        }
        if self.state.has_pending_cmd.load(Ordering::Acquire)
            && self.state.has_pending_cmd.swap(false, Ordering::Acquire)
        {
            self.poll_commands();
        }
        self.block_counter = self.block_counter.wrapping_add(1);
        if self.block_counter.is_multiple_of(64) && !self.pending_reclaim.is_empty() {
            self.flush_pending_reclaim();
        }

        // Freeze both decks, transition clock, and Echo-Out buffer instantaneously when paused.
        if self.state.paused.load(Ordering::Acquire) {
            return Some((0.0, 0.0));
        }

        // Linearizability guard for `load_primary(..., start_paused = false)`:
        // `load_primary` publishes `has_pending_cmd = true` (Release) BEFORE clearing
        // `paused = false` (Release). Observing `paused == false` (Acquire) above guarantees
        // this second check sees `has_pending_cmd == true` and applies `LoadPrimary` before
        // pulling even a single frame from an old paused deck (even on weak ARM64 ordering).
        if self.state.has_pending_cmd.load(Ordering::Acquire)
            && self.state.has_pending_cmd.swap(false, Ordering::Acquire)
        {
            self.poll_commands();
            if self.state.paused.load(Ordering::Acquire) {
                return Some((0.0, 0.0));
            }
        }

        // Drop any armed deck whose epoch was superseded by a global `cancel_transition()`
        // even if a burst filled `cmd_tx` and prevented `CancelTransition` from queueing
        // (targeted cancels only bump `cancel_epoch` and preserve unrelated already-latched arms).
        if self.armed.as_ref().is_some_and(|a| {
            a.cancel_epoch < self.state.global_cancel_epoch.load(Ordering::Acquire)
        }) {
            self.clear_armed();
        }

        // Check sample-accurate trigger frame BEFORE pulling the next primary sample.
        if let Some(ref arm) = self.armed {
            if self
                .primary
                .as_ref()
                .is_none_or(|p| p.frames_played >= arm.trigger_at_out_frame)
            {
                self.launch_armed_transition();
            }
        }

        // Pull primary stereo frame; if primary hits EOF while an incoming deck is armed,
        // launch the armed deck immediately on this exact frame for zero-gap handoff.
        let mut primary_frame = self.primary.as_mut().and_then(DeckSlot::next_stereo_frame);
        if primary_frame.is_none() && self.primary.is_some() {
            if self.armed.is_some() {
                self.launch_armed_transition();
                primary_frame = self.primary.as_mut().and_then(DeckSlot::next_stereo_frame);
            } else {
                if let Some(eof_p) = self.primary.take() {
                    self.retire_item(DeckReclaimItem::Source(eof_p.source));
                }
                self.sync_deck_amplified();
                self.state.primary_eof.store(true, Ordering::Release);
            }
        }

        if primary_frame.is_some() {
            if let Some(ref p) = self.primary {
                self.state
                    .primary_frames
                    .store(p.frames_played, Ordering::Relaxed);
            }
        }

        let primary_static_gain = self.primary.as_ref().map_or(1.0, |p| p.static_gain);

        // Fast path: no active transition (single-deck playback).
        if self.transition.is_none() {
            let Some((l, r)) = primary_frame else {
                return Some((0.0, 0.0));
            };
            let ctrl = DeckStripControl {
                static_gain: primary_static_gain,
                ..DeckStripControl::default()
            };
            return Some(self.primary_strip.process_stereo(l, r, &ctrl, true));
        }

        // Active sample-accurate Dual-Deck transition path.
        let (out_ctrl, in_ctrl, t_done) = {
            let tr = self.transition.as_mut().unwrap();
            let t = (tr.xfade_frame as f32 / tr.fade_frames as f32).clamp(0.0, 1.0);
            if tr.xfade_frame.is_multiple_of(NUDGE_UPDATE_BLOCK_FRAMES) {
                if let Some(ref nb) = tr.in_nudge {
                    let g = glide_speed_ratio(tr.initial_in_nudge, t);
                    nb.store(g.to_bits(), Ordering::Relaxed);
                }
            }
            let sample = tr.lut.eval(t);
            let out_static = self.outgoing.as_ref().map_or(1.0, |o| o.static_gain);
            let out_c = DeckStripControl {
                volume: sample.out_vol,
                low: sample.out_low,
                mid: sample.out_mid,
                high: sample.out_high,
                filter_knob: sample.out_filter,
                echo_send: sample.out_echo,
                eq_active: tr.lut.out_eq_active,
                filter_active: tr.lut.out_filter_active,
                static_gain: out_static,
            };
            let in_c = DeckStripControl {
                volume: sample.in_vol,
                low: sample.in_low,
                mid: sample.in_mid,
                high: sample.in_high,
                filter_knob: sample.in_filter,
                echo_send: 0.0,
                eq_active: tr.lut.in_eq_active,
                filter_active: tr.lut.in_filter_active,
                static_gain: primary_static_gain,
            };
            let done = tr.xfade_frame >= tr.fade_frames;
            if !done {
                tr.xfade_frame += 1;
            }
            (out_c, in_c, done)
        };

        // Outgoing deck: pull dry audio until t == 1.0 or EOF, then let Echo-Out ring out cleanly.
        let mut out_input_active = false;
        let (raw_ol, raw_or) = if !t_done {
            if let Some(frame) = self.outgoing.as_mut().and_then(DeckSlot::next_stereo_frame) {
                out_input_active = true;
                frame
            } else {
                if let Some(eof_out) = self.outgoing.take() {
                    self.retire_item(DeckReclaimItem::Source(eof_out.source));
                }
                (0.0, 0.0)
            }
        } else {
            if let Some(done_out) = self.outgoing.take() {
                self.retire_item(DeckReclaimItem::Source(done_out.source));
            }
            (0.0, 0.0)
        };

        let (ol, or) = if out_input_active || self.outgoing_strip.echo_tail_active() {
            self.outgoing_strip
                .process_stereo(raw_ol, raw_or, &out_ctrl, out_input_active)
        } else {
            (0.0, 0.0)
        };

        let (il, ir) = if let Some((pl, pr)) = primary_frame {
            self.primary_strip.process_stereo(pl, pr, &in_ctrl, true)
        } else {
            (0.0, 0.0)
        };

        // Finish transition once curve hits t=1.0 AND any Echo-Out tail has decayed below -60 dB.
        if t_done && !self.outgoing_strip.echo_tail_active() {
            self.clear_outgoing_and_transition(true);
        }

        Some((ol + il, or + ir))
    }
}

impl Iterator for DjDeckBusSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.pending_right.take() {
            return Some(r);
        }
        let (l, r) = self.produce_stereo_frame()?;
        self.pending_right = Some(r);
        Some(l)
    }
}

impl Source for DjDeckBusSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(2).unwrap()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(self.state.sample_rate).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
        Err(SeekError::NotSupported {
            underlying_source: "DjDeckBusSource",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::dj_mix::model::{MixPreset, TransitionSpec};
    use rodio::buffer::SamplesBuffer;

    fn const_source(channels: u16, sr: u32, frames: usize, value: f32) -> DeckAudioSource {
        Box::new(SamplesBuffer::new(
            NonZero::new(channels).unwrap(),
            NonZero::new(sr).unwrap(),
            vec![value; frames * channels as usize],
        ))
    }

    #[test]
    fn sample_accurate_trigger_launches_deck_b_at_exact_frame_and_expands_mono() {
        let sr = 48_000;
        let fx = MasterFxHandles::default();
        let gain = Arc::new(PlayerGainControl::new(1.0));
        let (mut bus, handle) = DeckBusHandle::create(sr, gain, fx.clone());

        // Deck A is MONO (1ch) emitting 0.5, Deck B is STEREO (2ch) emitting 1.0
        let id_a = handle.alloc_deck_id();
        handle
            .load_primary(id_a, const_source(1, sr, 200, 0.5), false, 1.0)
            .ok()
            .unwrap();

        let id_b = handle.alloc_deck_id();
        let arm_id = handle.alloc_arm_id();
        let lut = Box::new(TransitionAutomationLut::equal_power(1.0));
        handle
            .arm_incoming(Box::new(ArmedIncomingDeck {
                arm_id,
                deck_id: id_b,
                cancel_epoch: handle.current_cancel_epoch(),
                source: Some(const_source(2, sr, 200, 1.0)),
                trigger_at_out_frame: 50,
                fade_frames: 40,
                lut: Some(lut),
                echo_buf: None,
                in_nudge: None,
                initial_in_nudge: 1.0,
            }))
            .ok()
            .unwrap();

        // First 50 stereo frames must be purely Deck A mono expanded (0.5, 0.5)
        for f in 0..50 {
            let l = bus.next().unwrap();
            let r = bus.next().unwrap();
            assert!(
                (l - 0.5).abs() < 1e-4 && (r - 0.5).abs() < 1e-4,
                "frame {f}: ({l},{r})"
            );
        }
        assert!(handle.drain_events().is_empty());

        // Frame 50 triggers Deck B sample-accurately!
        let _ = (bus.next().unwrap(), bus.next().unwrap());
        let events = handle.drain_events();
        assert_eq!(
            events,
            vec![DeckEvent::TransitionStarted {
                arm_id,
                deck_id: id_b
            }]
        );
        assert!(fx.crossfade_active.load(Ordering::Acquire));

        // Drain remainder of 40-frame fade; Deck A retires off-RT and OutgoingFinished fires
        for _ in 0..45 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        let end_events = handle.drain_events();
        assert!(end_events.contains(&DeckEvent::OutgoingFinished { arm_id }));
        assert!(!fx.crossfade_active.load(Ordering::Acquire));
        assert!(handle.drain_reclaimed() >= 2);
    }

    #[test]
    fn pause_freezes_transition_and_echo_while_stop_flushes_echo_immediately() {
        let sr = 48_000;
        let fx = MasterFxHandles::default();
        let gain = Arc::new(PlayerGainControl::new(1.0));
        let (mut bus, handle) = DeckBusHandle::create(sr, gain, fx);

        let id_a = handle.alloc_deck_id();
        handle
            .load_primary(id_a, const_source(2, sr, 4_000, 0.6), false, 1.0)
            .ok()
            .unwrap();
        let spec = TransitionSpec::for_preset(MixPreset::EchoOut, 0.1);
        let lut = Box::new(spec.compile_lut(Some(120.0), 1.0));
        let echo_buf = Some(EchoOutBuffer::preallocate(
            sr,
            lut.echo_delay_secs,
            lut.echo_feedback,
        ));
        let id_b = handle.alloc_deck_id();
        handle
            .arm_incoming(Box::new(ArmedIncomingDeck {
                arm_id: handle.alloc_arm_id(),
                deck_id: id_b,
                cancel_epoch: handle.current_cancel_epoch(),
                source: Some(const_source(2, sr, 4_000, 0.0)),
                trigger_at_out_frame: 10,
                fade_frames: 400,
                lut: Some(lut),
                echo_buf,
                in_nudge: None,
                initial_in_nudge: 1.0,
            }))
            .ok()
            .unwrap();

        // Advance into middle of transition so echo buffer fills
        for _ in 0..200 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        let frames_before_pause = handle.primary_frames();

        // Pause freezes transition clock and emits exact silence
        handle.set_paused(true);
        for _ in 0..100 {
            assert_eq!(bus.next().unwrap(), 0.0);
            assert_eq!(bus.next().unwrap(), 0.0);
        }
        assert_eq!(handle.primary_frames(), frames_before_pause);

        // Resume + ClearAll (Stop/Seek/Manual Next) immediately flushes outgoing + EchoOut
        handle.set_paused(false);
        handle.clear_all();
        for _ in 0..64 {
            let l = bus.next().unwrap();
            let r = bus.next().unwrap();
            assert_eq!((l, r), (0.0, 0.0));
        }
        assert!(!handle.has_outgoing_or_tail());
        assert!(handle.drain_reclaimed() >= 1);
    }

    #[test]
    fn cancel_after_promotion_restores_expected_primary_and_rejects_stale_arm() {
        let sr = 48_000;
        let fx = MasterFxHandles::default();
        let gain = Arc::new(PlayerGainControl::new(1.0));
        let (mut bus, handle) = DeckBusHandle::create(sr, gain, fx);

        let id_a = handle.alloc_deck_id();
        handle
            .load_primary(id_a, const_source(2, sr, 500, 0.4), false, 1.0)
            .ok()
            .unwrap();

        let id_b = handle.alloc_deck_id();
        let arm_epoch = handle.current_cancel_epoch();
        handle
            .arm_incoming(Box::new(ArmedIncomingDeck {
                arm_id: handle.alloc_arm_id(),
                deck_id: id_b,
                cancel_epoch: arm_epoch,
                source: Some(const_source(2, sr, 500, 0.9)),
                trigger_at_out_frame: 20,
                fade_frames: 80,
                lut: Some(Box::new(TransitionAutomationLut::equal_power(1.0))),
                echo_buf: None,
                in_nudge: None,
                initial_in_nudge: 1.0,
            }))
            .ok()
            .unwrap();

        // Advance past trigger so RT promotes Deck B while engine has not committed yet
        for _ in 0..25 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        assert_eq!(handle.current_primary_id(), id_b);

        // Engine cancels transition expecting Deck A -> Deck A must be restored, not silence!
        handle.cancel_transition(Some(id_a), Some(id_b));
        let l = bus.next().unwrap();
        let r = bus.next().unwrap();
        assert_eq!(handle.current_primary_id(), id_a);
        assert!(!handle.is_primary_empty(id_a));
        assert!((l - 0.4).abs() < 1e-3 && (r - 0.4).abs() < 1e-3);

        // A stale cancel carrying `(Some(id_a), Some(id_b))` after a newer `LoadPrimary(id_c)`
        // must NOT retire Deck C!
        let id_c = handle.alloc_deck_id();
        handle
            .load_primary(id_c, const_source(2, sr, 200, 0.7), false, 1.0)
            .ok()
            .unwrap();
        handle.cancel_transition(Some(id_a), Some(id_b));
        let lc = bus.next().unwrap();
        let rc = bus.next().unwrap();
        assert_eq!(handle.current_primary_id(), id_c);
        assert!(!handle.is_primary_empty(id_c));
        assert!((lc - 0.7).abs() < 1e-3 && (rc - 0.7).abs() < 1e-3);

        // A stale arm carrying the pre-cancel epoch must be rejected outright.
        let stale = Box::new(ArmedIncomingDeck {
            arm_id: handle.alloc_arm_id(),
            deck_id: handle.alloc_deck_id(),
            cancel_epoch: arm_epoch,
            source: Some(const_source(2, sr, 100, 0.2)),
            trigger_at_out_frame: 50,
            fade_frames: 40,
            lut: Some(Box::new(TransitionAutomationLut::equal_power(1.0))),
            echo_buf: None,
            in_nudge: None,
            initial_in_nudge: 1.0,
        });
        assert!(handle.arm_incoming(stale).is_err());
    }

    #[test]
    fn chained_lufs_gain_has_zero_frame0_step_and_targeted_cancel_preserves_newer_arm() {
        let sr = 48_000;
        let fx = MasterFxHandles::default();
        let gain = Arc::new(PlayerGainControl::new(1.0));
        let (mut bus, handle) = DeckBusHandle::create(sr, gain, fx);

        // Load Deck A with 1.6x LUFS static gain and verify frame 0 starts right at 0.5 * 1.6 = 0.8.
        let id_a = handle.alloc_deck_id();
        handle
            .load_primary(id_a, const_source(2, sr, 400, 0.5), false, 1.6)
            .ok()
            .unwrap();
        let l0 = bus.next().unwrap();
        let r0 = bus.next().unwrap();
        assert!(
            (l0 - 0.8).abs() < 1e-4 && (r0 - 0.8).abs() < 1e-4,
            "expected click-free 0.8 on frame 0, got ({l0}, {r0})"
        );

        // Arm Deck B (trigger at frame 20) and poll 1 frame so RT latches `id_b` into `self.armed`,
        // then issue a targeted cancel for a different older deck id: latched Deck B must remain
        // armed and launch cleanly at frame 20, while any late unpolled `ArmIncoming` snapshotted
        // before the targeted cancel is rejected.
        let stale_b = handle.alloc_deck_id();
        let pre_cancel_epoch = handle.current_cancel_epoch();
        let id_b = handle.alloc_deck_id();
        let arm_b = handle.alloc_arm_id();
        handle
            .arm_incoming(Box::new(ArmedIncomingDeck {
                arm_id: arm_b,
                deck_id: id_b,
                cancel_epoch: pre_cancel_epoch,
                source: Some(const_source(2, sr, 400, 0.25)),
                trigger_at_out_frame: 20,
                fade_frames: 100,
                lut: Some(Box::new(TransitionAutomationLut::equal_power(1.4))),
                echo_buf: None,
                in_nudge: None,
                initial_in_nudge: 1.0,
            }))
            .ok()
            .unwrap();
        // Frame 1 latches `id_b` in RT before targeted cancel bumps `cancel_epoch`.
        let _ = (bus.next().unwrap(), bus.next().unwrap());
        assert!(handle.has_armed());
        handle.cancel_transition_targeted_no_drain(Some(id_a), stale_b);
        let late_stale_arm = Box::new(ArmedIncomingDeck {
            arm_id: handle.alloc_arm_id(),
            deck_id: stale_b,
            cancel_epoch: pre_cancel_epoch,
            source: Some(const_source(2, sr, 100, 0.9)),
            trigger_at_out_frame: 5,
            fade_frames: 40,
            lut: Some(Box::new(TransitionAutomationLut::equal_power(1.0))),
            echo_buf: None,
            in_nudge: None,
            initial_in_nudge: 1.0,
        });
        assert!(
            handle.arm_incoming(late_stale_arm).is_err(),
            "late pre-cancel ArmIncoming must be rejected after targeted cancel"
        );

        // Advance to frame 19 (frames 2..20) then sample frame 20 (transition launch frame 0).
        for _ in 2..20 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        assert!(handle.has_armed());
        let l_launch = bus.next().unwrap();
        let _r_launch = bus.next().unwrap();
        // At t=0.0, equal_power has out_vol=1.0, in_vol=0.0 -> output MUST stay continuous at 0.8
        // (0.5 * 1.6), not jump down to 0.5!
        assert!(
            (l_launch - 0.8).abs() < 1e-3,
            "expected continuous 0.8 on launch frame 0 with 1.6x outgoing static_gain, got {l_launch}"
        );
        assert_eq!(handle.current_primary_id(), id_b);

        // Verify stop_if_deck stops a freshly-enqueued LoadPrimary even before RT polls it.
        let id_d = handle.alloc_deck_id();
        handle
            .load_primary(id_d, const_source(2, sr, 100, 0.3), false, 1.0)
            .ok()
            .unwrap();
        handle.stop_if_deck(id_d);
        let ld = bus.next().unwrap();
        let rd = bus.next().unwrap();
        assert_eq!((ld, rd), (0.0, 0.0));
        assert!(handle.is_primary_empty(id_d));
    }

    #[test]
    fn drain_events_recovers_transition_started_when_event_queue_overflows() {
        let sr = 48_000;
        let fx = MasterFxHandles::default();
        let gain = Arc::new(PlayerGainControl::new(1.0));
        let (mut bus, handle) = DeckBusHandle::create(sr, gain, fx);

        // Fill `event_tx` completely (cap = 32) to simulate a temporarily stalled watcher.
        for i in 1..=(EVENT_CHANNEL_CAP as u64) {
            let _ = bus
                .event_tx
                .try_send(DeckEvent::OutgoingFinished { arm_id: 9_000 + i });
        }

        let id_a = handle.alloc_deck_id();
        handle
            .load_primary(id_a, const_source(2, sr, 200, 0.4), false, 1.0)
            .ok()
            .unwrap();
        // Advance Deck A by 48 frames (1 ms) so Deck A's clock is distinctly non-zero before arming.
        for _ in 0..48 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        let id_b = handle.alloc_deck_id();
        let arm_b = handle.alloc_arm_id();
        handle
            .arm_incoming(Box::new(ArmedIncomingDeck {
                arm_id: arm_b,
                deck_id: id_b,
                cancel_epoch: handle.current_cancel_epoch(),
                source: Some(const_source(2, sr, 200, 0.8)),
                trigger_at_out_frame: 50,
                fade_frames: 40,
                lut: Some(Box::new(TransitionAutomationLut::equal_power(1.0))),
                echo_buf: None,
                in_nudge: None,
                initial_in_nudge: 1.0,
            }))
            .ok()
            .unwrap();

        // Trigger Deck B promotion while `event_tx` is full (`TransitionStarted` is dropped).
        for _ in 0..4 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        let events = handle.drain_events();
        assert!(
            events.contains(&DeckEvent::TransitionStarted {
                arm_id: arm_b,
                deck_id: id_b,
            }),
            "drain_events must synthesize TransitionStarted from SharedBusState on queue overflow"
        );
        // Published Deck B state must already reflect Deck B's reset frame counter (~2 frames),
        // never Deck A's elapsed clock (>= 48 frames).
        assert_eq!(handle.current_primary_id(), id_b);
        assert!(
            handle.primary_pos(id_b) < Duration::from_micros(200),
            "recovered TransitionStarted must never expose Deck A's elapsed clock: {:?}",
            handle.primary_pos(id_b)
        );
        handle.clear_pending_transition_commit();
        assert!(handle.drain_events().is_empty());
    }

    #[test]
    fn targeted_cancel_restores_deck_a_and_clears_commit_after_promoted_b_eof() {
        let sr = 48_000;
        let fx = MasterFxHandles::default();
        let gain = Arc::new(PlayerGainControl::new(1.0));
        let (mut bus, handle) = DeckBusHandle::create(sr, gain, fx);

        let id_a = handle.alloc_deck_id();
        handle
            .load_primary(id_a, const_source(2, sr, 200, 0.4), false, 1.0)
            .ok()
            .unwrap();
        // Arm a 1-frame Deck B so it promotes and immediately hits EOF on the next frame.
        let id_b = handle.alloc_deck_id();
        let arm_b = handle.alloc_arm_id();
        handle
            .arm_incoming(Box::new(ArmedIncomingDeck {
                arm_id: arm_b,
                deck_id: id_b,
                cancel_epoch: handle.current_cancel_epoch(),
                source: Some(const_source(2, sr, 1, 0.8)),
                trigger_at_out_frame: 2,
                fade_frames: 40,
                lut: Some(Box::new(TransitionAutomationLut::equal_power(1.0))),
                echo_buf: None,
                in_nudge: None,
                initial_in_nudge: 1.0,
            }))
            .ok()
            .unwrap();

        // Advance past Deck B promotion + immediate EOF (Deck A still alive in `outgoing`).
        for _ in 0..6 {
            let _ = (bus.next().unwrap(), bus.next().unwrap());
        }
        assert_eq!(handle.current_primary_id(), id_b);

        // Targeted cancel for `id_b` must still restore Deck A and clear `pending_transition_commit`
        // even though promoted Deck B already hit EOF (`self.primary == None`).
        handle.cancel_transition_targeted_no_drain(Some(id_a), id_b);
        let (l, _) = (bus.next().unwrap(), bus.next().unwrap());
        assert_eq!(handle.current_primary_id(), id_a);
        assert!(
            (l - 0.4).abs() < 1e-3,
            "restored Deck A should resume outputting 0.4, got {l}"
        );
        // Drain original emitted event, then confirm `pending_transition_commit` is cleared
        // so `drain_events()` never keeps synthesizing stale `TransitionStarted`.
        let _ = handle.drain_events();
        assert!(handle.drain_events().is_empty());
        assert!(!handle.is_primary_empty(id_a));
    }
}
