// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Local Music Library orchestration methods on `MotlyApp`: startup cache hydration,
//! dedicated-thread incremental directory rescanning, native OS folder picker dispatch,
//! multi-file drag-and-drop coalescing, and `LocalPathRegistry` synchronization.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::local::scanner::{
    scan_dropped_paths, scan_local_directories, DroppedBatchResult, LocalScanResult,
};
use crate::local::{
    build_cached_entries, load_local_library_cache, normalize_path_for_id,
    sanitize_local_music_dirs, save_local_library_cache, save_local_library_cache_refs,
    LocalCachedTrack, LocalTrackMeta, MAX_LOCAL_DIR_PATH_BYTES, MAX_LOCAL_MUSIC_DIRS,
    MAX_LOCAL_TRACKS,
};
use crate::models::{AppEvent, NavTab, ToastKind, Track};

use super::MotlyApp;

const DROP_COALESCE_WINDOW: Duration = Duration::from_millis(60);

/// Trims manual text-field input and unwraps only a matching surrounding `"..."` or `'...'`
/// quote pair so folder names legitimately ending in `'` or `"` are never corrupted.
fn unwrap_manual_path_input(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        inner
    } else if let Some(inner) = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        inner
    } else {
        trimmed
    }
}

fn split_cached_entries(entries: Vec<LocalCachedTrack>) -> (Vec<Track>, Vec<LocalTrackMeta>) {
    let mut tracks = Vec::with_capacity(entries.len());
    let mut meta = Vec::with_capacity(entries.len());
    for e in entries {
        meta.push(LocalTrackMeta {
            file_size: e.file_size,
            mtime_secs: e.mtime_secs,
            has_embedded_art: e.has_embedded_art,
            standalone: e.standalone,
        });
        tracks.push(e.track);
    }
    (tracks, meta)
}

impl MotlyApp {
    /// Returns `true` only when the Local Music Library list is actually visible on screen.
    pub(super) fn is_local_view_visible(&self) -> bool {
        self.active_tab == NavTab::Local
            && !self.miniplayer_mode
            && !self.now_playing_open
            && !self.profile_view_open
    }

    /// Returns the sidebar track count even while `local_tracks` is disk-evicted off-tab/in Tray.
    pub(super) fn visible_local_track_count(&self) -> usize {
        if self.local_tracks_evicted_for_tray {
            self.local_tracks_cached_count
        } else {
            self.local_tracks.len()
        }
    }

    /// Syncs `AudioEngine`'s shared `LocalPathRegistry` prioritizing active `queue` and
    /// `recent_history` ahead of `local_tracks` so active playback, Cover Art, hidden-tray
    /// Next/Prev, AutoMix, and Cast relay never drop active tracks at `MAX_LOCAL_TRACKS`.
    pub(super) fn sync_local_path_registry(&self) {
        self.audio.local_paths().replace_all_prioritized(&[
            self.queue.as_slice(),
            &self.recent_history,
            &self.local_tracks,
        ]);
    }

    /// Loads rebuildable `local_library.json` on startup (or when entering the Local tab /
    /// restoring from System Tray) without blocking for a full disk scan, keeping only
    /// 24-byte `Copy` `LocalTrackMeta` alongside `local_tracks` (zero duplicate `Track` clones).
    pub(super) fn hydrate_local_library_on_startup(&mut self) {
        self.artwork.set_local_paths(self.audio.local_paths());
        self.local_tracks_evicted_for_tray = false;
        let has_dirs = !self.config.local_music_dirs.is_empty();
        let entries: Vec<LocalCachedTrack> =
            load_local_library_cache(&self.paths.local_library_path)
                .into_iter()
                .filter(|e| has_dirs || e.standalone)
                .collect();
        if !entries.is_empty() {
            let (tracks, meta) = split_cached_entries(entries);
            self.local_tracks_cached_count = tracks.len();
            self.local_tracks = Arc::new(tracks);
            self.local_meta = meta;
            self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
            self.local_cache_saved_rev = Some(self.local_tracks_rev);
            self.local_initial_scan_done = true;
        } else {
            self.local_tracks_cached_count = self.local_tracks.len();
        }
        self.sync_local_path_registry();
    }

    /// Returns `true` when `local_tracks` is currently populated in RAM and safely evictable
    /// to the confirmed on-disk `local_library.json` snapshot.
    pub(super) fn has_evictable_local_library(&self) -> bool {
        !self.local_scan_busy
            && !self.migration_failed_read_only
            && !self.data_purged_clean
            && !self.local_tracks.is_empty()
            && self.local_cache_saved_rev == Some(self.local_tracks_rev)
            && self.paths.local_library_path.is_file()
    }

    /// Releases `local_tracks`, `local_meta`, and unqueued `LocalPathRegistry` entries from RAM
    /// when parked in System Tray or browsing other tabs (strictly when the current revision is
    /// confirmed saved on disk and no scan is in flight). Returns `true` if memory was released.
    pub(super) fn evict_local_library_for_tray(&mut self) -> bool {
        if self.local_scan_busy
            || self.migration_failed_read_only
            || self.data_purged_clean
            || self.local_tracks.is_empty()
            || self.local_cache_saved_rev != Some(self.local_tracks_rev)
        {
            return false;
        }
        if !self.paths.local_library_path.is_file() {
            // Cache file vanished externally: clear saved stamp so we keep tracks in RAM
            // and avoid repeated `stat()` syscalls on subsequent frames.
            self.local_cache_saved_rev = None;
            return false;
        }
        self.local_tracks_cached_count = self.local_tracks.len();
        self.local_tracks = Arc::new(Vec::new());
        self.local_meta.clear();
        self.local_meta.shrink_to_fit();
        self.local_tracks_evicted_for_tray = true;
        self.sync_local_path_registry();
        true
    }

    /// Re-hydrates `local_tracks` + `local_meta` from disk if previously evicted for System Tray,
    /// ensuring mutations or rescans never overwrite `local_library.json` from an empty buffer.
    pub(super) fn ensure_local_library_hydrated(&mut self) {
        if self.local_tracks_evicted_for_tray {
            self.hydrate_local_library_on_startup();
        }
    }

    /// Spawns a bounded incremental scan of `self.config.local_music_dirs` on a dedicated
    /// OS thread (never on Tokio's compact 4-thread blocking pool), wrapped in `catch_unwind`
    /// so an unexpected panic can never leave `local_scan_busy` stuck spinning.
    pub(super) fn trigger_local_rescan(&mut self) {
        self.ensure_local_library_hydrated();
        self.local_initial_scan_done = true;
        self.local_removed_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();

        if self.config.local_music_dirs.is_empty() {
            self.local_scan_gen.fetch_add(1, Ordering::AcqRel);
            self.local_scan_busy = false;
            let mut kept_tracks = Vec::new();
            let mut kept_meta = Vec::new();
            for (t, m) in self
                .local_tracks
                .iter()
                .zip(self.local_meta.drain(..))
            {
                if m.standalone {
                    kept_tracks.push(t.clone());
                    kept_meta.push(m);
                }
            }
            kept_tracks.shrink_to_fit();
            kept_meta.shrink_to_fit();
            self.local_tracks_cached_count = kept_tracks.len();
            self.local_tracks = Arc::new(kept_tracks);
            self.local_meta = kept_meta;
            self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
            self.local_filter_cache = None;
            self.sync_local_path_registry();
            let _ = self.persist_local_library_cache_now();
            if !self.is_local_view_visible() {
                let _ = self.evict_local_library_for_tray();
            }
            return;
        }

        let my_gen = self.local_scan_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let cancel_gen = self.local_scan_gen.clone();
        let io_lock = self.local_cache_io_lock.clone();
        let cache_write_gen = self.local_cache_write_gen.clone();
        let removed_ids = self.local_removed_ids.clone();
        self.local_scan_busy = true;

        let dirs: Vec<PathBuf> = self
            .config
            .local_music_dirs
            .iter()
            .map(PathBuf::from)
            .collect();
        // Single-pass move into `existing` (cloning ONLY `standalone == true` entries instead of
        // duplicating all 10,000 tracks a second time during scan startup).
        let cached_snapshot = build_cached_entries(&self.local_tracks, &self.local_meta);
        let mut existing: HashMap<String, LocalCachedTrack> =
            HashMap::with_capacity(cached_snapshot.len());
        let mut standalone_keep: Vec<LocalCachedTrack> = Vec::new();
        for entry in cached_snapshot {
            if entry.standalone {
                standalone_keep.push(entry.clone());
            }
            existing.insert(entry.norm_path.clone(), entry);
        }
        let cache_path = self.paths.local_library_path.clone();
        let can_persist = !self.migration_failed_read_only && !self.data_purged_clean;
        let tx = self.event_tx.clone();
        let wake = self.wake_ui.clone();

        let spawned = std::thread::Builder::new()
            .name("motly-local-scan".into())
            .spawn(move || {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    let mut result = scan_local_directories(&dirs, &existing, &cancel_gen, my_gen)?;
                    // Drop the stat-reuse map early before merging/persisting to minimize peak RAM.
                    drop(existing);
                    if !standalone_keep.is_empty() {
                        let mut merged = Vec::with_capacity(
                            (standalone_keep.len() + result.entries.len()).min(MAX_LOCAL_TRACKS),
                        );
                        let mut seen: HashSet<u64> = HashSet::new();
                        let standalone_ids: HashSet<u64> =
                            standalone_keep.iter().map(|e| e.track.id).collect();
                        // Only extract folder entries matching a previously-standalone ID
                        // (avoids cloning all 10,000 directory entries into an auxiliary map).
                        let mut dir_by_id: HashMap<u64, LocalCachedTrack> = HashMap::new();
                        for e in &result.entries {
                            if standalone_ids.contains(&e.track.id) {
                                dir_by_id.insert(e.track.id, e.clone());
                            }
                        }
                        let mut promoted_dirs: Vec<LocalCachedTrack> = Vec::new();
                        // Reserve slots for every still-standalone import FIRST so all
                        // `standalone == true` entries strictly occupy `0..existing_standalone`,
                        // followed by promoted folder entries, then remaining directory entries.
                        for st in standalone_keep {
                            if merged.len() >= MAX_LOCAL_TRACKS {
                                break;
                            }
                            if seen.insert(st.track.id) {
                                if let Some(fresh_dir_entry) = dir_by_id.remove(&st.track.id) {
                                    promoted_dirs.push(fresh_dir_entry);
                                } else {
                                    merged.push(st);
                                }
                            }
                        }
                        for promoted in promoted_dirs {
                            if merged.len() >= MAX_LOCAL_TRACKS {
                                result.hit_cap = true;
                                break;
                            }
                            merged.push(promoted);
                        }
                        for dir_entry in result.entries {
                            if merged.len() >= MAX_LOCAL_TRACKS {
                                result.hit_cap = true;
                                break;
                            }
                            if seen.insert(dir_entry.track.id) {
                                merged.push(dir_entry);
                            }
                        }
                        result.entries = merged;
                    }
                    // Hold `local_cache_io_lock` across removal reconciliation, generation check,
                    // and atomic file write so Factory Reset / concurrent removals never race with
                    // disk persistence (strict lock order: `local_cache_io_lock` -> `removed_ids`).
                    let mut worker_write_gen: Option<u64> = None;
                    let mut worker_save_failed = false;
                    {
                        let _guard = io_lock.lock().unwrap_or_else(|e| e.into_inner());
                        {
                            let removed = removed_ids.lock().unwrap_or_else(|e| e.into_inner());
                            if !removed.is_empty() {
                                result.entries.retain(|e| !removed.contains(&e.track.id));
                            }
                        }
                        if can_persist && cancel_gen.load(Ordering::Acquire) == my_gen {
                            match save_local_library_cache(&cache_path, &result.entries) {
                                Ok(()) => {
                                    worker_write_gen =
                                        Some(cache_write_gen.fetch_add(1, Ordering::AcqRel) + 1);
                                }
                                Err(_) => {
                                    worker_save_failed = true;
                                }
                            }
                        }
                    }
                    result.cache_write_gen = worker_write_gen;
                    result.cache_save_failed = worker_save_failed;
                    Some(result)
                }));

                match outcome {
                    Ok(Some(result)) => {
                        let _ = tx.send(AppEvent::LocalLibraryScanned {
                            scan_gen: my_gen,
                            result,
                        });
                        (wake)();
                    }
                    Ok(None) => {}
                    Err(_) => {
                        // Unexpected panic inside scanner: clear UI spinner without wiping library.
                        let _ = tx.send(AppEvent::LocalLibraryScanned {
                            scan_gen: my_gen,
                            result: LocalScanResult {
                                aborted: true,
                                ..LocalScanResult::default()
                            },
                        });
                        (wake)();
                    }
                }
            });
        if spawned.is_err() {
            self.local_scan_busy = false;
        }
    }

    pub(super) fn trigger_add_local_folder_dialog(&mut self) {
        let title = tr(self.config.language).local_picker_title.to_string();
        let input_gen = self.local_input_gen;
        let tx = self.event_tx.clone();
        let wake = self.wake_ui.clone();
        let _ = crate::platform::folder_picker::spawn_folder_picker(title, move |path| {
            let _ = tx.send(AppEvent::LocalFolderPicked { input_gen, path });
            (wake)();
        });
    }

    /// Validates, canonicalizes, deduplicates, and adds a user-supplied folder path to
    /// `local_music_dirs`, then triggers an incremental scan.
    pub(super) fn add_local_music_dir(
        &mut self,
        ctx: &egui::Context,
        raw_path: &str,
        from_picker: bool,
    ) {
        let cleaned = if from_picker {
            raw_path
        } else {
            unwrap_manual_path_input(raw_path)
        };
        let s = tr(self.config.language);
        if cleaned.trim().is_empty() {
            return;
        }
        let path = Path::new(cleaned);
        let is_dir = fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false);
        if !is_dir {
            self.show_toast(ctx, ToastKind::Error, s.local_folder_invalid_toast);
            return;
        }

        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let Some(canon_str) = canonical.to_str() else {
            self.show_toast(ctx, ToastKind::Error, s.local_folder_invalid_toast);
            return;
        };
        if canon_str.trim().is_empty()
            || canon_str.len() > MAX_LOCAL_DIR_PATH_BYTES
            || canon_str.chars().any(|c| c.is_control())
        {
            self.show_toast(ctx, ToastKind::Error, s.local_folder_invalid_toast);
            return;
        }
        let new_key = normalize_path_for_id(&canonical);
        let already_exists = self
            .config
            .local_music_dirs
            .iter()
            .any(|d| normalize_path_for_id(Path::new(d)) == new_key);
        if already_exists {
            self.local_path_input.clear();
            self.show_toast(ctx, ToastKind::Info, s.local_folder_exists_toast);
            return;
        }

        if self.config.local_music_dirs.len() >= MAX_LOCAL_MUSIC_DIRS {
            self.show_toast(ctx, ToastKind::Error, s.local_folder_limit_toast);
            return;
        }

        self.config.local_music_dirs.push(canon_str.to_string());
        sanitize_local_music_dirs(&mut self.config.local_music_dirs);
        self.local_path_input.clear();
        self.save_config();
        self.show_toast(ctx, ToastKind::Success, s.local_folder_added_toast);
        self.trigger_local_rescan();
    }

    pub(super) fn remove_local_music_dir(&mut self, idx: usize) {
        if idx >= self.config.local_music_dirs.len() {
            return;
        }
        self.config.local_music_dirs.remove(idx);
        self.artwork.clear_local_art_cache();
        self.save_config();
        self.trigger_local_rescan();
    }

    pub(super) fn remove_local_track_at(&mut self, idx: usize) {
        self.ensure_local_library_hydrated();
        if idx >= self.local_tracks.len() {
            return;
        }
        let local_tracks = Arc::make_mut(&mut self.local_tracks);
        let removed = local_tracks.remove(idx);
        if idx < self.local_meta.len() {
            self.local_meta.remove(idx);
        }
        local_tracks.shrink_to_fit();
        self.local_meta.shrink_to_fit();
        // Record removed ID before persisting so an in-flight folder scan filters it out
        // before committing `local_library.json` (zero resurrection on hidden-window quit).
        if self.local_scan_busy {
            self.local_removed_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(removed.id);
        }
        self.local_tracks_cached_count = self.local_tracks.len();
        self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
        self.local_filter_cache = None;
        self.sync_local_path_registry();
        let _ = self.persist_local_library_cache_now();
    }

    fn persist_local_library_cache_now(&mut self) -> Result<(), String> {
        if self.migration_failed_read_only || self.data_purged_clean {
            return Ok(());
        }
        let res = {
            let _guard = self
                .local_cache_io_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let res = save_local_library_cache_refs(
                &self.paths.local_library_path,
                &self.local_tracks,
                &self.local_meta,
            );
            if res.is_ok() {
                self.local_cache_write_gen.fetch_add(1, Ordering::AcqRel);
            }
            res
        };
        if res.is_ok() {
            self.local_cache_saved_rev = Some(self.local_tracks_rev);
        }
        res
    }

    pub(super) fn apply_local_scan_result(&mut self, scan_gen: u64, mut result: LocalScanResult) {
        if scan_gen != self.local_scan_gen.load(Ordering::Acquire) {
            return;
        }
        self.local_scan_busy = false;
        self.local_tracks_evicted_for_tray = false;
        if result.aborted {
            self.local_removed_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            return;
        }

        let mut needs_repersist = false;
        let removed_ids = std::mem::take(
            &mut *self
                .local_removed_ids
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        );
        if !removed_ids.is_empty() {
            let before = result.entries.len();
            result
                .entries
                .retain(|e| !removed_ids.contains(&e.track.id));
            if result.entries.len() != before {
                needs_repersist = true;
            }
        }

        // Preserve any standalone tracks dropped while this scan was running — reserving slots
        // for them even when the folder scan reached `MAX_LOCAL_TRACKS`. Skip allocating a
        // 10,000-entry `HashSet` when there are no standalone tracks in RAM.
        if self.local_meta.iter().any(|m| m.standalone) {
            let mut seen_ids: HashSet<u64> = result.entries.iter().map(|e| e.track.id).collect();
            let mut new_standalone: Vec<LocalCachedTrack> = Vec::new();
            for (track, meta) in self.local_tracks.iter().zip(self.local_meta.iter()) {
                if meta.standalone && seen_ids.insert(track.id) {
                    new_standalone.push(LocalCachedTrack {
                        norm_path: track
                            .local_path
                            .as_deref()
                            .map(|p| normalize_path_for_id(Path::new(p)))
                            .unwrap_or_default(),
                        file_size: meta.file_size,
                        mtime_secs: meta.mtime_secs,
                        has_embedded_art: meta.has_embedded_art,
                        standalone: true,
                        track: track.clone(),
                    });
                }
            }
            if !new_standalone.is_empty() {
                needs_repersist = true;
                // `result.entries` places previously-kept standalone entries before folder entries,
                // so budget `new_standalone` against `MAX_LOCAL_TRACKS - existing_standalone` and
                // only truncate the trailing directory-entry portion.
                let existing_standalone = result.entries.iter().filter(|e| e.standalone).count();
                let add_budget = MAX_LOCAL_TRACKS.saturating_sub(existing_standalone);
                new_standalone.truncate(add_budget);
                let keep_total = MAX_LOCAL_TRACKS.saturating_sub(new_standalone.len());
                if result.entries.len() > keep_total {
                    result.entries.truncate(keep_total);
                }
                result.entries.extend(new_standalone);
            }
        }

        // Invalidate decoded local covers when cover presence changes (e.g. cover.jpg deleted/added).
        let prev_art: HashMap<u64, Option<&str>> = self
            .local_tracks
            .iter()
            .map(|t| (t.id, t.artwork_url.as_deref()))
            .collect();
        let art_changed = result.entries.iter().any(|e| {
            prev_art
                .get(&e.track.id)
                .is_some_and(|old| *old != e.track.artwork_url.as_deref())
        });
        if art_changed && result.unreadable_dirs.is_empty() {
            self.artwork.clear_local_art_cache();
        }

        let (tracks, meta) = split_cached_entries(result.entries);
        self.local_tracks_cached_count = tracks.len();
        self.local_tracks = Arc::new(tracks);
        self.local_meta = meta;
        self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
        let latest_write_gen = self.local_cache_write_gen.load(Ordering::Acquire);
        if result
            .cache_write_gen
            .is_some_and(|g| g != latest_write_gen)
            || (!result.cache_save_failed && result.cache_write_gen.is_none())
        {
            needs_repersist = true;
        }
        self.local_cache_saved_rev =
            if !needs_repersist && result.cache_write_gen == Some(latest_write_gen) {
                Some(self.local_tracks_rev)
            } else {
                None
            };
        self.local_filter_cache = None;
        self.sync_local_path_registry();
        if needs_repersist {
            let _ = self.persist_local_library_cache_now();
        }
        if self.is_local_view_visible() {
            self.scan_loaded_scripts();
        } else {
            let _ = self.evict_local_library_for_tray();
        }
    }

    /// Polls `egui` drag-and-drop events, maintains the hover overlay state, and coalesces
    /// multi-file OS drops (~60 ms window) before dispatching a single background scan thread.
    /// Returns `true` if `Escape` was consumed to dismiss the active drop overlay this frame.
    pub(super) fn handle_window_file_drops(&mut self, ctx: &egui::Context) -> bool {
        let (has_hovered, dropped_paths, escape_pressed) = ctx.input(|i| {
            let hovered = !i.raw.hovered_files.is_empty();
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect();
            let esc = i.key_pressed(egui::Key::Escape);
            (hovered, dropped, esc)
        });

        let mut consumed_escape = false;
        if !has_hovered || !dropped_paths.is_empty() {
            self.drop_esc_dismissed = false;
            self.drop_hover_active = false;
        } else if escape_pressed && self.drop_hover_active {
            self.drop_esc_dismissed = true;
            self.drop_hover_active = false;
            ctx.input_mut(|i| {
                i.events.retain(|ev| {
                    !matches!(
                        ev,
                        egui::Event::Key {
                            key: egui::Key::Escape,
                            pressed: true,
                            ..
                        }
                    )
                });
            });
            consumed_escape = true;
        } else {
            self.drop_hover_active = !self.drop_esc_dismissed;
        }

        if !dropped_paths.is_empty() {
            let remaining = MAX_LOCAL_TRACKS.saturating_sub(self.pending_dropped_paths.len());
            if remaining > 0 {
                self.pending_dropped_paths
                    .extend(dropped_paths.into_iter().take(remaining));
            }
            self.pending_drop_deadline = Some(Instant::now() + DROP_COALESCE_WINDOW);
        }

        if let Some(deadline) = self.pending_drop_deadline {
            let now_inst = Instant::now();
            if now_inst >= deadline {
                self.pending_drop_deadline = None;
                let batch = std::mem::take(&mut self.pending_dropped_paths);
                if !batch.is_empty() {
                    let input_gen = self.local_input_gen;
                    let tx = self.event_tx.clone();
                    let wake = self.wake_ui.clone();
                    let _ = std::thread::Builder::new()
                        .name("motly-local-drop".into())
                        .spawn(move || {
                            let result =
                                catch_unwind(AssertUnwindSafe(|| scan_dropped_paths(&batch)))
                                    .unwrap_or_default();
                            let _ = tx.send(AppEvent::LocalDroppedBatchReady { input_gen, result });
                            (wake)();
                        });
                }
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(now_inst));
            }
        }

        consumed_escape
    }

    pub(super) fn apply_dropped_batch_result(
        &mut self,
        ctx: &egui::Context,
        result: DroppedBatchResult,
    ) {
        let s = tr(self.config.language);
        let mut added_any_dir = false;
        let mut hit_dir_limit = false;
        if !result.added_dirs.is_empty() {
            let mut existing_keys: HashSet<String> = self
                .config
                .local_music_dirs
                .iter()
                .map(|d| normalize_path_for_id(Path::new(d)))
                .collect();
            let mut newly_added_keys: Vec<String> = Vec::new();
            for dir in result.added_dirs {
                if dir.trim().is_empty()
                    || dir.len() > MAX_LOCAL_DIR_PATH_BYTES
                    || dir.chars().any(|c| c.is_control())
                {
                    continue;
                }
                let key = normalize_path_for_id(Path::new(&dir));
                if existing_keys.contains(&key) {
                    continue;
                }
                if self.config.local_music_dirs.len() >= MAX_LOCAL_MUSIC_DIRS {
                    hit_dir_limit = true;
                    break;
                }
                existing_keys.insert(key.clone());
                self.config.local_music_dirs.push(dir);
                newly_added_keys.push(key);
            }
            if !newly_added_keys.is_empty() {
                sanitize_local_music_dirs(&mut self.config.local_music_dirs);
                let retained: HashSet<String> = self
                    .config
                    .local_music_dirs
                    .iter()
                    .map(|d| normalize_path_for_id(Path::new(d)))
                    .collect();
                added_any_dir = newly_added_keys.iter().any(|k| retained.contains(k));
                if added_any_dir {
                    self.save_config();
                    self.trigger_local_rescan();
                }
            }
        }

        if !result.tracks.is_empty() {
            self.ensure_local_library_hydrated();
            let dropped_tracks: Vec<Track> =
                result.tracks.iter().map(|e| e.track.clone()).collect();
            let mut existing_ids: HashSet<u64> = self.local_tracks.iter().map(|t| t.id).collect();
            let mut added_tracks = false;
            for entry in result.tracks {
                if self.local_tracks.len() >= MAX_LOCAL_TRACKS {
                    break;
                }
                if existing_ids.insert(entry.track.id) {
                    self.local_removed_ids
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&entry.track.id);
                    self.local_meta.push(LocalTrackMeta {
                        file_size: entry.file_size,
                        mtime_secs: entry.mtime_secs,
                        has_embedded_art: entry.has_embedded_art,
                        standalone: entry.standalone,
                    });
                    Arc::make_mut(&mut self.local_tracks).push(entry.track);
                    added_tracks = true;
                }
            }
            self.local_tracks_cached_count = self.local_tracks.len();
            if added_tracks {
                self.data_purged_clean = false;
                self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
                self.local_filter_cache = None;
                if let Err(err) = self.persist_local_library_cache_now() {
                    self.show_toast(ctx, ToastKind::Error, err);
                }
            }
            self.scan_tracks_scripts(&dropped_tracks);
            let start = self.replace_queue(dropped_tracks, 0);
            // Sync registry AFTER `replace_queue` so newly dropped tracks stay registered even
            // when `local_tracks` was already at `MAX_LOCAL_TRACKS`.
            self.sync_local_path_registry();
            if !self.is_local_view_visible() {
                let _ = self.evict_local_library_for_tray();
            }
            self.consecutive_unplayable_skips = 0;
            self.auto_skip_unplayable = true;
            self.play_queue_at_opts(start, false);
            return;
        }

        if added_any_dir {
            self.now_playing_open = false;
            self.profile_view_open = false;
            self.active_tab = NavTab::Local;
            self.show_toast(ctx, ToastKind::Success, s.local_folder_added_toast);
        } else if hit_dir_limit {
            self.show_toast(ctx, ToastKind::Error, s.local_folder_limit_toast);
        } else {
            self.show_toast(ctx, ToastKind::Info, s.local_no_audio_dropped_toast);
        }
    }
}
