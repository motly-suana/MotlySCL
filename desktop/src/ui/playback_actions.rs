// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Queue management, playback navigation, miniplayer toggle, and like-state actions for [`MotlyApp`].

use super::*;

impl MotlyApp {
    pub(super) fn shuffle_upcoming_queue(&mut self) {
        if self.queue.len() <= 1 {
            return;
        }
        let mut seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        if seed == 0 {
            seed = 0xDEAD_BEEF_CAFE_BABE;
        }
        let mut next_u64 = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        if let Some(cur) = self.queue_index {
            if cur < self.queue.len() {
                self.queue.swap(0, cur);
                self.queue_index = Some(0);
                let tail = &mut self.queue[1..];
                for i in (1..tail.len()).rev() {
                    let j = (next_u64() as usize) % (i + 1);
                    tail.swap(i, j);
                }
                self.sync_headless();
                return;
            }
        }
        for i in (1..self.queue.len()).rev() {
            let j = (next_u64() as usize) % (i + 1);
            self.queue.swap(i, j);
        }
        self.sync_headless();
    }

    pub(super) fn play_selected_list_track(
        &mut self,
        idx: usize,
        list: Vec<Track>,
        explicit_start_secs: Option<f64>,
    ) {
        // When picking a single song from Search results, queue only that song and
        // auto-populate SoundCloud Related Tracks ("Track Radio") instead of 25 search duplicates.
        if !self.profile_view_open
            && self.active_tab == NavTab::Search
            && !self.search_results.is_empty()
        {
            if let Some(track) = list.get(idx).cloned() {
                let seed_id = track.id;
                self.queue = vec![track];
                self.play_queue_at_start_secs(0, explicit_start_secs, explicit_start_secs.is_none());
                self.trigger_related_radio(seed_id);
            }
        } else {
            self.queue = list;
            self.play_queue_at_start_secs(idx, explicit_start_secs, explicit_start_secs.is_none());
        }
    }

    pub(super) fn play_queue_at(&mut self, index: usize) {
        self.play_queue_at_opts(index, true);
    }

    pub(super) fn play_queue_at_opts(&mut self, index: usize, allow_resume: bool) {
        self.play_queue_at_start_secs(index, None, allow_resume);
    }

    pub(super) fn play_queue_at_start_secs(
        &mut self,
        index: usize,
        explicit_start_secs: Option<f64>,
        allow_resume: bool,
    ) {
        let Some(track) = self.queue.get(index).cloned() else {
            return;
        };
        let prev_snap = self.audio.snapshot();
        let prev_active_meta = self.active_track_meta;
        if prev_snap.has_track {
            if let Some((old_id, old_dur)) = prev_active_meta {
                if old_id != track.id {
                    self.persist_track_progress(
                        None,
                        prev_snap.position_secs,
                        prev_snap.duration_secs.max(old_dur),
                        false,
                        false,
                        false,
                    );
                }
            }
        }

        let start_offset_secs = if let Some(explicit) = explicit_start_secs {
            explicit.max(0.0)
        } else if allow_resume
            && self.config.enable_playback_progress
            && !(prev_snap.has_track && prev_active_meta.is_some_and(|(id, _)| id == track.id))
        {
            let store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            store.resume_secs(track.id)
        } else {
            0.0
        };

        let track_for_history = track.clone();
        self.pending_play_playlist_id = None;
        self.restored_resume_secs = None;
        self.queue_index = Some(index);
        self.active_track_meta = Some((track.id, track.duration_ms as f64 / 1000.0));
        self.last_progress_checkpoint = Instant::now();
        self.last_checkpoint_pos_secs = start_offset_secs;
        self.is_buffering = true;
        self.current_quality = None;
        self.drag_seek_secs = None;
        self.last_media_playing = Some(true);

        if self.config.enable_playback_progress {
            let bytes = {
                let mut store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
                store.set_last_session(Some(track.clone()), start_offset_secs);
                store.serialize_bytes().ok()
            };
            if let Some(bytes) = bytes {
                self.progress_saver
                    .schedule(&self.rt, self.cfg_path.clone(), bytes, false);
            }
        }

        self.media.set_metadata(
            &track.title,
            &track.artist,
            track.duration_ms as f64 / 1000.0,
            track.artwork_url.as_deref(),
        );
        self.media.set_playback(true, start_offset_secs);

        self.active_load_gen = self.audio.play_track(
            self.client.clone(),
            PlayTrackRequest {
                track_id: track.id,
                duration_hint_ms: track.duration_ms,
                prefer_hq: self.config.prefer_hq,
                cache_limit_mb: self.config.audio_cache_limit_mb,
                title: track.title.clone(),
                artist: track.artist.clone(),
                artwork_url: track.artwork_url.clone(),
                start_offset_secs,
            },
        );
        if self.config.enable_cjk_fonts {
            let mask = detect_script_mask(&track.title) | detect_script_mask(&track.artist);
            ensure_script_fonts(
                &self.egui_ctx,
                &mut self.loaded_script_fonts,
                mask,
                self.config.language.prefers_chinese_font(),
            );
        }

        self.lyrics = None;
        self.lyrics_error = None;
        self.lyrics_busy = false;
        self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
        if self.config.enable_lyrics && self.show_lyrics {
            self.trigger_lyrics();
        }
        self.record_history(track_for_history);
        self.sync_headless();
    }

    pub(super) fn record_history(&mut self, track: Track) {
        if !self.removed_history_ids.is_empty() {
            self.removed_history_ids.retain(|&id| id != track.id);
            shrink_excess_capacity(&mut self.removed_history_ids);
        }
        let should_log_wrapped = !self.config.is_ultra_lite();
        let wrapped_track = should_log_wrapped.then(|| track.clone());
        record_recent_track(&mut self.recent_history, track);
        self.recent_history_rev = self.recent_history_rev.wrapping_add(1);
        let _ = save_recent_history(&self.cfg_path, &self.recent_history);
        if let Some(wrapped_track) = wrapped_track {
            let cfg_path = self.cfg_path.clone();
            self.rt.spawn_blocking(move || {
                crate::wrapped::record_play_on_disk(&cfg_path, &wrapped_track);
            });
        }
    }

    pub(super) fn persist_library_cache(&self) {
        if self.user.is_none()
            && self.config.oauth_token.is_none()
            && self.config.oauth_session_id.is_none()
        {
            return;
        }
        let sc_playlists: Vec<&Playlist> = self
            .playlists
            .iter()
            .filter(|pl| !self.imported_playlists.iter().any(|ip| ip.id == pl.id))
            .collect();
        let _ = save_library_cache_refs(
            &self.cfg_path,
            self.user.as_ref(),
            &self.likes_tracks,
            &sc_playlists,
        );
    }

    pub(super) fn play_next_in_queue(&mut self, ctx: &egui::Context, track: Track) {
        let title = track.title.clone();
        if let Some(cur) = self.queue_index {
            let insert_at = (cur + 1).min(self.queue.len());
            self.queue.insert(insert_at, track);
        } else {
            self.queue.push(track);
        }
        self.sync_headless();
        let msg = play_next_toast(self.config.language, &title);
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    pub(super) fn enqueue_track_with_toast(&mut self, ctx: &egui::Context, track: Track) {
        let title = track.title.clone();
        self.queue.push(track);
        self.sync_headless();
        let msg = added_to_queue_toast(self.config.language, &title);
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    pub(super) fn copy_track_url(&mut self, ctx: &egui::Context, url: String) {
        ctx.copy_text(url);
        let msg = tr(self.config.language).toast_track_link_copied;
        self.show_toast(ctx, ToastKind::Success, msg);
    }

    pub(super) fn remove_queue_at(&mut self, idx: usize) {
        if idx >= self.queue.len() {
            return;
        }
        let removing_current = self.queue_index == Some(idx);
        if removing_current {
            let snap = self.audio.snapshot();
            if snap.has_track {
                self.persist_current_progress(
                    snap.position_secs,
                    snap.duration_secs,
                    false,
                    false,
                    false,
                );
            }
        }
        remove_and_shrink(&mut self.queue, idx);
        if let Some(cur) = self.queue_index {
            if idx == cur {
                if self.queue.is_empty() {
                    self.audio.stop();
                    self.queue_index = None;
                    self.active_track_meta = None;
                    self.restored_resume_secs = None;
                    self.current_quality = None;
                    self.is_buffering = false;
                    self.now_playing_open = false;
                    self.lyrics = None;
                    self.lyrics_busy = false;
                    self.lyrics_error = None;
                    self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
                    self.sync_presence_explicit(None, false, 0.0, false);
                } else {
                    let next = cur.min(self.queue.len() - 1);
                    self.play_queue_at_opts(next, false);
                }
            } else if idx < cur {
                self.queue_index = Some(cur - 1);
            }
        }
        self.sync_headless();
    }

    pub(super) fn clear_queue_and_stop(&mut self) {
        let snap = self.audio.snapshot();
        if snap.has_track {
            self.persist_current_progress(
                snap.position_secs,
                snap.duration_secs,
                false,
                false,
                true,
            );
        }
        self.audio.stop();
        self.queue.clear();
        self.queue.shrink_to_fit();
        self.queue_index = None;
        self.active_track_meta = None;
        self.restored_resume_secs = None;
        self.current_quality = None;
        self.is_buffering = false;
        self.now_playing_open = false;
        self.lyrics = None;
        self.lyrics_busy = false;
        self.lyrics_error = None;
        self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
        self.sync_presence_explicit(None, false, 0.0, false);
        self.sync_headless();
    }

    pub(super) fn move_queue_item(&mut self, idx: usize, delta: isize) {
        if self.queue.len() < 2 || idx >= self.queue.len() {
            return;
        }
        let target = if delta < 0 {
            idx.checked_sub(delta.unsigned_abs())
        } else {
            idx.checked_add(delta as usize)
        };
        let Some(new_idx) = target.filter(|&j| j < self.queue.len()) else {
            return;
        };
        if new_idx == idx {
            return;
        }
        self.queue.swap(idx, new_idx);
        if let Some(cur) = self.queue_index {
            if cur == idx {
                self.queue_index = Some(new_idx);
            } else if cur == new_idx {
                self.queue_index = Some(idx);
            }
        }
        self.sync_headless();
    }

    pub(super) fn toggle_miniplayer(&mut self, ctx: &egui::Context) {
        if !self.miniplayer_mode && !self.config.enable_miniplayer {
            return;
        }
        self.miniplayer_mode = !self.miniplayer_mode;
        if self.miniplayer_mode {
            self.prev_window_maximized = crate::ui::titlebar::is_window_maximized();
            let cur = ctx.content_rect().size();
            if cur.x >= 600.0 && cur.y >= 400.0 {
                self.prev_window_size = [cur.x, cur.y];
            }
            let (min_sz, def_sz) = self.miniplayer_layout.window_sizes();
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            if !self.frameless {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min_sz));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(def_sz));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::Normal,
            ));
            if !self.frameless {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                MiniplayerLayout::FULL_MIN_SIZE[0],
                MiniplayerLayout::FULL_MIN_SIZE[1],
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                self.prev_window_size[0],
                self.prev_window_size[1],
            )));
            if self.prev_window_maximized {
                self.prev_window_maximized = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        ctx.clear_animations();
    }

    pub(super) fn toggle_miniplayer_shade(&mut self, ctx: &egui::Context) {
        if !self.miniplayer_mode {
            return;
        }
        self.miniplayer_layout = self.miniplayer_layout.toggled();
        let (min_sz, def_sz) = self.miniplayer_layout.window_sizes();
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min_sz));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(def_sz));
        ctx.clear_animations();
    }

    pub(super) fn play_next(&mut self, from_ended: bool) {
        if self.queue.is_empty() {
            return;
        }
        if from_ended {
            let snap = self.audio.snapshot();
            self.persist_current_progress(
                snap.duration_secs,
                snap.duration_secs,
                true,
                false,
                true,
            );
            if self.repeat == RepeatMode::One {
                if let Some(cur) = self.queue_index {
                    self.play_queue_at_opts(cur, false);
                    return;
                }
            }
        }
        let next_idx = match self.queue_index {
            Some(i) if i + 1 < self.queue.len() => Some(i + 1),
            _ if !from_ended || self.repeat == RepeatMode::All => Some(0),
            _ => None,
        };
        if let Some(idx) = next_idx {
            self.play_queue_at_opts(idx, false);
        } else if from_ended && !self.audio.snapshot().is_playing {
            self.sync_presence_explicit(None, false, 0.0, false);
        }
    }

    pub(super) fn play_prev(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let snap = self.audio.snapshot();
        if snap.position_secs > 3.0 {
            self.seek_to(0.0, snap.is_playing);
            return;
        }
        let prev_idx = match self.queue_index {
            Some(i) if i > 0 => i - 1,
            _ => self.queue.len() - 1,
        };
        self.play_queue_at_opts(prev_idx, false);
    }

    pub(super) fn toggle_play_or_start(&mut self) {
        let snap = self.audio.snapshot();
        if snap.has_track {
            let now_playing = self.audio.toggle_pause();
            self.media.set_playback(now_playing, snap.position_secs);
            self.last_media_playing = Some(now_playing);
            let track = self.current_track().cloned();
            let is_preview = self.current_quality == Some(StreamQuality::Preview);
            self.sync_presence_explicit(
                track.as_ref(),
                now_playing,
                snap.position_secs,
                is_preview,
            );
            if !now_playing {
                self.persist_current_progress(
                    snap.position_secs,
                    snap.duration_secs,
                    false,
                    false,
                    true,
                );
            }
        } else if !self.queue.is_empty() {
            let idx = self.queue_index.unwrap_or(0);
            self.play_queue_at_opts(idx, true);
        }
    }

    pub(super) fn toggle_like(&mut self, ctx: &egui::Context, track_id: u64, now_liked: bool) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            self.enter_settings(SettingsTab::Account);
            let msg = tr(self.config.language).toast_signin_to_like;
            self.show_toast(ctx, ToastKind::Info, msg);
            return;
        };
        let prev_rollback = self
            .like_toggle_gens
            .remove(&track_id)
            .map(|prev| prev.rollback)
            .unwrap_or_default();
        let rollback = self.apply_like_state(track_id, now_liked, prev_rollback, false);
        self.next_like_toggle_gen = self.next_like_toggle_gen.wrapping_add(1);
        let req_gen = self.next_like_toggle_gen;
        self.like_toggle_gens.insert(
            track_id,
            PendingLikeToggle {
                req_gen,
                target_liked: now_liked,
                rollback,
            },
        );

        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.set_track_liked(uid, track_id, now_liked).await {
                Ok(()) => {
                    let _ = tx.send(AppEvent::LikeToggleSucceeded { track_id, req_gen });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::LikeToggleFailed {
                        track_id,
                        req_gen,
                        revert_to: !now_liked,
                        error: e,
                    });
                }
            }
            wake();
        });
    }

    pub(super) fn remember_removed_history_id(&mut self, track_id: u64) {
        if track_id == 0 || self.removed_history_ids.contains(&track_id) {
            return;
        }
        if self.removed_history_ids.len() >= 50 {
            self.removed_history_ids.remove(0);
        }
        self.removed_history_ids.push(track_id);
    }

    fn record_hydrating_playlist_removal(&mut self, playlist_id: u64, track_id: u64) {
        if !(self.playlists_busy || self.profile_busy) {
            return;
        }
        match self.pending_playlist_removed.as_mut() {
            Some((pid, ids)) if *pid == playlist_id => {
                if !ids.contains(&track_id) && ids.len() < 64 {
                    ids.push(track_id);
                }
            }
            _ => {
                self.pending_playlist_removed = Some((playlist_id, vec![track_id]));
            }
        }
    }

    pub(super) fn remove_track_from_list(
        &mut self,
        ctx: &egui::Context,
        target: widgets::RemoveTrackTarget,
    ) {
        use widgets::RemoveTrackTarget;
        match target {
            RemoveTrackTarget::Search(idx) => {
                remove_and_shrink(&mut self.search_results, idx);
            }
            RemoveTrackTarget::RecentHistory(idx) => {
                if idx < self.recent_history.len() {
                    let removed = self.recent_history.remove(idx);
                    if let Err(e) = save_recent_history(&self.cfg_path, &self.recent_history) {
                        self.recent_history.insert(idx, removed);
                        self.show_toast(ctx, ToastKind::Error, e);
                    } else {
                        self.remember_removed_history_id(removed.id);
                        shrink_excess_capacity(&mut self.recent_history);
                        self.recent_history_rev = self.recent_history_rev.wrapping_add(1);
                    }
                }
            }
            RemoveTrackTarget::Likes(idx) => {
                if remove_and_shrink(&mut self.likes_tracks, idx) {
                    if !self.like_toggle_gens.is_empty() {
                        rebase_slots_on_remove(
                            self.like_toggle_gens
                                .values_mut()
                                .map(|p| &mut p.rollback.likes),
                            idx,
                        );
                    }
                    self.likes_rev = self.likes_rev.wrapping_add(1);
                    self.likes_filtered_cache = None;
                }
            }
            RemoveTrackTarget::DiscoverCharts(idx) => {
                if remove_and_shrink(&mut self.discover_tracks, idx) {
                    self.discover_rev = self.discover_rev.wrapping_add(1);
                }
            }
            RemoveTrackTarget::DiscoverPlaylist(idx) => {
                let removed = self
                    .selected_discover_playlist
                    .as_mut()
                    .and_then(|pl| remove_track_from_playlist(pl, idx).map(|tid| (pl.id, tid)));
                if let Some((pid, tid)) = removed {
                    self.record_hydrating_playlist_removal(pid, tid);
                }
            }
            RemoveTrackTarget::Playlist { playlist_id, index } => {
                let removed_tid = self
                    .playlists
                    .iter_mut()
                    .find(|p| p.id == playlist_id)
                    .and_then(|pl| remove_track_from_playlist(pl, index));
                let imported_changed = self
                    .imported_playlists
                    .iter_mut()
                    .find(|p| p.id == playlist_id)
                    .and_then(|ip| remove_track_from_playlist(ip, index))
                    .is_some();
                if let Some(tid) = removed_tid.filter(|_| !imported_changed) {
                    self.record_hydrating_playlist_removal(playlist_id, tid);
                }
                if !imported_changed {
                    return;
                }
                if let Err(e) = save_imported_playlists(&self.cfg_path, &self.imported_playlists) {
                    let warn = format!(
                        "{} ({e})",
                        tr(self.config.language).toast_import_save_failed
                    );
                    self.show_toast(ctx, ToastKind::Error, warn);
                }
            }
            RemoveTrackTarget::FollowingFeed(idx) => {
                remove_and_shrink(&mut self.feed_items, idx);
            }
            RemoveTrackTarget::ProfilePopular(idx) => {
                if remove_and_shrink(&mut self.profile_popular, idx)
                    && self.profile_popular.is_empty()
                {
                    self.profile_popular_cleared = true;
                }
            }
            RemoveTrackTarget::ProfileTracks(idx) => {
                remove_and_shrink(&mut self.profile_tracks, idx);
            }
            RemoveTrackTarget::ProfileReposts(idx) => {
                remove_and_shrink(&mut self.profile_reposts, idx);
            }
            RemoveTrackTarget::ProfileLikes(idx) => {
                if remove_and_shrink(&mut self.profile_likes, idx)
                    && !self.like_toggle_gens.is_empty()
                {
                    rebase_slots_on_remove(
                        self.like_toggle_gens
                            .values_mut()
                            .map(|p| &mut p.rollback.profile_likes),
                        idx,
                    );
                }
            }
            RemoveTrackTarget::ProfilePlaylist(idx) => {
                let removed = self
                    .profile_selected_playlist
                    .as_mut()
                    .and_then(|pl| remove_track_from_playlist(pl, idx).map(|tid| (pl.id, tid)));
                if let Some((pid, tid)) = removed {
                    self.record_hydrating_playlist_removal(pid, tid);
                }
            }
        }
    }

    fn for_each_secondary_track_mut(
        &mut self,
        include_profile_likes: bool,
        mut f: impl FnMut(&mut Track),
    ) {
        for list in [
            &mut self.discover_tracks,
            &mut self.search_results,
            &mut self.queue,
            &mut self.recent_history,
            &mut self.profile_popular,
            &mut self.profile_tracks,
            &mut self.profile_reposts,
        ] {
            for t in list.iter_mut() {
                f(t);
            }
        }
        if include_profile_likes {
            for t in &mut self.profile_likes {
                f(t);
            }
        }
        for item in &mut self.feed_items {
            f(&mut item.track);
        }
        for pl in self
            .playlists
            .iter_mut()
            .chain(self.imported_playlists.iter_mut())
            .chain(self.discover_playlists.iter_mut())
            .chain(self.selected_discover_playlist.iter_mut())
            .chain(self.profile_playlists.iter_mut())
            .chain(self.profile_selected_playlist.iter_mut())
        {
            for t in &mut pl.tracks {
                f(t);
            }
        }
    }

    pub(super) fn apply_like_state(
        &mut self,
        track_id: u64,
        liked: bool,
        restore: LikeRollbackSlots,
        is_rollback: bool,
    ) -> LikeRollbackSlots {
        let is_own_profile = self
            .user
            .as_ref()
            .zip(self.active_profile.as_ref())
            .is_some_and(|(u, p)| u.id == p.id);
        let same_profile_snapshot = restore.own_profile_gen == Some(self.profile_load_gen);
        // On rollback, only reverse the own-profile count/list mutation if the active
        // profile is still the exact snapshot that received the optimistic delta.
        let apply_to_own_profile = is_own_profile && (!is_rollback || same_profile_snapshot);
        let sync_own_profile_likes = apply_to_own_profile && self.profile_likes_loaded;
        let restore_profile_slot = if same_profile_snapshot {
            restore.profile_likes
        } else {
            None
        };
        let need_candidate = liked
            && (restore.likes.is_none()
                || (sync_own_profile_likes && restore_profile_slot.is_none()));

        let mut any_changed = false;
        let mut candidate: Option<Track> = None;
        self.for_each_secondary_track_mut(!sync_own_profile_likes, |t| {
            if t.id == track_id {
                if apply_track_like_change(t, liked) {
                    any_changed = true;
                }
                if need_candidate && candidate.is_none() {
                    candidate = Some(t.clone());
                }
            }
        });

        let profile_candidate = if sync_own_profile_likes {
            candidate.clone()
        } else {
            None
        };
        let (likes_changed, removed_from_likes) = sync_likes_vec(
            &mut self.likes_tracks,
            track_id,
            liked,
            candidate,
            restore.likes,
            self.like_toggle_gens
                .values_mut()
                .map(|p| &mut p.rollback.likes),
        );

        let (profile_likes_changed, removed_from_profile_likes) = if sync_own_profile_likes {
            sync_likes_vec(
                &mut self.profile_likes,
                track_id,
                liked,
                profile_candidate,
                restore_profile_slot,
                self.like_toggle_gens
                    .values_mut()
                    .map(|p| &mut p.rollback.profile_likes),
            )
        } else {
            (false, None)
        };

        let mut mutated_own_profile_gen = None;
        if let Some(prof) = self.active_profile.as_mut().filter(|_| {
            apply_to_own_profile && (any_changed || likes_changed || profile_likes_changed)
        }) {
            if liked {
                prof.likes_count = prof.likes_count.saturating_add(1);
            } else {
                prof.likes_count = prof.likes_count.saturating_sub(1);
            }
            mutated_own_profile_gen = Some(self.profile_load_gen);
        }

        self.likes_rev = self.likes_rev.wrapping_add(1);
        self.likes_filtered_cache = None;
        LikeRollbackSlots {
            likes: removed_from_likes,
            profile_likes: removed_from_profile_likes,
            own_profile_gen: mutated_own_profile_gen,
        }
    }

    pub(super) fn finalize_like_toggle_success(&mut self, track_id: u64, req_gen: u64) {
        if self
            .like_toggle_gens
            .get(&track_id)
            .is_some_and(|p| p.req_gen == req_gen)
        {
            self.like_toggle_gens.remove(&track_id);
            self.confirmed_like_rev = self.confirmed_like_rev.wrapping_add(1);
            self.likes_cache_dirty = true;
            shrink_excess_capacity(&mut self.likes_tracks);
            shrink_excess_capacity(&mut self.profile_likes);
            if self.like_toggle_gens.is_empty() {
                self.like_toggle_gens.shrink_to_fit();
                self.likes_cache_dirty = false;
                self.persist_library_cache();
            }
        }
    }

    pub(super) fn sync_liked_flags(&self, tracks: &mut [Track]) {
        self.sync_liked_flags_iter(tracks.iter_mut());
    }

    pub(super) fn sync_liked_flags_iter<'a>(&self, tracks: impl Iterator<Item = &'a mut Track>) {
        if self.likes_tracks.is_empty() && self.like_toggle_gens.is_empty() {
            return;
        }
        let liked_set: Option<HashSet<u64>> = (tracks.size_hint().0 > 4
            && self.likes_tracks.len() > 8)
            .then(|| self.likes_tracks.iter().map(|t| t.id).collect());
        for t in tracks {
            if let Some(pending) = self.like_toggle_gens.get(&t.id) {
                apply_track_like_change(t, pending.target_liked);
            } else if liked_set.as_ref().map_or_else(
                || self.likes_tracks.iter().any(|l| l.id == t.id),
                |s| s.contains(&t.id),
            ) {
                t.liked = true;
            }
        }
    }

    pub(super) fn sync_loaded_likes_across_lists(&mut self) {
        if self.likes_tracks.is_empty() && self.like_toggle_gens.is_empty() {
            return;
        }
        let liked_ids: HashSet<u64> = self.likes_tracks.iter().map(|t| t.id).collect();
        let pending_targets: Option<HashMap<u64, bool>> = (!self.like_toggle_gens.is_empty())
            .then(|| {
                self.like_toggle_gens
                    .iter()
                    .map(|(&id, p)| (id, p.target_liked))
                    .collect()
            });
        // Additive sync only: API pages can omit unmappable entries or be partial,
        // so absence from `likes_tracks` must never clear `t.liked` on loaded views.
        self.for_each_secondary_track_mut(true, |t| {
            if let Some(target) = pending_targets
                .as_ref()
                .and_then(|m| m.get(&t.id).copied())
            {
                apply_track_like_change(t, target);
            } else if liked_ids.contains(&t.id) {
                t.liked = true;
            }
        });
    }
}

pub(super) fn apply_track_like_change(t: &mut Track, liked: bool) -> bool {
    if t.liked == liked {
        return false;
    }
    if liked {
        t.likes_count = t.likes_count.saturating_add(1);
    } else {
        t.likes_count = t.likes_count.saturating_sub(1);
    }
    t.liked = liked;
    true
}

/// Adjusts pending removed slots after removing the element at `at_idx`, and returns
/// the relative `rank` for the newly removed element so rollbacks in any order restore
/// the exact original list sequence.
fn rebase_slots_on_remove<'a>(
    slots: impl Iterator<Item = &'a mut Option<RemovedLikeSlot>>,
    at_idx: usize,
) -> usize {
    let mut existing_at_idx: usize = 0;
    let mut shifted_from_next: Vec<&mut RemovedLikeSlot> = Vec::new();
    for slot in slots.flatten() {
        if slot.idx == at_idx {
            existing_at_idx = existing_at_idx.max(slot.rank.saturating_add(1));
        } else if slot.idx == at_idx + 1 {
            slot.idx = at_idx;
            shifted_from_next.push(slot);
        } else if slot.idx > at_idx + 1 {
            slot.idx -= 1;
        }
    }
    let new_rank = existing_at_idx;
    if !shifted_from_next.is_empty() {
        shifted_from_next.sort_by_key(|s| s.rank);
        for (offset, slot) in shifted_from_next.into_iter().enumerate() {
            slot.rank = new_rank + 1 + offset;
        }
    }
    new_rank
}

/// Adjusts pending removed slots after inserting an element at `pos`.
fn rebase_slots_on_insert<'a>(
    slots: impl Iterator<Item = &'a mut Option<RemovedLikeSlot>>,
    pos: usize,
    restored_rank: Option<usize>,
) {
    for slot in slots.flatten() {
        if slot.idx > pos {
            slot.idx += 1;
        } else if slot.idx == pos {
            match restored_rank {
                None => slot.idx += 1,
                Some(rank) if slot.rank > rank => slot.idx += 1,
                Some(_) => {}
            }
        }
    }
}

pub(super) fn sync_likes_vec<'a>(
    likes: &mut Vec<Track>,
    track_id: u64,
    liked: bool,
    candidate: Option<Track>,
    restore_slot: Option<RemovedLikeSlot>,
    pending_slots: impl Iterator<Item = &'a mut Option<RemovedLikeSlot>>,
) -> (bool, Option<RemovedLikeSlot>) {
    if liked {
        if let Some(existing) = likes.iter_mut().find(|t| t.id == track_id) {
            return (apply_track_like_change(existing, true), None);
        }
        if let Some(mut restored) = restore_slot {
            apply_track_like_change(&mut restored.track, true);
            let pos = restored.idx.min(likes.len());
            likes.insert(pos, restored.track);
            rebase_slots_on_insert(pending_slots, pos, Some(restored.rank));
            return (true, None);
        }
        if let Some(mut track) = candidate {
            apply_track_like_change(&mut track, true);
            likes.insert(0, track);
            rebase_slots_on_insert(pending_slots, 0, None);
            return (true, None);
        }
        return (false, None);
    }
    if let Some(idx) = likes.iter().position(|t| t.id == track_id) {
        let track = likes.remove(idx);
        let rank = rebase_slots_on_remove(pending_slots, idx);
        return (true, Some(RemovedLikeSlot { idx, rank, track }));
    }
    (false, None)
}

pub(super) fn reconcile_loaded_likes(
    current: &mut Vec<Track>,
    incoming: Vec<Track>,
    append: bool,
    pending: &mut HashMap<u64, PendingLikeToggle>,
) {
    let base_idx = if append { current.len() } else { 0 };
    let mut seen: HashSet<u64> = if append {
        current.iter().map(|t| t.id).collect()
    } else {
        HashSet::with_capacity(incoming.len())
    };
    let mut filtered = Vec::with_capacity(incoming.len());
    let mut skipped_at_cur: usize = if append {
        pending
            .values()
            .filter_map(|p| p.rollback.likes.as_ref())
            .filter(|s| s.idx == base_idx)
            .map(|s| s.rank.saturating_add(1))
            .max()
            .unwrap_or(0)
    } else {
        0
    };
    let mut refreshed_unlikes: HashSet<u64> = HashSet::new();

    for t in incoming {
        if let Some(p) = pending.get_mut(&t.id).filter(|p| !p.target_liked) {
            let should_capture = if append {
                p.rollback.likes.is_none()
            } else {
                !refreshed_unlikes.contains(&p.req_gen)
            };
            if should_capture {
                p.rollback.likes = Some(RemovedLikeSlot {
                    idx: base_idx + filtered.len(),
                    rank: skipped_at_cur,
                    track: t,
                });
                skipped_at_cur = skipped_at_cur.saturating_add(1);
                if !append {
                    refreshed_unlikes.insert(p.req_gen);
                }
            }
            continue;
        }
        if seen.insert(t.id) {
            filtered.push(t);
            skipped_at_cur = 0;
        }
    }

    if append {
        current.extend(filtered);
        return;
    }

    if pending.is_empty() {
        *current = filtered;
        return;
    }

    let tail_idx = filtered.len();
    let mut tail_rank = skipped_at_cur;
    let mut unrefreshed: Vec<&mut PendingLikeToggle> = pending
        .values_mut()
        .filter(|p| !p.target_liked && !refreshed_unlikes.contains(&p.req_gen))
        .collect();
    unrefreshed.sort_by_key(|p| {
        p.rollback
            .likes
            .as_ref()
            .map_or((usize::MAX, usize::MAX), |s| (s.idx, s.rank))
    });
    for p in unrefreshed {
        if let Some(slot) = p.rollback.likes.as_mut() {
            slot.idx = tail_idx;
            slot.rank = tail_rank;
            tail_rank = tail_rank.saturating_add(1);
        }
    }

    let incoming_ids: HashSet<u64> = filtered.iter().map(|t| t.id).collect();
    let mut merged = Vec::with_capacity(filtered.len() + pending.len());
    for t in current.drain(..) {
        if pending.get(&t.id).is_some_and(|p| p.target_liked) && !incoming_ids.contains(&t.id) {
            merged.push(t);
        }
    }
    let prepended = merged.len();
    if prepended > 0 {
        for p in pending.values_mut() {
            if let Some(slot) = p.rollback.likes.as_mut() {
                slot.idx = slot.idx.saturating_add(prepended);
            }
        }
    }
    merged.extend(filtered);
    *current = merged;
}

pub(super) fn shrink_excess_capacity<T>(list: &mut Vec<T>) {
    if list.is_empty() || (list.capacity() > 64 && list.capacity() > list.len().saturating_mul(2)) {
        list.shrink_to_fit();
    }
}

fn remove_and_shrink<T>(list: &mut Vec<T>, idx: usize) -> bool {
    if idx >= list.len() {
        return false;
    }
    list.remove(idx);
    shrink_excess_capacity(list);
    true
}

fn remove_track_from_playlist(pl: &mut Playlist, idx: usize) -> Option<u64> {
    if idx >= pl.tracks.len() {
        return None;
    }
    let removed_id = pl.tracks.remove(idx).id;
    shrink_excess_capacity(&mut pl.tracks);
    pl.track_count = pl.track_count.saturating_sub(1).max(pl.tracks.len());
    Some(removed_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_and_shrink_handles_bounds_and_reclaims_excess_capacity() {
        let mut items: Vec<u32> = (0..100).collect();
        assert!(!remove_and_shrink(&mut items, 100));
        assert_eq!(items.len(), 100);

        assert!(remove_and_shrink(&mut items, 0));
        assert_eq!(items.len(), 99);
        assert_eq!(items[0], 1);

        // Removing past half capacity shrinks backing allocation to keep RAM lean.
        while items.len() > 30 {
            assert!(remove_and_shrink(&mut items, 0));
        }
        assert!(items.capacity() < 100);

        while !items.is_empty() {
            assert!(remove_and_shrink(&mut items, 0));
        }
        assert_eq!(items.capacity(), 0);
    }

    #[test]
    fn remove_track_from_playlist_syncs_track_count() {
        let mut pl = Playlist {
            id: 42,
            title: "Imported".into(),
            creator: "User".into(),
            creator_id: None,
            artwork_url: None,
            track_count: 2,
            is_album: false,
            tracks: vec![
                Track {
                    id: 1,
                    title: "A".into(),
                    ..Track::default()
                },
                Track {
                    id: 2,
                    title: "B".into(),
                    ..Track::default()
                },
            ],
        };

        assert_eq!(remove_track_from_playlist(&mut pl, 0), Some(1));
        assert_eq!(pl.track_count, 1);
        assert_eq!(pl.tracks.len(), 1);
        assert_eq!(pl.tracks[0].id, 2);
        assert_eq!(remove_track_from_playlist(&mut pl, 5), None);

        // Partial preview playlist preserves hydration completeness (track_count > tracks.len()).
        pl.track_count = 50;
        assert_eq!(remove_track_from_playlist(&mut pl, 0), Some(2));
        assert_eq!(pl.track_count, 49);
        assert!(pl.tracks.is_empty());
    }

    #[test]
    fn apply_track_like_change_updates_counter_idempotently_and_reverts_cleanly() {
        let mut t = Track {
            id: 7,
            likes_count: 142,
            liked: false,
            ..Track::default()
        };
        assert!(apply_track_like_change(&mut t, true));
        assert!(t.liked);
        assert_eq!(t.likes_count, 143);

        // Repeated identical state must not double-increment.
        assert!(!apply_track_like_change(&mut t, true));
        assert_eq!(t.likes_count, 143);

        // Unlike decrements symmetrically.
        assert!(apply_track_like_change(&mut t, false));
        assert!(!t.liked);
        assert_eq!(t.likes_count, 142);

        // Zero likes saturates cleanly without underflow.
        let mut zero = Track {
            id: 8,
            likes_count: 0,
            liked: true,
            ..Track::default()
        };
        assert!(apply_track_like_change(&mut zero, false));
        assert_eq!(zero.likes_count, 0);
        assert!(apply_track_like_change(&mut zero, true));
        assert_eq!(zero.likes_count, 1);
    }

    #[test]
    fn sync_likes_vec_inserts_removes_and_restores_exact_position() {
        let t1 = Track {
            id: 1,
            likes_count: 10,
            liked: true,
            ..Track::default()
        };
        let t2 = Track {
            id: 2,
            likes_count: 20,
            liked: true,
            ..Track::default()
        };
        let t3 = Track {
            id: 3,
            likes_count: 30,
            liked: false,
            ..Track::default()
        };
        let mut likes = vec![t1, t2];

        // Liking a new track prepends it and marks it liked with incremented count.
        let (changed, removed) =
            sync_likes_vec(&mut likes, 3, true, Some(t3), None, std::iter::empty());
        assert!(changed);
        assert!(removed.is_none());
        assert_eq!(likes.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 1, 2]);
        assert!(likes[0].liked);
        assert_eq!(likes[0].likes_count, 31);

        // Unliking index 1 removes track 1 and captures its original slot & liked state.
        let (changed, removed) =
            sync_likes_vec(&mut likes, 1, false, None, None, std::iter::empty());
        assert!(changed);
        assert_eq!(likes.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 2]);
        let saved = removed.expect("removed slot");
        assert_eq!(saved.idx, 1);
        assert_eq!(saved.track.id, 1);
        assert_eq!(saved.track.likes_count, 10);

        // Rollback restores track 1 at index 1 without double-incrementing likes_count.
        let (changed, _) =
            sync_likes_vec(&mut likes, 1, true, None, Some(saved), std::iter::empty());
        assert!(changed);
        assert_eq!(likes.iter().map(|t| t.id).collect::<Vec<_>>(), vec![3, 1, 2]);
        assert_eq!(likes[1].likes_count, 10);
    }

    #[test]
    fn sync_likes_vec_preserves_order_across_all_multi_unlike_rollback_orders() {
        let mk = |id: u64| Track {
            id,
            likes_count: id * 10,
            liked: true,
            ..Track::default()
        };
        let remove_orders: &[&[u64]] = &[
            &[1, 2],
            &[2, 1],
            &[1, 2, 3],
            &[3, 2, 1],
            &[1, 3, 2],
            &[2, 1, 3],
        ];
        let restore_orders_2: &[&[u64]] = &[&[1, 2], &[2, 1]];
        let restore_orders_3: &[&[u64]] = &[
            &[1, 2, 3],
            &[1, 3, 2],
            &[2, 1, 3],
            &[2, 3, 1],
            &[3, 1, 2],
            &[3, 2, 1],
        ];

        for &rem_order in remove_orders {
            let restores = if rem_order.len() == 2 {
                restore_orders_2
            } else {
                restore_orders_3
            };
            for &res_order in restores {
                let mut likes = vec![mk(1), mk(2), mk(3), mk(4)];
                let mut pending: HashMap<u64, PendingLikeToggle> = HashMap::new();
                for (seq, &tid) in rem_order.iter().enumerate() {
                    let (changed, removed) = sync_likes_vec(
                        &mut likes,
                        tid,
                        false,
                        None,
                        None,
                        pending.values_mut().map(|p| &mut p.rollback.likes),
                    );
                    assert!(changed);
                    pending.insert(
                        tid,
                        PendingLikeToggle {
                            req_gen: (seq + 1) as u64,
                            target_liked: false,
                            rollback: LikeRollbackSlots {
                                likes: removed,
                                profile_likes: None,
                                own_profile_gen: None,
                            },
                        },
                    );
                }
                for &tid in res_order {
                    let slot = pending.remove(&tid).and_then(|p| p.rollback.likes);
                    let (changed, _) = sync_likes_vec(
                        &mut likes,
                        tid,
                        true,
                        None,
                        slot,
                        pending.values_mut().map(|p| &mut p.rollback.likes),
                    );
                    assert!(changed);
                }
                assert_eq!(
                    likes.iter().map(|t| t.id).collect::<Vec<_>>(),
                    vec![1, 2, 3, 4],
                    "remove={rem_order:?}, restore={res_order:?}"
                );
            }
        }
    }

    #[test]
    fn reconcile_loaded_likes_preserves_inflight_toggles_order_and_dedups_append() {
        let mk = |id: u64, count: u64| Track {
            id,
            likes_count: count,
            liked: true,
            ..Track::default()
        };
        let mut current = vec![mk(99, 5), mk(1, 10)];
        let mut pending = HashMap::new();
        pending.insert(
            99,
            PendingLikeToggle {
                req_gen: 1,
                target_liked: true,
                rollback: LikeRollbackSlots::default(),
            },
        );
        pending.insert(
            1,
            PendingLikeToggle {
                req_gen: 2,
                target_liked: false,
                rollback: LikeRollbackSlots::default(),
            },
        );
        pending.insert(
            2,
            PendingLikeToggle {
                req_gen: 3,
                target_liked: false,
                rollback: LikeRollbackSlots::default(),
            },
        );

        // Fresh page 1 snapshot lacks optimistic like 99 and contains both pending unlikes 1 & 2.
        reconcile_loaded_likes(
            &mut current,
            vec![mk(1, 10), mk(2, 20), mk(3, 30)],
            false,
            &mut pending,
        );
        assert_eq!(current.iter().map(|t| t.id).collect::<Vec<_>>(), vec![99, 3]);

        // Appending page 2 deduplicates track 3 and skips pending unlike 2.
        reconcile_loaded_likes(
            &mut current,
            vec![mk(3, 30), mk(2, 20), mk(4, 40)],
            true,
            &mut pending,
        );
        assert_eq!(
            current.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![99, 3, 4]
        );

        // Rolling back 1 before 2 must restore exact [99, 1, 2, 3, 4] order (not [99, 2, 1, 3, 4]).
        let slot1 = pending.remove(&1).and_then(|p| p.rollback.likes);
        let (changed1, _) = sync_likes_vec(
            &mut current,
            1,
            true,
            None,
            slot1,
            pending.values_mut().map(|p| &mut p.rollback.likes),
        );
        assert!(changed1);
        let slot2 = pending.remove(&2).and_then(|p| p.rollback.likes);
        let (changed2, _) = sync_likes_vec(
            &mut current,
            2,
            true,
            None,
            slot2,
            pending.values_mut().map(|p| &mut p.rollback.likes),
        );
        assert!(changed2);
        assert_eq!(
            current.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![99, 1, 2, 3, 4]
        );
    }
}
