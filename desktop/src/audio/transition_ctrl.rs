// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Partial Next-Track Prefetch, Instant Manual-Next Handover, Pre-Warming, and
//! Sample-Accurate `DjDeckBusSource` Transition Orchestration extracted from `engine.rs`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::audio::cache::{get_live, register_live, DiskStreamSink, GrowingReader, LiveDownload};
use crate::audio::decode::{
    build_deck_source_from_reader_with_prefetch, is_ogg_opus, ManagedPlayer, PreparedDeckSource,
};
use crate::audio::dj_mix::analyzer::{
    analyze_head_prefix_rich, analyze_head_rich, analyze_tail_rich,
};
use crate::audio::dj_mix::deck_bus::{ArmedIncomingDeck, DeckEvent};
use crate::audio::dj_mix::model::TransitionSpec;
use crate::audio::dj_mix::planner::{plan_smart_transition, DjTransitionPlan};
use crate::audio::dj_mix::strip::EchoOutBuffer;
use crate::audio::engine::{
    compute_fallback_seek_target, finalize_stream_download, lock_unpoisoned,
    perceptual_volume_gain, ActiveSource, AudioEngine, AutoMixBadge, CachedOpenError,
    PrefetchTrackHint, SleepTimerState, HIDDEN_POST_CROSSFADE_TRIM_SECS,
    HIDDEN_POST_PREFETCH_TRIM_SECS,
};
use crate::audio::headless::BgAction;
use crate::audio::partial_prefetch::{
    can_arm_partial_prefetch, codec_ready_bytes, PrefetchGate, PARTIAL_PREFETCH_STALL_TIMEOUT_SECS,
};
use crate::audio::transition::MIN_TRACK_SECS_FOR_TRANSITION;
use crate::config::TransitionMode;
use crate::models::{AppEvent, StreamQuality};

/// Seconds ahead of `out_trigger_remaining_secs` to pre-warm Deck B off-thread and arm
/// `DjDeckBusSource` so the incoming deck starts sample-accurately on the exact target frame.
const PREWARM_LEAD_SECS: f64 = 1.5;

/// Metadata for the outgoing track whose audio is fading out (or ringing Echo-Out) inside
/// `DjDeckBusSource`; owns strictly its download/part cleanup handles (zero duplicate Player/FX).
pub(super) struct OutgoingMetadata {
    pub arm_id: u64,
    pub part_path: Option<PathBuf>,
    pub live: Option<Arc<LiveDownload>>,
    pub download_cancel: Option<Arc<AtomicBool>>,
    pub download_abort: Option<tokio::task::AbortHandle>,
    pub prefetch_gate: Option<Arc<PrefetchGate>>,
}

pub(super) struct PreparedNext {
    pub hint: PrefetchTrackHint,
    pub source: ActiveSource,
    pub quality: StreamQuality,
    pub plan: DjTransitionPlan,
}

pub(super) struct ArmedTransitionMeta {
    pub arm_id: u64,
    pub deck_id: u64,
    pub expected_lgen: u64,
    pub my_tgen: u64,
    pub used_mgen: u64,
    pub from_cache: bool,
    pub prep: PreparedNext,
    pub underflow_tracker: Option<(Arc<AtomicU64>, u32)>,
    pub io_faulted: Option<Arc<AtomicBool>>,
    pub applied_seek: f64,
    pub opened_live_epoch: Option<u64>,
}

pub(super) enum PrefetchState {
    Idle,
    Loading {
        track_id: u64,
        queue_index: usize,
        prefer_hq: bool,
        cancel: Arc<AtomicBool>,
        gate: Option<Arc<PrefetchGate>>,
    },
    /// Prefix (`~22 s` / `512–768 KiB`) or cached/local file is ready, analyzed, and parked.
    Ready(Box<PreparedNext>),
    /// Deck B is being decoded off-thread to arm into `DjDeckBusSource`.
    PreWarming {
        track_id: u64,
        queue_index: usize,
        prefer_hq: bool,
        cancel: Arc<AtomicBool>,
    },
    /// Deck B is armed inside `DjDeckBusSource` awaiting `trigger_at_out_frame`.
    Armed(Box<ArmedTransitionMeta>),
    Failed {
        track_id: u64,
        queue_index: usize,
        prefer_hq: bool,
    },
}

/// Handover bundle returned by [`AudioEngine::try_take_prefetch_for_handover`] when the user
/// clicks Next (or a track advances naturally) to the exact track already warmed in our 1 slot.
pub(super) struct PrefetchHandover {
    pub source: ActiveSource,
    pub quality: StreamQuality,
}

impl AudioEngine {
    pub fn set_transition_config(&self, mode: TransitionMode, secs: f32) {
        let clean_secs = if secs.is_finite() {
            secs.clamp(1.5, 12.0)
        } else {
            5.0
        };
        let prev_mode = self.transition_mode.swap(mode.as_u8(), Ordering::AcqRel);
        let prev_secs = f32::from_bits(
            self.transition_secs_bits
                .swap(clean_secs.to_bits(), Ordering::AcqRel),
        );
        if mode == TransitionMode::Off {
            // Preserve `next_track_hint` when partial prefetch is enabled so instant Next still works;
            // cancel any active crossfade/armed transition immediately.
            self.cancel_transitions(true);
            if !self.partial_prefetch_enabled.load(Ordering::Acquire) {
                *lock_unpoisoned(&self.next_track_hint) = None;
            }
        } else if prev_mode != mode.as_u8() || (prev_secs - clean_secs).abs() > 0.2 {
            self.transition_gen.fetch_add(1, Ordering::AcqRel);
            self.clear_prefetch();
        }
        self.wake_watcher();
    }

    pub fn set_automix_key_lock(&self, enabled: bool) {
        let prev = self.automix_key_lock.swap(enabled, Ordering::AcqRel);
        if prev != enabled {
            self.transition_gen.fetch_add(1, Ordering::AcqRel);
            self.clear_prefetch();
            self.wake_watcher();
        }
    }

    pub fn set_partial_prefetch_enabled(&self, enabled: bool) {
        let prev = self
            .partial_prefetch_enabled
            .swap(enabled, Ordering::AcqRel);
        if prev && !enabled {
            let mode = TransitionMode::from_u8(self.transition_mode.load(Ordering::Acquire));
            if mode == TransitionMode::Off {
                *lock_unpoisoned(&self.next_track_hint) = None;
                self.clear_prefetch();
            }
        }
        self.wake_watcher();
    }

    /// Sets optional custom transition override for the next queued pair (used by Edit DJ Mix PR 2).
    #[allow(dead_code)]
    pub fn set_next_transition_override(&self, spec: Option<TransitionSpec>) {
        *lock_unpoisoned(&self.next_transition_override) = spec;
        self.transition_gen.fetch_add(1, Ordering::AcqRel);
        self.clear_prefetch();
        self.wake_watcher();
    }

    pub fn set_next_track_hint(&self, mut hint: Option<PrefetchTrackHint>) {
        let mode = TransitionMode::from_u8(self.transition_mode.load(Ordering::Acquire));
        let partial_on = self.partial_prefetch_enabled.load(Ordering::Acquire);
        if mode == TransitionMode::Off && !partial_on {
            hint = None;
        }
        let matches_existing_prefetch = {
            // Strictly follow `next_track_hint -> prefetch` lock order so concurrent stale-arm
            // recovery cannot race between hint publication and the prefetch state check.
            let mut hint_guard = lock_unpoisoned(&self.next_track_hint);
            *hint_guard = hint;
            let pf = lock_unpoisoned(&self.prefetch);
            match (&*hint_guard, &*pf) {
                (
                    Some(h),
                    PrefetchState::Loading {
                        track_id,
                        queue_index,
                        prefer_hq,
                        ..
                    },
                )
                | (
                    Some(h),
                    PrefetchState::PreWarming {
                        track_id,
                        queue_index,
                        prefer_hq,
                        ..
                    },
                )
                | (
                    Some(h),
                    PrefetchState::Failed {
                        track_id,
                        queue_index,
                        prefer_hq,
                    },
                ) => {
                    *track_id == h.track_id
                        && *queue_index == h.queue_index
                        && *prefer_hq == h.prefer_hq
                }
                (Some(h), PrefetchState::Ready(prep)) => {
                    prep.hint.track_id == h.track_id
                        && prep.hint.queue_index == h.queue_index
                        && (prep.source.cached_path.is_some() || prep.hint.prefer_hq == h.prefer_hq)
                }
                (Some(h), PrefetchState::Armed(meta)) => {
                    meta.prep.hint.track_id == h.track_id
                        && meta.prep.hint.queue_index == h.queue_index
                        && (meta.prep.source.cached_path.is_some()
                            || meta.prep.hint.prefer_hq == h.prefer_hq)
                }
                (None, PrefetchState::Idle) => true,
                _ => false,
            }
        };
        if !matches_existing_prefetch {
            // Strictly 1 PartialPrefetchSlot: immediately cancel & delete old `.part` on hint change.
            self.clear_prefetch();
            self.wake_watcher();
        }
    }

    /// Pops a ready prefetched track matching `(track_id, prefer_hq)` BEFORE `cancel_transitions`
    /// runs in `play_track_from_offset`, releasing its `PrefetchGate` for 0-ms manual Next handover.
    pub(super) fn try_take_prefetch_for_handover(
        &self,
        track_id: u64,
        prefer_hq: bool,
    ) -> Option<PrefetchHandover> {
        let taken = {
            let mut pf = lock_unpoisoned(&self.prefetch);
            let matches = match &*pf {
                PrefetchState::Ready(prep) => {
                    prep.hint.track_id == track_id
                        && (prep.source.cached_path.is_some() || prep.hint.prefer_hq == prefer_hq)
                }
                _ => false,
            };
            if matches {
                match std::mem::replace(&mut *pf, PrefetchState::Idle) {
                    PrefetchState::Ready(prep) => Some(*prep),
                    _ => None,
                }
            } else {
                None
            }
        }?;
        if let Some(ref gate) = taken.source.prefetch_gate {
            gate.release_full_download();
        }
        Some(PrefetchHandover {
            source: taken.source,
            quality: taken.quality,
        })
    }

    pub(super) fn try_remove_part_once(path: &Path) -> bool {
        match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        }
    }

    pub(super) fn remove_part_file_with_retry(&self, path: PathBuf) {
        if Self::try_remove_part_once(&path) {
            return;
        }
        self.rt.spawn(async move {
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_millis(65)).await;
                if Self::try_remove_part_once(&path) {
                    return;
                }
            }
        });
    }

    fn dispose_outgoing_meta(&self, out: OutgoingMetadata) {
        if let Some(gate) = out.prefetch_gate {
            gate.cancel();
        }
        if let Some(cancel) = out.download_cancel {
            cancel.store(true, Ordering::Release);
        }
        if let Some(abort) = out.download_abort {
            abort.abort();
        }
        if let Some(live) = out.live {
            live.abort();
        }
        if let Some(part) = out.part_path {
            self.remove_part_file_with_retry(part);
        }
    }

    pub(super) fn cleanup_outgoing_meta(&self) {
        self.fx.crossfade_active.store(false, Ordering::Release);
        self.fx.reset_crossfade_ceiling();
        let outgoing = lock_unpoisoned(&self.outgoing_meta).take();
        if let Some(out) = outgoing {
            self.dispose_outgoing_meta(out);
        }
        if let Some(bus) = self.current_deck_bus() {
            bus.drain_reclaimed();
        }
        self.fx.prune_dead_reverb_slots();
        self.fx.prune_dead_pitch_slots();
        self.fx.reverb_exchange.drain_reclaimed();
        self.fx.pitch_reclaimer.drain_reclaimed();
    }

    fn cleanup_outgoing_if_arm(&self, arm_id: u64) {
        let outgoing = {
            let mut guard = lock_unpoisoned(&self.outgoing_meta);
            if guard.as_ref().is_some_and(|o| o.arm_id == arm_id) {
                guard.take()
            } else {
                None
            }
        };
        if let Some(out) = outgoing {
            self.dispose_outgoing_meta(out);
            self.fx.prune_dead_reverb_slots();
            self.fx.prune_dead_pitch_slots();
            self.fx.reverb_exchange.drain_reclaimed();
            self.fx.pitch_reclaimer.drain_reclaimed();
            self.notify_hidden_trim(Duration::from_secs(HIDDEN_POST_CROSSFADE_TRIM_SECS));
        }
    }

    pub(super) fn has_outgoing_or_armed(&self) -> bool {
        if lock_unpoisoned(&self.outgoing_meta).is_some() {
            return true;
        }
        if let Some(bus) = self.current_deck_bus() {
            if bus.has_outgoing_or_tail() || bus.has_armed() {
                return true;
            }
        }
        matches!(
            *lock_unpoisoned(&self.prefetch),
            PrefetchState::PreWarming { .. } | PrefetchState::Armed(_)
        )
    }

    pub(super) fn clear_prefetch(&self) {
        let prev = std::mem::replace(&mut *lock_unpoisoned(&self.prefetch), PrefetchState::Idle);
        match prev {
            PrefetchState::Loading { cancel, gate, .. } => {
                cancel.store(true, Ordering::Release);
                if let Some(g) = gate {
                    g.cancel();
                }
                self.load_gen_notify.notify_waiters();
            }
            PrefetchState::PreWarming { cancel, .. } => {
                cancel.store(true, Ordering::Release);
                self.load_gen_notify.notify_waiters();
            }
            PrefetchState::Ready(prep) => {
                self.discard_active_source(prep.source);
            }
            PrefetchState::Armed(meta) => {
                let expected_primary = lock_unpoisoned(&self.player)
                    .as_ref()
                    .and_then(ManagedPlayer::deck_id);
                if let Some(bus) = self.current_deck_bus() {
                    bus.cancel_transition(expected_primary, Some(meta.deck_id));
                }
                self.discard_active_source(meta.prep.source);
            }
            PrefetchState::Idle | PrefetchState::Failed { .. } => {}
        }
    }

    /// Invalidates any pending armed trigger deadline when playback speed changes so the
    /// watcher immediately re-arms Deck B with an updated `trigger_at_out_frame` matching
    /// the new song-position rate (while keeping Pause clock freeze behavior untouched).
    pub(super) fn reschedule_armed_for_speed_change(&self) {
        // Snapshot player/bus BEFORE acquiring `next_track_hint -> prefetch` to avoid nesting
        // locks across domains; `cancel_transition_targeted_no_drain` is strictly lock-free.
        let expected_primary = lock_unpoisoned(&self.player)
            .as_ref()
            .and_then(ManagedPlayer::deck_id);
        let bus = self.current_deck_bus();
        let (notify_load_gen, bus_signalled, discarded, wake_needed) = {
            let hint_guard = lock_unpoisoned(&self.next_track_hint);
            let mut pf = lock_unpoisoned(&self.prefetch);
            match &*pf {
                PrefetchState::PreWarming { cancel, .. } => {
                    // Keep `PreWarming` slot reserved until the worker finishes releasing or
                    // re-queueing `prep`, preventing a race against `get_live().is_some()`.
                    cancel.store(true, Ordering::Release);
                    (true, false, None, false)
                }
                PrefetchState::Armed(_) => {
                    if let PrefetchState::Armed(meta) =
                        std::mem::replace(&mut *pf, PrefetchState::Idle)
                    {
                        // Enqueue targeted cancel BEFORE publishing `PrefetchState::Ready` so
                        // FIFO command ordering guarantees RT cancels `meta.deck_id` before any
                        // subsequent watcher re-arm, while never exposing a transient `Idle`.
                        if let Some(ref b) = bus {
                            b.cancel_transition_targeted_no_drain(expected_primary, meta.deck_id);
                        }
                        let hint_still_matches = hint_guard.as_ref().is_some_and(|h| {
                            h.track_id == meta.prep.hint.track_id
                                && h.queue_index == meta.prep.hint.queue_index
                                && (meta.prep.source.cached_path.is_some()
                                    || h.prefer_hq == meta.prep.hint.prefer_hq)
                        });
                        let gens_still_valid = self.transition_gen.load(Ordering::Acquire)
                            == meta.my_tgen
                            && self.load_gen.load(Ordering::Acquire) == meta.expected_lgen;
                        if hint_still_matches && gens_still_valid {
                            *pf = PrefetchState::Ready(Box::new(meta.prep));
                            (false, true, None, true)
                        } else {
                            (false, true, Some(meta.prep), false)
                        }
                    } else {
                        (false, false, None, false)
                    }
                }
                _ => (false, false, None, false),
            }
        };
        if notify_load_gen {
            self.load_gen_notify.notify_waiters();
        }
        if bus_signalled {
            if let Some(ref b) = bus {
                b.drain_reclaimed();
            }
        }
        if let Some(unused) = discarded {
            self.discard_active_source(unused.source);
        }
        if wake_needed {
            self.wake_watcher();
        }
    }

    pub(super) fn cancel_transitions(&self, restore_active_player: bool) {
        self.transition_gen.fetch_add(1, Ordering::AcqRel);
        self.crossfade_wake.notify_waiters();
        self.fade_in_gain_bits
            .store(1.0f32.to_bits(), Ordering::Release);
        let nudge = lock_unpoisoned(&self.fade_in_nudge).take();
        if let Some(nudge) = nudge {
            nudge.store(1.0f32.to_bits(), Ordering::Release);
        }
        *lock_unpoisoned(&self.automix_badge) = None;
        let armed_deck_id = match &*lock_unpoisoned(&self.prefetch) {
            PrefetchState::Armed(m) => Some(m.deck_id),
            _ => None,
        };
        let expected_primary = lock_unpoisoned(&self.player)
            .as_ref()
            .and_then(ManagedPlayer::deck_id);
        if let Some(bus) = self.current_deck_bus() {
            // Immediately flushes any armed deck, outgoing deck, Echo-Out tail, and restores
            // `expected_primary` if an uncommitted Deck B just promoted (RT clears
            // `pending_transition_commit` strictly AFTER applying the restore/retire).
            bus.cancel_transition(expected_primary, armed_deck_id);
            bus.drain_reclaimed();
        }
        self.cleanup_outgoing_meta();
        self.clear_prefetch();
        if restore_active_player {
            let vol = perceptual_volume_gain(*lock_unpoisoned(&self.volume));
            if let Some(ref p) = *lock_unpoisoned(&self.player) {
                p.set_smooth_gain(vol);
            }
        }
    }

    /// Drains lock-free `DeckEvent`s and off-RT reclaim items from `DjDeckBusSource`.
    /// Returns `true` if a sample-accurate transition was just committed to `self.active`.
    pub(super) fn poll_deck_bus_events_and_reclaim(&self) -> bool {
        let Some(bus) = self.current_deck_bus() else {
            return false;
        };
        bus.drain_reclaimed();
        let events = bus.drain_events();
        let mut started_any = false;
        for ev in events {
            match ev {
                DeckEvent::TransitionStarted { arm_id, deck_id } => {
                    if self.on_deck_transition_started(arm_id, deck_id, bus.clone()) {
                        started_any = true;
                        bus.clear_pending_transition_commit();
                    }
                }
                DeckEvent::OutgoingFinished { arm_id } => {
                    self.cleanup_outgoing_if_arm(arm_id);
                }
            }
        }
        started_any
    }

    /// Commits a sample-accurate handoff triggered inside `DjDeckBusSource` into `AudioEngine`
    /// state under strict global lock order `active -> player -> outgoing_meta`.
    fn on_deck_transition_started(
        &self,
        arm_id: u64,
        deck_id: u64,
        bus: crate::audio::dj_mix::deck_bus::DeckBusHandle,
    ) -> bool {
        let meta = {
            let mut pf = lock_unpoisoned(&self.prefetch);
            let matches = matches!(
                &*pf,
                PrefetchState::Armed(m) if m.arm_id == arm_id && m.deck_id == deck_id
            );
            if matches {
                match std::mem::replace(&mut *pf, PrefetchState::Idle) {
                    PrefetchState::Armed(m) => Some(*m),
                    _ => None,
                }
            } else {
                None
            }
        };
        let Some(mut meta) = meta else {
            return false;
        };

        let next_track_id = meta.prep.hint.track_id;
        let next_queue_index = meta.prep.hint.queue_index;
        let next_quality = meta.prep.quality;
        let next_dur = meta.prep.source.duration_secs;
        let next_report_client = meta.prep.source.client.clone();
        let fade_secs = meta.prep.plan.fade_secs;
        let matched_bpm = meta.prep.plan.matched_bpm;
        let beat_matched = meta.prep.plan.beat_matched;
        let applied_seek = meta.applied_seek;

        let new_managed = ManagedPlayer::from_deck_bus(
            bus.clone(),
            deck_id,
            meta.underflow_tracker.take(),
            meta.io_faulted.take(),
        );

        let mut stale_outgoing: Option<OutgoingMetadata> = None;
        let new_gen = {
            let mut active_guard = lock_unpoisoned(&self.active);
            let mut player_guard = lock_unpoisoned(&self.player);
            let live_epoch_ok = meta.opened_live_epoch.is_none_or(|ep| {
                meta.prep
                    .source
                    .live
                    .as_ref()
                    .is_none_or(|l| l.reset_epoch() == ep)
            });
            let still_valid = live_epoch_ok
                && self.transition_gen.load(Ordering::Acquire) == meta.my_tgen
                && !self.device_error.load(Ordering::Acquire);
            let bumped = if still_valid {
                self.load_gen
                    .compare_exchange(
                        meta.expected_lgen,
                        meta.expected_lgen.wrapping_add(1),
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .ok()
                    .map(|prev| prev.wrapping_add(1))
            } else {
                None
            };
            let Some(next_gen) = bumped else {
                let expected_primary = player_guard.as_ref().and_then(ManagedPlayer::deck_id);
                drop(player_guard);
                drop(active_guard);
                // Restore Deck A if Deck B promoted on RT right before a settings/reset race,
                // or retire orphaned Deck B cleanly without killing a newer unrelated primary.
                bus.cancel_transition(expected_primary, Some(deck_id));
                self.discard_active_source(meta.prep.source);
                return false;
            };

            self.suppress_ended();
            let _old_player = player_guard.replace(new_managed);
            self.player_mixer_gen
                .store(meta.used_mgen, Ordering::Release);
            let old_active = active_guard.replace(meta.prep.source);
            self.active_load_gen.store(next_gen, Ordering::Release);

            if let Some(a) = old_active {
                let mut out_guard = lock_unpoisoned(&self.outgoing_meta);
                stale_outgoing = out_guard.replace(OutgoingMetadata {
                    arm_id,
                    part_path: a.part_path,
                    live: a.live,
                    download_cancel: a.download_cancel,
                    download_abort: a.download_abort,
                    prefetch_gate: a.prefetch_gate,
                });
            }
            next_gen
        };

        if let Some(stale) = stale_outgoing {
            self.dispose_outgoing_meta(stale);
        }

        lock_unpoisoned(&self.position_clock).reset(applied_seek);
        *lock_unpoisoned(&self.ab_loop) = None;
        self.has_track.store(true, Ordering::Release);
        self.ended_notified.store(false, Ordering::Relaxed);
        *lock_unpoisoned(&self.automix_badge) = Some(AutoMixBadge {
            active_until: Instant::now() + Duration::from_secs_f32(fade_secs.max(1.0) + 1.5),
            bpm: matched_bpm,
            beat_matched,
        });

        if let Some(report_client) = next_report_client {
            self.spawn_play_report(
                report_client,
                next_track_id,
                next_dur,
                new_gen,
                !meta.from_cache,
            );
        }

        if self.window_hidden.load(Ordering::Acquire) {
            if let Some(ref tx) = *lock_unpoisoned(&self.bg_tx) {
                let _ = tx.send(BgAction::TrackCrossfaded {
                    queue_index: next_queue_index,
                    track_id: next_track_id,
                    generation: new_gen,
                    quality: next_quality,
                });
            }
        } else {
            let _ = self.event_tx.send(AppEvent::TrackCrossfaded {
                queue_index: next_queue_index,
                track_id: next_track_id,
                generation: new_gen,
                quality: next_quality,
            });
            (self.repaint_notify)();
        }

        true
    }

    pub(super) fn check_transition_watcher(&self, song_pos_secs: f64) {
        let mode = TransitionMode::from_u8(self.transition_mode.load(Ordering::Acquire));
        let partial_on = self.partial_prefetch_enabled.load(Ordering::Acquire);
        let transition_enabled = mode != TransitionMode::Off;
        if !transition_enabled && !partial_on {
            return;
        }
        let sleep_end_of_track = matches!(
            *lock_unpoisoned(&self.sleep_timer),
            Some(SleepTimerState::EndOfTrack)
        );
        let has_ab_loop = matches!(*lock_unpoisoned(&self.ab_loop), Some((_, Some(_))));
        if sleep_end_of_track || has_ab_loop {
            return;
        }

        let fade_secs = f32::from_bits(self.transition_secs_bits.load(Ordering::Acquire));
        let Some((active_id, active_dur, active_cached)) = ({
            lock_unpoisoned(&self.active)
                .as_ref()
                .map(|a| (a.track_id, a.duration_secs, a.cached_path.clone()))
        }) else {
            return;
        };
        if !active_dur.is_finite() || active_dur <= 1.0 {
            return;
        }
        let remaining = (active_dur - song_pos_secs).max(0.0);
        let has_outgoing_or_armed = self.has_outgoing_or_armed();
        let loading_gen = self.loading_gen.load(Ordering::Acquire);

        // Stage B: Pre-warm Deck B ~1.5 s ahead of `out_trigger_remaining_secs` and arm
        // sample-accurate trigger inside `DjDeckBusSource` (only when transitions are ON).
        if transition_enabled && active_dur >= MIN_TRACK_SECS_FOR_TRANSITION {
            let prewarm_ready: Option<(Box<PreparedNext>, Arc<AtomicBool>)> = {
                let mut pf = lock_unpoisoned(&self.prefetch);
                match &*pf {
                    PrefetchState::Ready(prep)
                        if !has_outgoing_or_armed
                            && loading_gen == 0
                            && remaining
                                <= prep.plan.out_trigger_remaining_secs + PREWARM_LEAD_SECS =>
                    {
                        let cancel = Arc::new(AtomicBool::new(false));
                        let track_id = prep.hint.track_id;
                        let queue_index = prep.hint.queue_index;
                        let prefer_hq = prep.hint.prefer_hq;
                        match std::mem::replace(
                            &mut *pf,
                            PrefetchState::PreWarming {
                                track_id,
                                queue_index,
                                prefer_hq,
                                cancel: cancel.clone(),
                            },
                        ) {
                            PrefetchState::Ready(p) => Some((p, cancel)),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            };
            if let Some((prep, prewarm_cancel)) = prewarm_ready {
                self.prewarm_and_arm_transition(*prep, active_dur, prewarm_cancel);
                return;
            }
        }

        // Stage A: Arm Partial Prefetch (~22 s / 512–768 KiB) once settled >= 5 s or near end.
        // Works even when `TransitionMode::Off` for instant 0-ms Next / gapless start!
        if can_arm_partial_prefetch(
            partial_on,
            transition_enabled,
            song_pos_secs,
            remaining,
            fade_secs,
            has_outgoing_or_armed,
            loading_gen,
        ) {
            let cancel = Arc::new(AtomicBool::new(false));
            let gate = Arc::new(PrefetchGate::new());
            // Hold `next_track_hint` across `prefetch` (strict `next_track_hint -> prefetch`
            // order) so a concurrent `set_next_track_hint` cannot replace the hint before
            // `Loading` is installed.
            let hint = {
                let hint_guard = lock_unpoisoned(&self.next_track_hint);
                let Some(hint) = hint_guard.clone() else {
                    return;
                };
                let mut pf = lock_unpoisoned(&self.prefetch);
                if !matches!(*pf, PrefetchState::Idle) {
                    return;
                }
                *pf = PrefetchState::Loading {
                    track_id: hint.track_id,
                    queue_index: hint.queue_index,
                    prefer_hq: hint.prefer_hq,
                    cancel: cancel.clone(),
                    gate: Some(gate.clone()),
                };
                hint
            };
            let active_cached_path = if crate::local::is_local_track_id(active_id) {
                active_cached.or_else(|| self.local_paths.resolve(active_id))
            } else {
                active_cached.or_else(|| self.cache.resolve_valid_cached(active_id))
            };
            self.spawn_prefetch_task(
                hint,
                active_dur,
                active_cached_path,
                mode,
                fade_secs,
                cancel,
                gate,
            );
        }
    }

    fn clear_prewarming_if_matches(&self, cancel_tok: &Arc<AtomicBool>) {
        let mut pf = lock_unpoisoned(&self.prefetch);
        if matches!(
            *pf,
            PrefetchState::PreWarming { ref cancel, .. } if Arc::ptr_eq(cancel, cancel_tok)
        ) {
            *pf = PrefetchState::Idle;
        }
    }

    /// Either bounces `PrefetchState::PreWarming -> Ready` atomically under
    /// `next_track_hint -> prefetch` (when cancelled solely by a speed change while the hint
    /// and generations still match) OR discards `prep.source` strictly BEFORE releasing
    /// `PreWarming -> Idle` so `LIVE_DOWNLOADS` unregisters before any watcher retry.
    fn bounce_or_discard_prewarming(
        &self,
        prewarm_cancel: &Arc<AtomicBool>,
        prep: PreparedNext,
        my_tgen: u64,
        expected_lgen: u64,
        allow_bounce_to_ready: bool,
    ) {
        let gens_and_device_ok = self.transition_gen.load(Ordering::Acquire) == my_tgen
            && self.load_gen.load(Ordering::Acquire) == expected_lgen
            && !self.device_error.load(Ordering::Acquire);
        if allow_bounce_to_ready && gens_and_device_ok {
            let unused = {
                let hint_guard = lock_unpoisoned(&self.next_track_hint);
                let hint_still_matches = hint_guard.as_ref().is_some_and(|h| {
                    h.track_id == prep.hint.track_id
                        && h.queue_index == prep.hint.queue_index
                        && (prep.source.cached_path.is_some() || h.prefer_hq == prep.hint.prefer_hq)
                });
                let mut pf = lock_unpoisoned(&self.prefetch);
                let still_prewarming = matches!(
                    &*pf,
                    PrefetchState::PreWarming { cancel: cur, .. } if Arc::ptr_eq(cur, prewarm_cancel)
                );
                if still_prewarming
                    && hint_still_matches
                    && self.transition_gen.load(Ordering::Acquire) == my_tgen
                    && self.load_gen.load(Ordering::Acquire) == expected_lgen
                {
                    *pf = PrefetchState::Ready(Box::new(prep));
                    None
                } else {
                    Some(prep)
                }
            };
            if let Some(discarded) = unused {
                self.discard_active_source(discarded.source);
                self.clear_prewarming_if_matches(prewarm_cancel);
            } else {
                self.wake_watcher();
            }
            return;
        }
        self.discard_active_source(prep.source);
        self.clear_prewarming_if_matches(prewarm_cancel);
        if gens_and_device_ok {
            self.wake_watcher();
        }
    }

    fn clear_loading_if_matches(&self, cancel: &Arc<AtomicBool>) {
        let mut pf = lock_unpoisoned(&self.prefetch);
        if matches!(
            &*pf,
            PrefetchState::Loading { cancel: cur, .. } if Arc::ptr_eq(cur, cancel)
        ) {
            *pf = PrefetchState::Idle;
        }
    }

    fn clear_prefetch_if_cancelled_or_stale(
        &self,
        cancel: &Arc<AtomicBool>,
        expected_load_gen: u64,
    ) -> bool {
        if cancel.load(Ordering::Acquire)
            || self.load_gen.load(Ordering::Acquire) != expected_load_gen
        {
            self.clear_loading_if_matches(cancel);
            return true;
        }
        false
    }

    fn set_prefetch_failed_if_loading(
        &self,
        cancel: &Arc<AtomicBool>,
        track_id: u64,
        queue_index: usize,
        prefer_hq: bool,
    ) {
        let mut pf = lock_unpoisoned(&self.prefetch);
        if matches!(
            &*pf,
            PrefetchState::Loading { cancel: cur, .. } if Arc::ptr_eq(cur, cancel)
        ) {
            if cancel.load(Ordering::Acquire) {
                *pf = PrefetchState::Idle;
            } else {
                *pf = PrefetchState::Failed {
                    track_id,
                    queue_index,
                    prefer_hq,
                };
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_prefetch_task(
        &self,
        hint: PrefetchTrackHint,
        out_dur_secs: f64,
        out_cached_path: Option<PathBuf>,
        mode: TransitionMode,
        fade_secs: f32,
        cancel: Arc<AtomicBool>,
        gate: Arc<PrefetchGate>,
    ) {
        let engine = self.clone();
        let expected_load_gen = self.load_gen.load(Ordering::Acquire);
        let fallback_in_dur = (hint.duration_hint_ms as f64 / 1000.0).max(0.0);
        let key_lock_default = self.automix_key_lock.load(Ordering::Acquire);
        let custom_spec = lock_unpoisoned(&self.next_transition_override).clone();

        self.rt.spawn(async move {
            if engine.clear_prefetch_if_cancelled_or_stale(&cancel, expected_load_gen) {
                gate.cancel();
                return;
            }

            let is_local_in =
                hint.local_path.is_some() || crate::local::is_local_track_id(hint.track_id);
            let local_in_path = hint
                .local_path
                .clone()
                .or_else(|| engine.local_paths.resolve(hint.track_id));
            let probe_cache = engine.cache.clone();
            let probe_track_id = hint.track_id;
            let probe_prefer_hq = hint.prefer_hq;
            let Ok((mut in_cached_path, mut in_quality)) = tokio::task::spawn_blocking(move || {
                if is_local_in {
                    let valid_local =
                        local_in_path.filter(|p| crate::local::is_safe_regular_audio_file(p));
                    let quality = valid_local
                        .as_deref()
                        .map(crate::local::stream_quality_for_local_path)
                        .unwrap_or(StreamQuality::LocalMp3);
                    (valid_local, quality)
                } else {
                    let cached = probe_cache.resolve_valid_cached(probe_track_id);
                    let quality = if cached.is_some() {
                        probe_cache.read_quality(probe_track_id)
                    } else if probe_prefer_hq {
                        StreamQuality::Hq256
                    } else {
                        StreamQuality::Standard
                    };
                    (cached, quality)
                }
            })
            .await
            else {
                gate.cancel();
                engine.set_prefetch_failed_if_loading(
                    &cancel,
                    hint.track_id,
                    hint.queue_index,
                    hint.prefer_hq,
                );
                return;
            };
            if engine.clear_prefetch_if_cancelled_or_stale(&cancel, expected_load_gen) {
                gate.cancel();
                return;
            }
            if is_local_in && in_cached_path.is_none() {
                gate.cancel();
                engine.set_prefetch_failed_if_loading(
                    &cancel,
                    hint.track_id,
                    hint.queue_index,
                    hint.prefer_hq,
                );
                return;
            }

            let mut in_part_path: Option<PathBuf> = None;
            let mut in_live: Option<Arc<LiveDownload>> = None;
            let mut in_dl_abort: Option<tokio::task::AbortHandle> = None;
            let mut in_gate: Option<Arc<PrefetchGate>> = None;
            let mut in_dur_secs = fallback_in_dur;
            let mut prefix_written_bytes = 0u64;

            if in_cached_path.is_none() {
                if get_live(hint.track_id).is_some() {
                    gate.cancel();
                    engine.set_prefetch_failed_if_loading(
                        &cancel,
                        hint.track_id,
                        hint.queue_index,
                        hint.prefer_hq,
                    );
                    return;
                }
                let seq = engine.prefetch_part_seq.fetch_add(1, Ordering::Relaxed);
                let part_path = engine
                    .cache
                    .part_path(hint.track_id, 1_000_000_000_000 + seq);
                let final_path = engine.cache.track_path(hint.track_id);
                let live_guard = register_live(hint.track_id, part_path.clone());
                let live_ref = live_guard.live.clone();
                let sink_part = part_path.clone();
                let sink_live = live_ref.clone();
                let sink_gate = gate.clone();
                let Ok(Ok(dl_sink)) = tokio::task::spawn_blocking(move || {
                    DiskStreamSink::create_with_gate(sink_part, sink_live, Some(sink_gate))
                })
                .await
                else {
                    gate.cancel();
                    drop(live_guard);
                    engine.remove_part_file_with_retry(part_path);
                    engine.set_prefetch_failed_if_loading(
                        &cancel,
                        hint.track_id,
                        hint.queue_index,
                        hint.prefer_hq,
                    );
                    return;
                };
                if engine.clear_prefetch_if_cancelled_or_stale(&cancel, expected_load_gen) {
                    gate.cancel();
                    drop(dl_sink);
                    drop(live_guard);
                    engine.remove_part_file_with_retry(part_path);
                    return;
                }
                let dl_sink = Arc::new(dl_sink);

                let dl_client = hint.client.clone();
                let dl_final = final_path.clone();
                let dl_part = part_path.clone();
                let dl_engine = engine.clone();
                let dl_cache = engine.cache.clone();
                let dl_active = engine.active.clone();
                let dl_prefetch = engine.prefetch.clone();
                let dl_cancel = cancel.clone();
                let dl_live_check = live_ref.clone();
                let dl_track_id = hint.track_id;
                let dl_prefer_hq = hint.prefer_hq;
                let dl_cache_limit = hint.cache_limit_mb;

                let mut dl_task = tokio::spawn(async move {
                    let res = dl_client
                        .stream_track_from_offset(
                            dl_track_id,
                            dl_prefer_hq,
                            0.0,
                            fallback_in_dur,
                            dl_sink.as_ref(),
                        )
                        .await;
                    match res {
                        Ok(outcome) => {
                            if dl_cancel.load(Ordering::Acquire) {
                                drop(dl_sink);
                                drop(live_guard);
                                let _ = tokio::fs::remove_file(&dl_part).await;
                                return Err("Prefetch cancelled".to_string());
                            }
                            let complete = outcome.is_complete_from_zero;
                            let quality = outcome.quality;
                            let final_for_fin = dl_final.clone();
                            let cache_for_fin = dl_cache.clone();
                            let cancel_for_fin = dl_cancel.clone();
                            let fin_res = tokio::task::spawn_blocking(move || {
                                finalize_stream_download(
                                    dl_sink.as_ref(),
                                    live_guard,
                                    complete,
                                    &final_for_fin,
                                    Some(cancel_for_fin.as_ref()),
                                    Some((&cache_for_fin, dl_track_id, quality)),
                                )
                            })
                            .await
                            .map_err(|e| format!("Prefetch finalize join failed: {e}"))
                            .and_then(|r| r);
                            match fin_res {
                                Ok(false) => {
                                    let _ = tokio::fs::remove_file(&dl_part).await;
                                    return Err("Prefetch cancelled".to_string());
                                }
                                Err(err) => {
                                    let _ = tokio::fs::remove_file(&dl_part).await;
                                    dl_engine.clear_promoted_reset_on_error(
                                        dl_track_id,
                                        &dl_live_check,
                                        Some(dl_part.as_path()),
                                        &err,
                                    );
                                    return Err(err);
                                }
                                Ok(true) => {}
                            }
                            let is_preview_dl = outcome.quality == StreamQuality::Preview
                                || dl_live_check.is_preview();
                            let resolved_dur = outcome
                                .resolved_duration_secs
                                .unwrap_or(0.0)
                                .max(dl_live_check.resolved_duration_secs().unwrap_or(0.0));
                            let live_epoch_now = dl_live_check.reset_epoch();

                            let (active_tid, promoted_rebuild) = {
                                let mut active_guard = lock_unpoisoned(&dl_active);
                                let player_guard = lock_unpoisoned(&dl_engine.player);
                                if let Some(ref mut act) = *active_guard {
                                    let matches_live = act.track_id == dl_track_id
                                        && act
                                            .live
                                            .as_ref()
                                            .is_some_and(|l| Arc::ptr_eq(l, &dl_live_check));
                                    let rebuild = if matches_live
                                        && act.live_reset_epoch != live_epoch_now
                                    {
                                        let expected_lgen =
                                            dl_engine.load_gen.load(Ordering::Acquire);
                                        let active_lgen =
                                            dl_engine.active_load_gen.load(Ordering::Acquire);
                                        if expected_lgen != 0 && active_lgen == expected_lgen {
                                            let expected_sgen =
                                                dl_engine.seek_gen.load(Ordering::Acquire);
                                            let was_paused = player_guard
                                                .as_ref()
                                                .is_some_and(|p| p.is_paused());
                                            let resume_pos =
                                                lock_unpoisoned(&dl_engine.position_clock)
                                                    .song_secs;
                                            let mut meta = act.clone();
                                            meta.cached_path = complete.then(|| dl_final.clone());
                                            meta.part_path = (!complete).then(|| dl_part.clone());
                                            meta.live = None;
                                            meta.live_reset_epoch = 0;
                                            meta.download_cancel = None;
                                            meta.download_abort = None;
                                            meta.prefetch_gate = None;
                                            if is_preview_dl {
                                                meta.duration_secs = if resolved_dur > 0.0 {
                                                    resolved_dur
                                                } else {
                                                    30.0
                                                };
                                            } else if resolved_dur > meta.duration_secs {
                                                meta.duration_secs = resolved_dur;
                                            }
                                            Some((
                                                expected_lgen,
                                                expected_sgen,
                                                meta,
                                                resume_pos,
                                                was_paused,
                                            ))
                                        } else {
                                            if complete {
                                                act.cached_path = Some(dl_final.clone());
                                                act.part_path = None;
                                            }
                                            act.live = None;
                                            act.live_reset_epoch = 0;
                                            act.download_cancel = None;
                                            act.download_abort = None;
                                            act.prefetch_gate = None;
                                            None
                                        }
                                    } else {
                                        if matches_live && complete {
                                            act.cached_path = Some(dl_final.clone());
                                            act.part_path = None;
                                            act.live = None;
                                            act.live_reset_epoch = 0;
                                            act.download_cancel = None;
                                            act.download_abort = None;
                                            act.prefetch_gate = None;
                                            if is_preview_dl {
                                                act.duration_secs = if resolved_dur > 0.0 {
                                                    resolved_dur
                                                } else {
                                                    30.0
                                                };
                                            } else if resolved_dur > act.duration_secs {
                                                act.duration_secs = resolved_dur;
                                            }
                                        } else if matches_live && is_preview_dl {
                                            act.duration_secs = if resolved_dur > 0.0 {
                                                resolved_dur
                                            } else {
                                                30.0
                                            };
                                        }
                                        None
                                    };
                                    (Some(act.track_id), rebuild)
                                } else {
                                    (None, None)
                                }
                            };

                            if complete {
                                // Snapshot player/bus BEFORE locking `next_track_hint -> dl_prefetch`
                                // so stale-arm recovery transitions `Armed -> Ready` atomically
                                // without ever exposing a transient `Idle` state.
                                let expected_primary = lock_unpoisoned(&dl_engine.player)
                                    .as_ref()
                                    .and_then(ManagedPlayer::deck_id);
                                let bus = dl_engine.current_deck_bus();
                                let (bus_signalled, discarded, wake_needed) = {
                                    let hint_guard = lock_unpoisoned(&dl_engine.next_track_hint);
                                    let mut pf = lock_unpoisoned(&dl_prefetch);
                                    match *pf {
                                        PrefetchState::Ready(ref mut prep)
                                            if prep.hint.track_id == dl_track_id
                                                && prep.source.live.as_ref().is_some_and(|l| {
                                                    Arc::ptr_eq(l, &dl_live_check)
                                                }) =>
                                        {
                                            prep.source.cached_path = Some(dl_final.clone());
                                            prep.source.part_path = None;
                                            prep.source.live = None;
                                            prep.source.live_reset_epoch = 0;
                                            prep.source.download_abort = None;
                                            prep.source.prefetch_gate = None;
                                            (false, None, false)
                                        }
                                        PrefetchState::Armed(ref mut meta)
                                            if meta.prep.hint.track_id == dl_track_id
                                                && meta.prep.source.live.as_ref().is_some_and(
                                                    |l| Arc::ptr_eq(l, &dl_live_check),
                                                ) =>
                                        {
                                            let epoch_mismatch =
                                                meta.opened_live_epoch.is_some_and(|ep| {
                                                    dl_live_check.reset_epoch() != ep
                                                });
                                            meta.prep.source.cached_path = Some(dl_final.clone());
                                            meta.prep.source.part_path = None;
                                            meta.prep.source.live = None;
                                            meta.prep.source.live_reset_epoch = 0;
                                            meta.prep.source.download_abort = None;
                                            meta.prep.source.prefetch_gate = None;
                                            if epoch_mismatch {
                                                if let PrefetchState::Armed(stale_meta) =
                                                    std::mem::replace(&mut *pf, PrefetchState::Idle)
                                                {
                                                    if let Some(ref b) = bus {
                                                        b.cancel_transition_targeted_no_drain(
                                                            expected_primary,
                                                            stale_meta.deck_id,
                                                        );
                                                    }
                                                    let hint_still_matches =
                                                        hint_guard.as_ref().is_some_and(|h| {
                                                            h.track_id
                                                                == stale_meta.prep.hint.track_id
                                                                && h.queue_index
                                                                    == stale_meta
                                                                        .prep
                                                                        .hint
                                                                        .queue_index
                                                        });
                                                    let gens_still_valid = dl_engine
                                                        .transition_gen
                                                        .load(Ordering::Acquire)
                                                        == stale_meta.my_tgen
                                                        && dl_engine
                                                            .load_gen
                                                            .load(Ordering::Acquire)
                                                            == stale_meta.expected_lgen;
                                                    if hint_still_matches && gens_still_valid {
                                                        *pf = PrefetchState::Ready(Box::new(
                                                            stale_meta.prep,
                                                        ));
                                                        (true, None, true)
                                                    } else {
                                                        (true, Some(stale_meta.prep), false)
                                                    }
                                                } else {
                                                    (false, None, false)
                                                }
                                            } else {
                                                (false, None, false)
                                            }
                                        }
                                        _ => (false, None, false),
                                    }
                                };
                                if bus_signalled {
                                    if let Some(ref b) = bus {
                                        b.drain_reclaimed();
                                    }
                                }
                                if let Some(unused) = discarded {
                                    dl_engine.discard_active_source(unused.source);
                                }
                                if wake_needed {
                                    dl_engine.wake_watcher();
                                }
                                tokio::task::spawn_blocking(move || {
                                    let mut protected = [dl_track_id, dl_track_id];
                                    let count = if let Some(active_id) =
                                        active_tid.filter(|&id| id != dl_track_id)
                                    {
                                        protected[1] = active_id;
                                        2
                                    } else {
                                        1
                                    };
                                    dl_cache.enforce_limit_preserving(
                                        dl_cache_limit,
                                        &protected[..count],
                                    );
                                });
                            }

                            if let Some((
                                expected_lgen,
                                expected_sgen,
                                mut meta,
                                resume_pos,
                                was_paused,
                            )) = promoted_rebuild
                            {
                                let rebuild_eng = dl_engine.clone();
                                let decode_path = if complete {
                                    dl_final.clone()
                                } else {
                                    dl_part.clone()
                                };
                                let live_for_err = dl_live_check.clone();
                                let live_origin = dl_live_check.start_offset_secs();
                                let seek_to = compute_fallback_seek_target(
                                    complete,
                                    false,
                                    true,
                                    0.0,
                                    resume_pos,
                                    live_origin,
                                );
                                dl_engine.rt.spawn(async move {
                                    let eng_blocking = rebuild_eng.clone();
                                    let path_blocking = decode_path.clone();
                                    let built = tokio::task::spawn_blocking(move || {
                                        eng_blocking
                                            .build_deck_from_file_with_params(
                                                &path_blocking,
                                                seek_to,
                                                None,
                                                false,
                                                false,
                                            )
                                            .map_err(CachedOpenError::into_message)
                                    })
                                    .await
                                    .map_err(|e| format!("Audio decode join failed: {e}"))
                                    .and_then(|r| r);
                                    match built {
                                        Ok((prepared, used_mgen)) => {
                                            let origin = if complete {
                                                prepared.applied_seek_secs
                                            } else {
                                                live_origin + prepared.applied_seek_secs
                                            };
                                            meta.base_offset_secs = origin;
                                            if let Some(d) = prepared.duration_secs {
                                                if is_preview_dl || live_for_err.is_preview() {
                                                    meta.duration_secs = d;
                                                } else {
                                                    meta.duration_secs = meta.duration_secs.max(d);
                                                }
                                            }
                                            let _ = rebuild_eng.commit_replacement_deck(
                                                expected_lgen,
                                                Some(expected_sgen),
                                                prepared,
                                                meta,
                                                origin,
                                                used_mgen,
                                                was_paused,
                                            );
                                        }
                                        Err(err) => {
                                            let removed_part = if !complete {
                                                let p = decode_path.clone();
                                                rebuild_eng
                                                    .remove_part_file_with_retry(decode_path);
                                                Some(p)
                                            } else {
                                                None
                                            };
                                            rebuild_eng.clear_promoted_reset_on_error(
                                                dl_track_id,
                                                &live_for_err,
                                                removed_part.as_deref(),
                                                &err,
                                            );
                                        }
                                    }
                                });
                            }
                            Ok(outcome)
                        }
                        Err(e) => {
                            drop(dl_sink);
                            drop(live_guard);
                            let _ = tokio::fs::remove_file(&dl_part).await;
                            dl_engine.clear_promoted_reset_on_error(
                                dl_track_id,
                                &dl_live_check,
                                Some(dl_part.as_path()),
                                &e,
                            );
                            Err(e)
                        }
                    }
                });
                let dl_abort = dl_task.abort_handle();

                // Event-driven wait for prefix ready (`~22 s` / `512–768 KiB`) OR short-track
                // completion, bounded by an 8-second stall watchdog (eliminates unbounded hang).
                let mut dl_finished_ok = None;
                let mut dl_failed = false;
                let mut last_written = 0u64;
                let mut stall_deadline = tokio::time::Instant::now()
                    + Duration::from_secs(PARTIAL_PREFETCH_STALL_TIMEOUT_SECS);
                loop {
                    let cancel_notified = engine.load_gen_notify.notified();
                    tokio::pin!(cancel_notified);
                    cancel_notified.as_mut().enable();
                    let live_notified = live_ref.notified();
                    tokio::pin!(live_notified);
                    live_notified.as_mut().enable();

                    if cancel.load(Ordering::Acquire)
                        || engine.load_gen.load(Ordering::Acquire) != expected_load_gen
                        || live_ref.is_aborted()
                    {
                        gate.cancel();
                        live_ref.abort();
                        dl_task.abort();
                        engine.remove_part_file_with_retry(part_path);
                        engine.clear_loading_if_matches(&cancel);
                        return;
                    }
                    let cur_written = live_ref.written();
                    if cur_written > last_written {
                        last_written = cur_written;
                        stall_deadline = tokio::time::Instant::now()
                            + Duration::from_secs(PARTIAL_PREFETCH_STALL_TIMEOUT_SECS);
                    }
                    if gate.is_prefix_ready() {
                        prefix_written_bytes = gate.prefix_bytes().max(cur_written);
                        break;
                    }
                    tokio::select! {
                        biased;
                        () = &mut cancel_notified => {}
                        ready = gate.wait_prefix_ready() => {
                            if ready {
                                prefix_written_bytes = gate.prefix_bytes().max(live_ref.written());
                                break;
                            }
                            dl_failed = true;
                            break;
                        }
                        res = &mut dl_task => {
                            match res {
                                Ok(Ok(outcome)) => {
                                    prefix_written_bytes =
                                        gate.prefix_bytes().max(live_ref.written());
                                    dl_finished_ok = Some(outcome);
                                }
                                _ => {
                                    dl_failed = true;
                                }
                            }
                            break;
                        }
                        () = &mut live_notified => {}
                        () = tokio::time::sleep_until(stall_deadline) => {
                            // If we already buffered enough for the active codec (48 KiB Opus /
                            // 96 KiB MP3/AAC) before stalling, still usable; otherwise fail cleanly.
                            let w = live_ref.written();
                            let is_opus = matches!(
                                live_ref.stream_quality(),
                                Some(StreamQuality::SqOpus | StreamQuality::LocalOpus)
                            );
                            if w >= codec_ready_bytes(is_opus) {
                                prefix_written_bytes = w;
                                break;
                            }
                            dl_failed = true;
                            break;
                        }
                    }
                }

                if dl_failed {
                    gate.cancel();
                    live_ref.abort();
                    dl_abort.abort();
                    engine.remove_part_file_with_retry(part_path);
                    engine.set_prefetch_failed_if_loading(
                        &cancel,
                        hint.track_id,
                        hint.queue_index,
                        hint.prefer_hq,
                    );
                    return;
                }

                if let Some(outcome) = dl_finished_ok {
                    in_quality = outcome.quality;
                    let resolved = outcome
                        .resolved_duration_secs
                        .or_else(|| live_ref.resolved_duration_secs());
                    if in_quality == StreamQuality::Preview || live_ref.is_preview() {
                        in_quality = StreamQuality::Preview;
                        in_dur_secs = resolved.unwrap_or(30.0);
                    } else if let Some(d) = resolved {
                        in_dur_secs = in_dur_secs.max(d);
                    }
                    if outcome.is_complete_from_zero {
                        in_cached_path = Some(final_path);
                    } else {
                        in_part_path = Some(part_path);
                    }
                } else {
                    if live_ref.is_preview() {
                        in_quality = StreamQuality::Preview;
                    } else if let Some(q) = live_ref.stream_quality() {
                        in_quality = q;
                    }
                    if in_quality == StreamQuality::Preview {
                        in_dur_secs = live_ref.resolved_duration_secs().unwrap_or(30.0);
                    } else if let Some(d) = live_ref.resolved_duration_secs() {
                        in_dur_secs = in_dur_secs.max(d);
                    }
                    in_part_path = Some(part_path);
                    in_live = Some(live_ref);
                    in_dl_abort = Some(dl_abort);
                    in_gate = Some(gate.clone());
                }
            }

            if engine.clear_prefetch_if_cancelled_or_stale(&cancel, expected_load_gen) {
                if let Some(g) = in_gate {
                    g.cancel();
                }
                if let Some(abort) = in_dl_abort {
                    abort.abort();
                }
                if let Some(live) = in_live {
                    live.abort();
                }
                if let Some(part) = in_part_path {
                    engine.remove_part_file_with_retry(part);
                }
                return;
            }

            let effective_in_dur = in_dur_secs.max(1.0);
            let out_p = out_cached_path.clone();
            let in_p = in_cached_path.clone();
            let in_part_for_analysis = in_part_path.clone();
            let effective_mode = if mode == TransitionMode::Off {
                TransitionMode::Crossfade
            } else {
                mode
            };
            let out_existing_static_gain = engine
                .current_deck_bus()
                .map_or(1.0, |b| b.primary_static_gain());
            let plan = tokio::task::spawn_blocking(move || {
                if effective_mode == TransitionMode::AutoMix || custom_spec.is_some() {
                    let out_win = out_p
                        .as_deref()
                        .and_then(|p| analyze_tail_rich(p, out_dur_secs));
                    // Analyze either the finalized/local file OR the flushed partial `.part` prefix!
                    let in_win = if let Some(p) = in_p.as_deref() {
                        analyze_head_rich(p)
                    } else if let Some(pp) = in_part_for_analysis.as_deref() {
                        analyze_head_prefix_rich(pp, prefix_written_bytes)
                    } else {
                        None
                    };
                    plan_smart_transition(
                        effective_mode,
                        fade_secs,
                        out_dur_secs,
                        effective_in_dur,
                        out_win.as_ref(),
                        in_win.as_ref(),
                        None,
                        None,
                        custom_spec.as_ref(),
                        key_lock_default,
                        out_existing_static_gain,
                    )
                } else {
                    plan_smart_transition(
                        effective_mode,
                        fade_secs,
                        out_dur_secs,
                        effective_in_dur,
                        None,
                        None,
                        None,
                        None,
                        None,
                        false,
                        out_existing_static_gain,
                    )
                }
            })
            .await
            .unwrap_or_else(|_| {
                plan_smart_transition(
                    TransitionMode::Crossfade,
                    fade_secs,
                    out_dur_secs,
                    effective_in_dur,
                    None,
                    None,
                    None,
                    None,
                    None,
                    false,
                    1.0,
                )
            });

            let mut pf = lock_unpoisoned(&engine.prefetch);
            let still_matching_loading = matches!(
                &*pf,
                PrefetchState::Loading { cancel: cur, .. } if Arc::ptr_eq(cur, &cancel)
            );
            if !still_matching_loading
                || cancel.load(Ordering::Acquire)
                || engine.load_gen.load(Ordering::Acquire) != expected_load_gen
            {
                if still_matching_loading {
                    *pf = PrefetchState::Idle;
                }
                drop(pf);
                if let Some(g) = in_gate {
                    g.cancel();
                }
                if let Some(abort) = in_dl_abort {
                    abort.abort();
                }
                if let Some(live) = in_live {
                    live.abort();
                }
                if let Some(part) = in_part_path {
                    engine.remove_part_file_with_retry(part);
                }
                return;
            }

            let source = ActiveSource {
                track_id: hint.track_id,
                cached_path: in_cached_path,
                is_local_file: is_local_in,
                part_path: in_part_path,
                duration_secs: effective_in_dur,
                base_offset_secs: plan.in_start_secs,
                prefer_hq: hint.prefer_hq,
                cache_limit_mb: hint.cache_limit_mb,
                client: Some(hint.client.clone()),
                live_reset_epoch: in_live.as_ref().map_or(0, |l| l.reset_epoch()),
                live: in_live.clone(),
                download_cancel: in_live.as_ref().map(|_| cancel.clone()),
                download_abort: in_dl_abort,
                prefetch_gate: in_gate,
            };
            *pf = PrefetchState::Ready(Box::new(PreparedNext {
                hint,
                source,
                quality: in_quality,
                plan,
            }));
            drop(pf);
            engine.notify_hidden_trim(Duration::from_secs(HIDDEN_POST_PREFETCH_TRIM_SECS));
        });
    }

    /// Stage B: Pre-warms Deck B off-thread ~1.5 s ahead of the planned transition point,
    /// releases `PrefetchGate` so streaming continues smoothly, pre-allocates `EchoOutBuffer`
    /// strictly off-RT when needed, and arms `DjDeckBusSource` for exact sample-accurate trigger.
    fn prewarm_and_arm_transition(
        &self,
        mut prep: PreparedNext,
        out_dur_secs: f64,
        prewarm_cancel: Arc<AtomicBool>,
    ) {
        let my_tgen = self.transition_gen.load(Ordering::Acquire);
        let expected_lgen = self.load_gen.load(Ordering::Acquire);
        let engine = self.clone();

        // Resume the parked partial-prefetch HTTP task immediately so Deck B never underruns.
        if let Some(ref gate) = prep.source.prefetch_gate {
            gate.release_full_download();
        }

        self.rt.spawn(async move {
            if prewarm_cancel.load(Ordering::Acquire) {
                engine.bounce_or_discard_prewarming(
                    &prewarm_cancel,
                    prep,
                    my_tgen,
                    expected_lgen,
                    true,
                );
                return;
            }
            let is_local_xfade =
                prep.source.is_local_file || crate::local::is_local_track_id(prep.hint.track_id);
            let cached = if is_local_xfade {
                prep.source
                    .cached_path
                    .clone()
                    .or_else(|| engine.local_paths.resolve(prep.hint.track_id))
            } else {
                prep.source
                    .cached_path
                    .clone()
                    .or_else(|| engine.cache.resolve_valid_cached(prep.hint.track_id))
            };
            let live_opt = prep.source.live.clone();
            let part_path_opt = prep.source.part_path.clone();
            let from_cache = cached.is_some();
            let in_start_secs = prep.plan.in_start_secs;
            let initial_nudge = prep.plan.in_speed_ratio;
            let use_key_lock = prep.plan.use_key_lock;
            let crossfade_nudge = if prep.plan.beat_matched && (initial_nudge - 1.0).abs() > 1e-4 {
                Some(Arc::new(AtomicU32::new(initial_nudge.to_bits())))
            } else {
                None
            };
            let nudge_for_build = crossfade_nudge.clone();
            let eng_build = engine.clone();
            let pref_track_id = prep.hint.track_id;
            let need_echo = prep.plan.lut.out_echo_active;
            let echo_delay_secs = prep.plan.lut.echo_delay_secs;
            let echo_feedback = prep.plan.lut.echo_feedback;

            struct PrewarmedDeck {
                prepared: PreparedDeckSource,
                used_mgen: u64,
                output_sr: u32,
                opened_live_epoch: Option<u64>,
                echo_buf: Option<Box<EchoOutBuffer>>,
            }

            let built = tokio::task::spawn_blocking(move || -> Result<PrewarmedDeck, String> {
                let (prepared, used_mgen, output_sr, opened_live_epoch) = if let Some(ref path) = cached {
                    let (prep_src, mgen) = eng_build
                        .build_deck_from_file_with_params(
                            path,
                            in_start_secs,
                            nudge_for_build,
                            use_key_lock,
                            is_local_xfade,
                        )
                        .map_err(CachedOpenError::into_message)?;
                    let (_, sr, _) = eng_build.checkout_mixer();
                    (prep_src, mgen, sr, None)
                } else if let Some(live) = live_opt {
                    let total = live.total();
                    match GrowingReader::open_with_head(live.clone()) {
                        Ok((reader, head, n)) => {
                            let live_epoch = reader.reset_epoch();
                            let opus = is_ogg_opus(&head[..n]);
                            let (_, output_sr, used_mgen) = eng_build.checkout_mixer();
                            // Live `.part` stream uses `skip_decoded_samples` inside
                            // `open_symphonia_source`/`open_opus_source` so AutoMix
                            // `in_start_secs` silence trim & beat anchor work on live streams too!
                            let live_skip = in_start_secs.min(6.0);
                            let prep_src = build_deck_source_from_reader_with_prefetch(
                                reader,
                                total,
                                false,
                                opus,
                                true,
                                output_sr,
                                nudge_for_build,
                                use_key_lock,
                                live_skip,
                                eng_build.time_pitch.clone(),
                                &eng_build.fx,
                            )?;
                            (prep_src, used_mgen, output_sr, Some(live_epoch))
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            let final_path = eng_build
                                .cache
                                .resolve_valid_cached(pref_track_id)
                                .ok_or_else(|| format!("Open prefetch stream failed: {e}"))?;
                            let (prep_src, mgen) = eng_build
                                .build_deck_from_file_with_params(
                                    &final_path,
                                    in_start_secs,
                                    nudge_for_build,
                                    use_key_lock,
                                    false,
                                )
                                .map_err(CachedOpenError::into_message)?;
                            let (_, sr, _) = eng_build.checkout_mixer();
                            (prep_src, mgen, sr, None)
                        }
                        Err(e) => return Err(format!("Open prefetch stream failed: {e}")),
                    }
                } else if let Some(ref part_path) = part_path_opt {
                    // Completed non-cached `.part` file (e.g. Go+ 30s Preview that finished
                    // downloading before handover without caching permanently).
                    let (prep_src, mgen) = eng_build
                        .build_deck_from_file_with_params(
                            part_path,
                            in_start_secs,
                            nudge_for_build,
                            use_key_lock,
                            false,
                        )
                        .map_err(CachedOpenError::into_message)?;
                    let (_, sr, _) = eng_build.checkout_mixer();
                    (prep_src, mgen, sr, None)
                } else {
                    return Err("No cached or streaming prefetch source".to_string());
                };

                // Strictly pre-allocate EchoOutBuffer (~40 KiB) OFF the real-time audio thread.
                let echo_buf = if need_echo {
                    Some(EchoOutBuffer::preallocate(
                        output_sr,
                        echo_delay_secs,
                        echo_feedback,
                    ))
                } else {
                    None
                };
                Ok(PrewarmedDeck {
                    prepared,
                    used_mgen,
                    output_sr,
                    opened_live_epoch,
                    echo_buf,
                })
            })
            .await
            .map_err(|e| format!("Pre-warm deck join failed: {e}"))
            .and_then(|r| r);

            let Ok(PrewarmedDeck {
                prepared,
                used_mgen,
                output_sr,
                opened_live_epoch,
                echo_buf,
            }) = built
            else {
                engine.bounce_or_discard_prewarming(
                    &prewarm_cancel,
                    prep,
                    my_tgen,
                    expected_lgen,
                    false,
                );
                return;
            };

            let live_reset_stale = opened_live_epoch.is_some_and(|ep| {
                prep.source
                    .live
                    .as_ref()
                    .is_some_and(|l| l.reset_epoch() != ep)
            });
            let cancelled_by_reschedule = prewarm_cancel.load(Ordering::Acquire);
            let gens_and_device_ok = engine.transition_gen.load(Ordering::Acquire) == my_tgen
                && engine.load_gen.load(Ordering::Acquire) == expected_lgen
                && !engine.device_error.load(Ordering::Acquire);
            if live_reset_stale || cancelled_by_reschedule || !gens_and_device_ok {
                drop(prepared);
                drop(echo_buf);
                engine.bounce_or_discard_prewarming(
                    &prewarm_cancel,
                    prep,
                    my_tgen,
                    expected_lgen,
                    cancelled_by_reschedule && !live_reset_stale,
                );
                return;
            }

            let used_growing_reader = opened_live_epoch.is_some();
            if let Some(ep) = opened_live_epoch {
                prep.source.live_reset_epoch = ep;
            }
            if let Some(d) = prepared.duration_secs {
                if prep.quality == StreamQuality::Preview
                    || prep.source.live.as_ref().is_some_and(|l| l.is_preview())
                {
                    prep.source.duration_secs = d;
                } else {
                    prep.source.duration_secs = prep.source.duration_secs.max(d);
                }
            }
            if !is_local_xfade {
                if let Some(resolved_cache) = engine.cache.resolve_valid_cached(prep.hint.track_id)
                {
                    prep.source.cached_path = Some(resolved_cache);
                    if !used_growing_reader {
                        if let Some(g) = prep.source.prefetch_gate.take() {
                            g.cancel();
                        }
                        if let Some(cancel) = prep.source.download_cancel.take() {
                            cancel.store(true, Ordering::Release);
                        }
                        if let Some(abort) = prep.source.download_abort.take() {
                            abort.abort();
                        }
                        if let Some(live) = prep.source.live.take() {
                            live.abort();
                        }
                        if let Some(part) = prep.source.part_path.take() {
                            engine.remove_part_file_with_retry(part);
                        }
                    }
                }
            }
            let applied_seek = prepared.applied_seek_secs;
            prep.source.base_offset_secs = applied_seek;

            // Obtain live DeckBusHandle strictly matching `used_mgen` so a same-sample-rate
            // device reconnect mid-prewarm never commits a stale `player_mixer_gen`.
            let Some(bus) = engine.current_deck_bus_for_mgen(used_mgen) else {
                drop(prepared);
                drop(echo_buf);
                engine.bounce_or_discard_prewarming(
                    &prewarm_cancel,
                    prep,
                    my_tgen,
                    expected_lgen,
                    false,
                );
                return;
            };
            if bus.sample_rate() != output_sr {
                drop(prepared);
                drop(echo_buf);
                engine.bounce_or_discard_prewarming(
                    &prewarm_cancel,
                    prep,
                    my_tgen,
                    expected_lgen,
                    false,
                );
                return;
            }

            // Compute exact sample-accurate `trigger_at_out_frame` relative to Deck A's hardware clock.
            let speed = f64::from((*lock_unpoisoned(&engine.speed)).max(0.05));
            let cur_frames = bus.primary_frames();
            let cur_wall = cur_frames as f64 / f64::from(output_sr);
            let cur_underflow = lock_unpoisoned(&engine.player)
                .as_ref()
                .map_or(0.0, ManagedPlayer::underflow_song_secs);
            let cur_song = lock_unpoisoned(&engine.position_clock).peek_with_underflow(
                cur_wall,
                cur_underflow,
                out_dur_secs,
                speed as f32,
            );
            let target_song_pos = (out_dur_secs - prep.plan.out_trigger_remaining_secs).max(0.0);
            let secs_until_trigger = (target_song_pos - cur_song).max(0.0);
            let wall_until_trigger = secs_until_trigger / speed;
            let trigger_at_out_frame =
                cur_frames.saturating_add((wall_until_trigger * f64::from(output_sr)).round() as u64);
            // Convert song-time fade duration to wall-time frames at current playback speed so
            // Deck A never runs out of audio mid-crossfade when `speed > 1.0`.
            let fade_frames = ((f64::from(prep.plan.fade_secs) / speed).max(0.25)
                * f64::from(output_sr))
            .round()
            .max(1.0) as u64;

            let arm_id = bus.alloc_arm_id();
            let deck_id = bus.alloc_deck_id();
            let lut = Box::new(prep.plan.lut.clone());

            let mut armed_cmd = Box::new(ArmedIncomingDeck {
                arm_id,
                deck_id,
                cancel_epoch: 0,
                source: Some(prepared.source),
                trigger_at_out_frame,
                fade_frames,
                lut: Some(lut),
                echo_buf,
                in_nudge: crossfade_nudge,
                initial_in_nudge: initial_nudge,
            });

            let armed_meta = Box::new(ArmedTransitionMeta {
                arm_id,
                deck_id,
                expected_lgen,
                my_tgen,
                used_mgen,
                from_cache,
                prep,
                underflow_tracker: prepared.underflow_tracker,
                io_faulted: prepared.io_faulted,
                applied_seek,
                opened_live_epoch,
            });

            // Store `PrefetchState::Armed` and snapshot `bus.current_cancel_epoch()` under the
            // same `prefetch` lock BEFORE sending `DeckCmd::ArmIncoming`: any concurrent
            // `clear_prefetch()` that runs after lock release bumps `cancel_epoch` on the bus,
            // deterministically rejecting this stale arm both in `arm_incoming` and in RT.
            let rejected_meta = {
                let mut pf = lock_unpoisoned(&engine.prefetch);
                let still_prewarming = matches!(
                    &*pf,
                    PrefetchState::PreWarming { cancel: cur, .. } if Arc::ptr_eq(cur, &prewarm_cancel)
                );
                if still_prewarming
                    && !prewarm_cancel.load(Ordering::Acquire)
                    && engine.transition_gen.load(Ordering::Acquire) == my_tgen
                    && engine.load_gen.load(Ordering::Acquire) == expected_lgen
                {
                    armed_cmd.cancel_epoch = bus.current_cancel_epoch();
                    *pf = PrefetchState::Armed(armed_meta);
                    None
                } else {
                    Some(armed_meta)
                }
            };
            if let Some(m) = rejected_meta {
                drop(armed_cmd);
                engine.bounce_or_discard_prewarming(
                    &prewarm_cancel,
                    m.prep,
                    my_tgen,
                    expected_lgen,
                    prewarm_cancel.load(Ordering::Acquire),
                );
                return;
            }

            if let Err(returned_cmd) = bus.arm_incoming(armed_cmd) {
                drop(returned_cmd);
                let popped = {
                    let mut pf = lock_unpoisoned(&engine.prefetch);
                    if matches!(&*pf, PrefetchState::Armed(m) if m.arm_id == arm_id) {
                        match std::mem::replace(&mut *pf, PrefetchState::Idle) {
                            PrefetchState::Armed(m) => Some(m),
                            _ => None,
                        }
                    } else {
                        None
                    }
                };
                if let Some(m) = popped {
                    engine.discard_active_source(m.prep.source);
                }
            }
        });
    }
}
