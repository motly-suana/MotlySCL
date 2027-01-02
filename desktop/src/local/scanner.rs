// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Incremental, bounded directory & drag-and-drop scanner for Local Music Library.
//!
//! Runs strictly on a dedicated `std::thread::Builder` OS thread (never on Tokio's compact
//! 4-thread blocking pool) and uses `(norm_path, file_size, mtime_secs)` to skip unchanged
//! files on re-scans in milliseconds with 0% background CPU.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use crate::local::tags::{
    dir_has_folder_cover, is_supported_audio_extension, parse_audio_file_metadata,
};
use crate::local::{
    local_art_key, local_track_id_from_norm_path, normalize_path_for_id, LocalCachedTrack,
    MAX_LOCAL_TRACKS,
};
use crate::models::Track;

pub const MAX_SCAN_DEPTH: usize = 16;
/// Hard ceiling on visited directories per scan so accidentally adding `/` or `C:\` can never
/// grow `visited_dirs` unboundedly in RAM.
pub const MAX_SCAN_DIRS: usize = 50_000;

fn cmp_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

#[derive(Debug, Clone, Default)]
pub struct LocalScanResult {
    pub entries: Vec<LocalCachedTrack>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub skipped_unsupported: usize,
    pub hit_cap: bool,
    /// `true` if the background scan panicked unexpectedly so UI clears `local_scan_busy`
    /// without overwriting the existing library.
    pub aborted: bool,
    /// Monotonic `local_cache_write_gen` stamped when the scan worker successfully persisted
    /// `entries` to `local_library.json` (`None` if persistence was skipped or failed).
    pub cache_write_gen: Option<u64>,
    /// `true` if the scan worker attempted to write `local_library.json` and hit an I/O or
    /// size-cap error (avoids synchronously retrying the exact same failing write on the UI thread).
    pub cache_save_failed: bool,
    /// Normalized directory prefixes that failed to open or encountered non-transient read
    /// errors (e.g. unplugged USB/NAS root or unreadable subfolder); cached tracks beneath
    /// these directories are preserved cleanly.
    pub unreadable_dirs: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DroppedBatchResult {
    pub tracks: Vec<LocalCachedTrack>,
    pub added_dirs: Vec<String>,
}

fn file_mtime_secs(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn canonical_or_owned(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn build_cached_track(
    path: &Path,
    norm_path: String,
    file_size: u64,
    mtime_secs: u64,
    dir_has_cover: bool,
    standalone: bool,
) -> Option<LocalCachedTrack> {
    // Reject non-UTF-8 Unix filenames rather than storing lossy replacement paths that fail to open.
    let path_str = path.to_str()?;
    let parsed = parse_audio_file_metadata(path).ok()?;
    let id = local_track_id_from_norm_path(&norm_path);
    let has_art = parsed.has_embedded_art || dir_has_cover;
    let artwork_url = has_art.then(|| local_art_key(id));
    let track = Track {
        id,
        urn: format!("local:tracks:{id}"),
        title: parsed.title,
        artist: parsed.artist,
        uploader_name: parsed.album,
        artist_id: None,
        artist_urn: None,
        artist_avatar_url: None,
        duration_ms: parsed.duration_ms,
        artwork_url,
        permalink_url: None,
        track_authorization: None,
        created_at: None,
        genre: parsed.genre,
        waveform_url: None,
        playback_count: 0,
        likes_count: 0,
        reposts_count: 0,
        comment_count: 0,
        is_go_plus: false,
        liked: false,
        local_path: Some(path_str.to_string()),
        local_has_real_tags: parsed.has_real_tags,
    };
    Some(LocalCachedTrack {
        norm_path,
        file_size,
        mtime_secs,
        has_embedded_art: parsed.has_embedded_art,
        standalone,
        track,
    })
}

fn path_is_under_root(norm_path: &str, root_key: &str) -> bool {
    if norm_path == root_key {
        return true;
    }
    // Handles both POSIX `/` and Windows drive roots (`e:/`) whose normalized form keeps `/`.
    if root_key.ends_with('/') {
        return norm_path.starts_with(root_key);
    }
    if let Some(rest) = norm_path.strip_prefix(root_key) {
        return rest.starts_with('/');
    }
    false
}

/// Incrementally scans `dirs`, moving unchanged entries out of `existing` (zero per-track clones)
/// whenever `(norm_path, size, mtime_secs)` match. Returns `None` if cancelled via `cancel_gen != my_gen`.
pub fn scan_local_directories(
    dirs: &[PathBuf],
    existing: &mut HashMap<u64, LocalCachedTrack>,
    cancel_gen: &AtomicU64,
    my_gen: u64,
) -> Option<LocalScanResult> {
    let mut visited_dirs: HashSet<String> = HashSet::new();
    let mut seen_tracks: HashSet<u64> = HashSet::new();
    let mut out = LocalScanResult::default();

    for root in dirs {
        if cancel_gen.load(Ordering::Acquire) != my_gen {
            return None;
        }
        let root_canon = canonical_or_owned(root);
        let mut failed_dirs: Vec<String> = Vec::new();
        walk_dir(
            &root_canon,
            0,
            existing,
            &mut visited_dirs,
            &mut seen_tracks,
            cancel_gen,
            my_gen,
            &mut failed_dirs,
            &mut out,
        )?;
        if !failed_dirs.is_empty() {
            // Preserve previously cached tracks ONLY beneath specific directories that
            // failed to open/read (e.g. unplugged USB root or unreadable subfolder), never
            // resurrecting intentionally deleted tracks from readable sibling directories.
            for dir_key in &failed_dirs {
                out.unreadable_dirs.push(dir_key.clone());
            }
            let preserve_ids: Vec<u64> = existing
                .iter()
                .filter(|(_, cached)| {
                    !cached.standalone
                        && failed_dirs
                            .iter()
                            .any(|d| path_is_under_root(&cached.norm_path, d))
                })
                .map(|(&id, _)| id)
                .collect();
            for id in preserve_ids {
                if out.entries.len() >= MAX_LOCAL_TRACKS {
                    out.hit_cap = true;
                    break;
                }
                if let Some(cached) = existing.remove(&id) {
                    if seen_tracks.insert(cached.track.id) {
                        out.entries.push(cached);
                    }
                }
            }
        }
        if out.hit_cap {
            break;
        }
    }

    out.entries.sort_by(|a, b| {
        cmp_case_insensitive(&a.track.artist, &b.track.artist)
            .then_with(|| cmp_case_insensitive(&a.track.title, &b.track.title))
            .then_with(|| a.norm_path.cmp(&b.norm_path))
    });

    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn walk_dir(
    dir: &Path,
    depth: usize,
    existing: &mut HashMap<u64, LocalCachedTrack>,
    visited_dirs: &mut HashSet<String>,
    seen_tracks: &mut HashSet<u64>,
    cancel_gen: &AtomicU64,
    my_gen: u64,
    failed_dirs: &mut Vec<String>,
    out: &mut LocalScanResult,
) -> Option<()> {
    if depth > MAX_SCAN_DEPTH {
        return Some(());
    }
    if cancel_gen.load(Ordering::Acquire) != my_gen {
        return None;
    }

    let canon_dir = canonical_or_owned(dir);
    let dir_key = normalize_path_for_id(&canon_dir);
    if visited_dirs.len() >= MAX_SCAN_DIRS || !visited_dirs.insert(dir_key.clone()) {
        // Symlink loop, overlapping user folder, or broad root cap — skip cleanly.
        return Some(());
    }

    let Ok(read_dir) = fs::read_dir(&canon_dir) else {
        failed_dirs.push(dir_key);
        return Some(());
    };
    let dir_has_cover = dir_has_folder_cover(&canon_dir);
    let mut dir_entry_error = false;

    for entry_res in read_dir {
        let Ok(entry) = entry_res else {
            dir_entry_error = true;
            continue;
        };
        if cancel_gen.load(Ordering::Acquire) != my_gen {
            return None;
        }
        if out.entries.len() >= MAX_LOCAL_TRACKS {
            out.hit_cap = true;
            return Some(());
        }

        let path = entry.path();
        let sym_meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(err) => {
                // Ignore transient NotFound (file removed between read_dir and stat) so a
                // deleted file does not mark the directory unreadable and resurrect deletions.
                if err.kind() != std::io::ErrorKind::NotFound {
                    dir_entry_error = true;
                }
                continue;
            }
        };
        let ftype = sym_meta.file_type();

        if ftype.is_dir() {
            walk_dir(
                &path,
                depth + 1,
                existing,
                visited_dirs,
                seen_tracks,
                cancel_gen,
                my_gen,
                failed_dirs,
                out,
            )?;
            continue;
        }

        // Follow symlinks carefully: visited_dirs guards directory cycles; files must be regular.
        let (target_path, meta) = if ftype.is_symlink() {
            let Ok(target_meta) = fs::metadata(&path) else {
                continue;
            };
            if target_meta.is_dir() {
                walk_dir(
                    &path,
                    depth + 1,
                    existing,
                    visited_dirs,
                    seen_tracks,
                    cancel_gen,
                    my_gen,
                    failed_dirs,
                    out,
                )?;
                continue;
            }
            if !target_meta.is_file() {
                continue;
            }
            (canonical_or_owned(&path), target_meta)
        } else if ftype.is_file() {
            (canonical_or_owned(&path), sym_meta)
        } else {
            // Skip FIFOs, sockets, device nodes.
            continue;
        };

        if !is_supported_audio_extension(&target_path) {
            continue;
        }

        let norm_path = normalize_path_for_id(&target_path);
        let track_id = local_track_id_from_norm_path(&norm_path);
        if seen_tracks.contains(&track_id) {
            continue;
        }
        let size = meta.len();
        let mtime = file_mtime_secs(&meta);

        let reused_match = if existing.get(&track_id).is_some_and(|c| {
            c.norm_path == norm_path && c.file_size == size && mtime != 0 && c.mtime_secs == mtime
        }) {
            existing.remove(&track_id)
        } else {
            None
        };
        if let Some(mut reused) = reused_match {
            if seen_tracks.insert(reused.track.id) {
                reused.standalone = false;
                let has_art = reused.has_embedded_art || dir_has_cover;
                reused.track.artwork_url = has_art.then(|| local_art_key(reused.track.id));
                out.entries.push(reused);
            }
            continue;
        }

        match build_cached_track(&target_path, norm_path, size, mtime, dir_has_cover, false) {
            Some(built) => {
                if seen_tracks.insert(built.track.id) {
                    out.entries.push(built);
                }
            }
            None => {
                out.skipped_unsupported += 1;
            }
        }
    }

    if dir_entry_error {
        failed_dirs.push(dir_key);
    }

    Some(())
}

/// Processes a coalesced batch of drag-and-dropped OS paths (mixed audio files & folders).
pub fn scan_dropped_paths(paths: &[PathBuf]) -> DroppedBatchResult {
    let mut out = DroppedBatchResult::default();
    let mut seen_ids: HashSet<u64> = HashSet::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();

    for raw in paths {
        let Ok(meta) = fs::metadata(raw) else {
            continue;
        };
        let canon = canonical_or_owned(raw);
        if meta.is_dir() {
            let Some(dir_str) = canon.to_str() else {
                continue;
            };
            let key = normalize_path_for_id(&canon);
            if seen_dirs.insert(key) {
                out.added_dirs.push(dir_str.to_string());
            }
            continue;
        }
        if !meta.is_file() || !is_supported_audio_extension(&canon) {
            continue;
        }
        if out.tracks.len() >= MAX_LOCAL_TRACKS {
            break;
        }
        let norm = normalize_path_for_id(&canon);
        let size = meta.len();
        let mtime = file_mtime_secs(&meta);
        let dir_has_cover = canon.parent().is_some_and(dir_has_folder_cover);
        if let Some(entry) = build_cached_track(&canon, norm, size, mtime, dir_has_cover, true) {
            if seen_ids.insert(entry.track.id) {
                out.tracks.push(entry);
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_minimal_wav(duration_bytes: usize) -> Vec<u8> {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&176_400u32.to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(duration_bytes as u32).to_le_bytes());
        wav.resize(wav.len() + duration_bytes, 0);
        wav
    }

    #[test]
    fn scanner_indexes_supported_files_reuses_cache_and_skips_non_audio() {
        let root = std::env::temp_dir().join(format!("motly_scan_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("Artist - Track.wav"), make_minimal_wav(176_400)).unwrap();
        fs::write(root.join("sub/notes.txt"), b"not audio").unwrap();
        // Fake .ogg containing Vorbis header must be skipped
        fs::write(
            root.join("sub/vorbis.ogg"),
            b"OggS\0\x02\0\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\x01\x07\x01vorbis",
        )
        .unwrap();

        let gen = AtomicU64::new(1);
        let mut empty = HashMap::new();
        let res1 =
            scan_local_directories(std::slice::from_ref(&root), &mut empty, &gen, 1).unwrap();
        assert_eq!(res1.entries.len(), 1);
        assert_eq!(res1.entries[0].track.artist, "Artist");
        assert_eq!(res1.entries[0].track.title, "Track");
        assert_eq!(res1.entries[0].track.duration_ms, 1000);
        assert_eq!(res1.skipped_unsupported, 1);

        // Incremental rescan moves entries out of existing cache without cloning.
        let mut existing: HashMap<u64, LocalCachedTrack> = res1
            .entries
            .iter()
            .map(|e| (e.track.id, e.clone()))
            .collect();
        let res2 =
            scan_local_directories(std::slice::from_ref(&root), &mut existing, &gen, 1).unwrap();
        assert_eq!(res2.entries.len(), 1);
        assert_eq!(res2.entries[0].track.id, res1.entries[0].track.id);
        assert!(existing.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_is_under_root_handles_posix_and_windows_drive_roots() {
        assert!(path_is_under_root("/music/a.flac", "/"));
        assert!(path_is_under_root("e:/artist/song.flac", "e:/"));
        assert!(!path_is_under_root("d:/artist/song.flac", "e:/"));
        assert!(path_is_under_root("/music/rock/a.mp3", "/music"));
        assert!(!path_is_under_root("/music2/rock/a.mp3", "/music"));
    }
}
