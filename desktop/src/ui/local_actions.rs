// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Local Music Library orchestration methods on `MotlyApp`: startup cache hydration,
//! dedicated-thread incremental directory rescanning, native OS folder picker dispatch,
//! multi-file drag-and-drop coalescing, and `LocalPathRegistry` synchronization.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::local::scanner::{
    scan_dropped_paths, scan_local_directories, DroppedBatchResult, LocalScanResult,
};
use crate::local::{
    load_local_library_cache, normalize_path_for_id, sanitize_local_music_dirs,
    save_local_library_cache, LocalCachedTrack, MAX_LOCAL_MUSIC_DIRS, MAX_LOCAL_TRACKS,
};
use crate::models::{AppEvent, NavTab, ToastKind, Track};

use super::MotlyApp;

const DROP_COALESCE_WINDOW: Duration = Duration::from_millis(60);

impl MotlyApp {
    /// Syncs `AudioEngine`'s shared `LocalPathRegistry` with all currently known local tracks
    /// across the Local Library, active queue, and recent history so Cover Art, hidden-tray
    /// Next/Prev, AutoMix, and Cast relay always resolve local tracks deterministically.
    pub(super) fn sync_local_path_registry(&self) {
        let reg = self.audio.local_paths();
        reg.replace_all(&self.local_tracks);
        reg.register_tracks(self.queue.as_slice());
        reg.register_tracks(&self.recent_history);
    }

    /// Loads rebuildable `local_library.json` on startup without blocking for a full disk scan
    /// (including individually drag-and-dropped standalone tracks when no folders are configured),
    /// and binds `ArtworkCache` to `AudioEngine`'s shared `LocalPathRegistry`.
    pub(super) fn hydrate_local_library_on_startup(&mut self) {
        self.artwork.set_local_paths(self.audio.local_paths());
        let has_dirs = !self.config.local_music_dirs.is_empty();
        let entries: Vec<LocalCachedTrack> =
            load_local_library_cache(&self.paths.local_library_path)
                .into_iter()
                .filter(|e| has_dirs || e.standalone)
                .collect();
        if !entries.is_empty() {
            self.local_tracks = entries.iter().map(|e| e.track.clone()).collect();
            self.local_cached_entries = entries;
            self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
        }
        self.sync_local_path_registry();
    }

    /// Spawns a bounded incremental scan of `self.config.local_music_dirs` on a dedicated
    /// OS thread (never on Tokio's compact 4-thread blocking pool).
    pub(super) fn trigger_local_rescan(&mut self) {
        if self.config.local_music_dirs.is_empty() {
            self.local_scan_gen.fetch_add(1, Ordering::AcqRel);
            self.local_scan_busy = false;
            self.local_cached_entries.retain(|e| e.standalone);
            self.local_cached_entries.shrink_to_fit();
            self.local_tracks = self
                .local_cached_entries
                .iter()
                .map(|e| e.track.clone())
                .collect();
            self.local_tracks.shrink_to_fit();
            self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
            self.local_filter_cache = None;
            self.sync_local_path_registry();
            let _ = self.persist_local_library_cache_now();
            return;
        }

        let my_gen = self.local_scan_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let cancel_gen = self.local_scan_gen.clone();
        let io_lock = self.local_cache_io_lock.clone();
        self.local_scan_busy = true;

        let dirs: Vec<PathBuf> = self
            .config
            .local_music_dirs
            .iter()
            .map(PathBuf::from)
            .collect();
        let existing: HashMap<String, LocalCachedTrack> = self
            .local_cached_entries
            .iter()
            .cloned()
            .map(|e| (e.norm_path.clone(), e))
            .collect();
        let standalone_keep: Vec<LocalCachedTrack> = self
            .local_cached_entries
            .iter()
            .filter(|e| e.standalone)
            .cloned()
            .collect();
        let cache_path = self.paths.local_library_path.clone();
        let can_persist = !self.migration_failed_read_only && !self.data_purged_clean;
        let tx = self.event_tx.clone();
        let wake = self.wake_ui.clone();

        let spawned = std::thread::Builder::new()
            .name("motly-local-scan".into())
            .spawn(move || {
                let Some(mut result) =
                    scan_local_directories(&dirs, &existing, &cancel_gen, my_gen)
                else {
                    return;
                };
                if !standalone_keep.is_empty() {
                    let mut merged = Vec::with_capacity(
                        (standalone_keep.len() + result.entries.len()).min(MAX_LOCAL_TRACKS),
                    );
                    let mut seen: HashSet<u64> = HashSet::new();
                    let mut dir_by_id: HashMap<u64, LocalCachedTrack> = result
                        .entries
                        .iter()
                        .map(|e| (e.track.id, e.clone()))
                        .collect();
                    // Reserve slots for every previously standalone import FIRST (preferring the
                    // freshly scanned folder entry when the file now lives inside a configured
                    // folder) so a 10,000-track folder scan never silently evicts user drops.
                    for st in standalone_keep {
                        if merged.len() >= MAX_LOCAL_TRACKS {
                            break;
                        }
                        if seen.insert(st.track.id) {
                            if let Some(fresh_dir_entry) = dir_by_id.remove(&st.track.id) {
                                merged.push(fresh_dir_entry);
                            } else {
                                merged.push(st);
                            }
                        }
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
                if can_persist {
                    // Hold `local_cache_io_lock` across both generation check and atomic file
                    // write so Factory Reset / newer scans can never race with disk persistence.
                    let _guard = io_lock.lock().unwrap_or_else(|e| e.into_inner());
                    if cancel_gen.load(Ordering::Acquire) == my_gen {
                        let _ = save_local_library_cache(&cache_path, &result.entries);
                    }
                }
                let _ = tx.send(AppEvent::LocalLibraryScanned {
                    scan_gen: my_gen,
                    result,
                });
                (wake)();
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
    pub(super) fn add_local_music_dir(&mut self, ctx: &egui::Context, raw_path: &str) {
        let trimmed = raw_path.trim().trim_matches(['"', '\'']).trim();
        let s = tr(self.config.language);
        if trimmed.is_empty() {
            return;
        }
        let path = Path::new(trimmed);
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
            self.show_toast(
                ctx,
                ToastKind::Error,
                format!("Folder limit reached (max {MAX_LOCAL_MUSIC_DIRS} folders)"),
            );
            return;
        }

        self.config.local_music_dirs.push(canon_str.to_string());
        sanitize_local_music_dirs(&mut self.config.local_music_dirs);
        let retained = self
            .config
            .local_music_dirs
            .iter()
            .any(|d| normalize_path_for_id(Path::new(d)) == new_key);
        if !retained {
            self.show_toast(ctx, ToastKind::Error, s.local_folder_invalid_toast);
            return;
        }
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
        if idx >= self.local_tracks.len() {
            return;
        }
        // Invalidate any in-flight scan so an older scan result cannot resurrect the removed track.
        self.local_scan_gen.fetch_add(1, Ordering::AcqRel);
        self.local_scan_busy = false;

        let removed = self.local_tracks.remove(idx);
        self.local_tracks.shrink_to_fit();
        self.local_cached_entries
            .retain(|e| e.track.id != removed.id);
        self.local_cached_entries.shrink_to_fit();
        self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
        self.local_filter_cache = None;
        self.sync_local_path_registry();
        let _ = self.persist_local_library_cache_now();
    }

    fn persist_local_library_cache_now(&self) -> Result<(), String> {
        if self.migration_failed_read_only || self.data_purged_clean {
            return Ok(());
        }
        let _guard = self
            .local_cache_io_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        save_local_library_cache(&self.paths.local_library_path, &self.local_cached_entries)
    }

    pub(super) fn apply_local_scan_result(&mut self, scan_gen: u64, mut result: LocalScanResult) {
        if scan_gen != self.local_scan_gen.load(Ordering::Acquire) {
            return;
        }
        self.local_scan_busy = false;

        // Preserve any standalone tracks dropped while this scan was running.
        let mut seen_ids: HashSet<u64> = result.entries.iter().map(|e| e.track.id).collect();
        let mut merged_new_standalone = false;
        for existing in &self.local_cached_entries {
            if existing.standalone
                && result.entries.len() < MAX_LOCAL_TRACKS
                && seen_ids.insert(existing.track.id)
            {
                result.entries.push(existing.clone());
                merged_new_standalone = true;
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

        self.local_tracks = result.entries.iter().map(|e| e.track.clone()).collect();
        self.local_cached_entries = result.entries;
        self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
        self.local_filter_cache = None;
        self.sync_local_path_registry();
        if merged_new_standalone {
            let _ = self.persist_local_library_cache_now();
        }
        if self.active_tab == NavTab::Local {
            self.scan_loaded_scripts();
        }
    }

    /// Polls `egui` drag-and-drop events, maintains the hover overlay state, and coalesces
    /// multi-file OS drops (~60 ms window) before dispatching a single background scan thread.
    pub(super) fn handle_window_file_drops(&mut self, ctx: &egui::Context) {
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

        if !dropped_paths.is_empty() || escape_pressed {
            self.drop_hover_active = false;
        } else {
            self.drop_hover_active = has_hovered;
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
                            let result = scan_dropped_paths(&batch);
                            let _ = tx.send(AppEvent::LocalDroppedBatchReady { input_gen, result });
                            (wake)();
                        });
                }
            } else {
                ctx.request_repaint_after(deadline.saturating_duration_since(now_inst));
            }
        }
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
            let dropped_tracks: Vec<Track> =
                result.tracks.iter().map(|e| e.track.clone()).collect();
            let mut existing_ids: HashSet<u64> = self.local_tracks.iter().map(|t| t.id).collect();
            let mut added_tracks = false;
            for entry in result.tracks {
                if self.local_tracks.len() >= MAX_LOCAL_TRACKS {
                    break;
                }
                if existing_ids.insert(entry.track.id) {
                    self.local_tracks.push(entry.track.clone());
                    self.local_cached_entries.push(entry);
                    added_tracks = true;
                }
            }
            if added_tracks {
                self.data_purged_clean = false;
                self.local_tracks_rev = self.local_tracks_rev.wrapping_add(1);
                self.local_filter_cache = None;
                if let Err(err) = self.persist_local_library_cache_now() {
                    self.show_toast(ctx, ToastKind::Error, err);
                }
            }
            self.sync_local_path_registry();
            self.scan_tracks_scripts(&dropped_tracks);
            let start = self.replace_queue(dropped_tracks, 0);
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
            self.show_toast(
                ctx,
                ToastKind::Error,
                format!("Folder limit reached (max {MAX_LOCAL_MUSIC_DIRS} folders)"),
            );
        } else {
            self.show_toast(ctx, ToastKind::Info, s.local_no_audio_dropped_toast);
        }
    }
}
