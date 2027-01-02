// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Local Music Library core: deterministic top-bit track IDs, path normalization,
//! thread-safe in-RAM path registry, and rebuildable `local_library.json` metadata cache.

pub mod scanner;
pub mod tags;

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use unicode_normalization::UnicodeNormalization;

use crate::config::write_atomic_private_opts;
use crate::models::{StreamQuality, Track};

/// Top bit reserved for local filesystem tracks so local track IDs can never collide
/// with positive SoundCloud track IDs (`1..~10^10`).
pub const LOCAL_TRACK_ID_BIT: u64 = 1u64 << 63;

/// Internal cache/LRU URI scheme for lazily-decoded local cover art.
/// Never sent over HTTP or leaked to external APIs.
pub const LOCAL_ART_PREFIX: &str = "local-art://";

pub const MAX_LOCAL_TRACKS: usize = 10_000;
/// Capacity of `LocalPathRegistry`: exceeds `MAX_LOCAL_TRACKS` by 2,048 headroom so active
/// `queue` and `recent_history` tracks never displace tail `local_tracks` at the 10,000 cap.
pub const MAX_LOCAL_PATH_REGISTRY_ENTRIES: usize = MAX_LOCAL_TRACKS + 2_048;
pub const MAX_LOCAL_MUSIC_DIRS: usize = 64;
pub const MAX_LOCAL_DIR_PATH_BYTES: usize = 2048;
const MAX_LOCAL_CACHE_READ_BYTES: usize = 16 * 1024 * 1024;
const LOCAL_LIBRARY_CACHE_VERSION: u32 = 1;

#[inline]
pub const fn is_local_track_id(id: u64) -> bool {
    (id & LOCAL_TRACK_ID_BIT) != 0
}

/// Normalizes a filesystem path into a canonical OS-accurate key before hashing so
/// scanner paths, native pickers, and drag-and-drop always hash to the exact same ID
/// without collapsing genuinely distinct files on case-sensitive Unix/macOS volumes.
pub fn normalize_path_for_id(path: &Path) -> String {
    let raw = path.to_string_lossy();

    #[cfg(target_os = "windows")]
    {
        let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(win) = raw.strip_prefix(r"\\?\") {
            win.to_string()
        } else {
            raw.into_owned()
        };
        let nfc: String = stripped.nfc().collect();
        let mut norm = nfc.replace('\\', "/");
        while norm.len() > 1 && norm.ends_with('/') {
            let bytes = norm.as_bytes();
            if bytes.len() == 3 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
                break;
            }
            norm.pop();
        }
        norm.to_lowercase()
    }

    #[cfg(target_os = "macos")]
    {
        let mut norm: String = raw.nfc().collect();
        while norm.len() > 1 && norm.ends_with('/') {
            norm.pop();
        }
        norm
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let mut norm = raw.into_owned();
        while norm.len() > 1 && norm.ends_with('/') {
            norm.pop();
        }
        norm
    }
}

/// Deterministic 64-bit FNV-1a hash with `LOCAL_TRACK_ID_BIT` set from an already-normalized path.
pub fn local_track_id_from_norm_path(norm_path: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = FNV_OFFSET;
    for b in norm_path.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    let id = LOCAL_TRACK_ID_BIT | (h & !LOCAL_TRACK_ID_BIT);
    // Avoid the degenerate value `LOCAL_TRACK_ID_BIT | 0` just in case.
    if id == LOCAL_TRACK_ID_BIT {
        LOCAL_TRACK_ID_BIT | 1
    } else {
        id
    }
}

/// Deterministic 64-bit FNV-1a hash with `LOCAL_TRACK_ID_BIT` set.
/// Stable across process restarts and Rust toolchain upgrades (`DefaultHasher` is never used).
#[cfg(test)]
pub fn canonical_local_track_id(path: &Path) -> u64 {
    let key = normalize_path_for_id(path);
    local_track_id_from_norm_path(&key)
}

/// Builds the opaque internal `ArtworkCache` key for a local track.
pub fn local_art_key(track_id: u64) -> String {
    format!("{LOCAL_ART_PREFIX}{track_id}")
}

/// Strictly parses `local-art://<decimal-u64>`, rejecting path separators, `..`,
/// queries, fragments, or non-local track IDs.
pub fn parse_local_art_key(url: &str) -> Option<u64> {
    let rest = url.strip_prefix(LOCAL_ART_PREFIX)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id = rest.parse::<u64>().ok()?;
    is_local_track_id(id).then_some(id)
}

/// Sanitizes persisted `local_music_dirs` without touching the disk (safe for offline
/// USB/NAS drives during startup `AppConfig::hydrate`) while preserving valid OS folder
/// names that contain leading or trailing spaces.
pub fn sanitize_local_music_dirs(dirs: &mut Vec<String>) {
    let mut seen = HashSet::new();
    let mut clean = Vec::with_capacity(dirs.len().min(MAX_LOCAL_MUSIC_DIRS));
    for raw in dirs.drain(..) {
        if raw.trim().is_empty()
            || raw.len() > MAX_LOCAL_DIR_PATH_BYTES
            || raw.chars().any(|c| c.is_control())
        {
            continue;
        }
        let key = normalize_path_for_id(Path::new(&raw));
        if seen.insert(key) {
            clean.push(raw);
            if clean.len() >= MAX_LOCAL_MUSIC_DIRS {
                break;
            }
        }
    }
    *dirs = clean;
}

/// Maps a local audio file's extension to its compact player-bar quality badge tier.
pub fn stream_quality_for_local_path(path: &Path) -> StreamQuality {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("flac") => StreamQuality::LocalFlac,
        Some("wav") => StreamQuality::LocalWav,
        Some("m4a") => StreamQuality::LocalM4a,
        Some("opus" | "ogg") => StreamQuality::LocalOpus,
        _ => StreamQuality::LocalMp3,
    }
}

/// Opens a local file safely without blocking on swapped Unix FIFOs (`O_NONBLOCK`) and
/// optionally refusing final-component symlinks (`O_NOFOLLOW` for companion `.lrc`/cover files),
/// then verifies `file.metadata()?.is_file()` on the opened descriptor to prevent TOCTOU races.
pub fn open_regular_file_safe(path: &Path, no_follow: bool) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut flags = crate::platform::unix_o_nonblock();
        if no_follow {
            flags |= crate::platform::unix_o_nofollow();
        }
        if flags != 0 {
            opts.custom_flags(flags);
        }
    }
    // On Windows we deliberately check `symlink_metadata` instead of passing
    // `FILE_FLAG_OPEN_REPARSE_POINT` so OneDrive Files On-Demand / WOF-compressed folders
    // still hydrate normally when reading companion `.lrc` / folder cover files.
    #[cfg(not(unix))]
    if no_follow {
        let meta = fs::symlink_metadata(path)?;
        if !meta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Refusing to open non-regular or symlink companion path",
            ));
        }
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing to open non-regular file",
        ));
    }
    Ok(file)
}

/// Checks that `path` exists as a regular filesystem file (never a FIFO, socket, or device
/// node that could block indefinitely on `read`).
pub fn is_safe_regular_audio_file(path: &Path) -> bool {
    open_regular_file_safe(path, false).is_ok()
}

/// Thread-safe in-RAM lookup table mapping `local track_id -> PathBuf`.
/// Shared between `MotlyApp`, `AudioEngine`, `HeadlessController`, and `ArtworkCache` so
/// hidden-tray Next/Prev, AutoMix crossfade, Cast relay, and lazy cover art always resolve
/// local tracks without leaking raw paths into URIs or hitting disk unnecessarily.
#[derive(Clone, Default)]
pub struct LocalPathRegistry {
    inner: Arc<RwLock<HashMap<u64, PathBuf>>>,
}

impl LocalPathRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces all registered paths in a single write lock, prioritizing earlier groups
    /// (e.g. active `queue`, then `recent_history`, then `local_tracks`) with headroom above
    /// `MAX_LOCAL_TRACKS` so neither active tracks nor tail library tracks are evicted.
    pub fn replace_all_prioritized(&self, groups: &[&[Track]]) {
        if let Ok(mut guard) = self.inner.write() {
            guard.clear();
            for group in groups {
                for t in *group {
                    if guard.len() >= MAX_LOCAL_PATH_REGISTRY_ENTRIES {
                        break;
                    }
                    if is_local_track_id(t.id) {
                        if let Some(ref p) = t.local_path {
                            guard.entry(t.id).or_insert_with(|| PathBuf::from(p));
                        }
                    }
                }
                if guard.len() >= MAX_LOCAL_PATH_REGISTRY_ENTRIES {
                    break;
                }
            }
            guard.shrink_to_fit();
        }
    }

    pub fn resolve(&self, track_id: u64) -> Option<PathBuf> {
        if !is_local_track_id(track_id) {
            return None;
        }
        self.inner
            .read()
            .ok()
            .and_then(|g| g.get(&track_id).cloned())
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.write() {
            guard.clear();
            guard.shrink_to_fit();
        }
    }
}

/// Lightweight per-track scan metadata held alongside `MotlyApp::local_tracks` in RAM
/// (24-byte `Copy` struct with zero heap allocations per track; `norm_path` is derived on
/// demand from `Track::local_path` only when persisting or starting a rescan).
#[derive(Debug, Clone, Copy)]
pub struct LocalTrackMeta {
    pub file_size: u64,
    pub mtime_secs: u64,
    pub has_embedded_art: bool,
    pub standalone: bool,
}

/// Builds the incremental-rescan stat map (keyed by `track.id` so `norm_path` is never
/// duplicated as a second heap `String`) plus preserved standalone tracks in a single pass,
/// avoiding an intermediate `Vec<LocalCachedTrack>` snapshot.
pub fn build_cached_scan_state(
    tracks: &[Track],
    meta: &[LocalTrackMeta],
) -> (HashMap<u64, LocalCachedTrack>, Vec<LocalCachedTrack>) {
    let len = tracks.len().min(meta.len());
    let mut existing: HashMap<u64, LocalCachedTrack> = HashMap::with_capacity(len);
    let mut standalone_keep: Vec<LocalCachedTrack> = Vec::new();
    for (t, m) in tracks.iter().zip(meta.iter()) {
        let entry = LocalCachedTrack {
            norm_path: t
                .local_path
                .as_deref()
                .map(|p| normalize_path_for_id(Path::new(p)))
                .unwrap_or_default(),
            file_size: m.file_size,
            mtime_secs: m.mtime_secs,
            has_embedded_art: m.has_embedded_art,
            standalone: m.standalone,
            track: t.clone(),
        };
        if entry.standalone {
            standalone_keep.push(entry.clone());
        }
        existing.insert(entry.track.id, entry);
    }
    (existing, standalone_keep)
}

/// Persisted metadata entry for one local file inside rebuildable `local_library.json`.
/// Never stores raw cover-art bytes (only `has_embedded_art: bool`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalCachedTrack {
    pub norm_path: String,
    pub file_size: u64,
    pub mtime_secs: u64,
    #[serde(default)]
    pub has_embedded_art: bool,
    /// `true` for individually drag-and-dropped tracks outside configured `local_music_dirs`
    /// so folder rescans preserve them instead of discarding them.
    #[serde(default)]
    pub standalone: bool,
    pub track: Track,
}

#[derive(Debug, Deserialize)]
struct LocalLibraryFile {
    version: u32,
    entries: Vec<LocalCachedTrack>,
}

#[derive(Serialize)]
struct LocalLibraryFileRef<'a, T: Serialize> {
    version: u32,
    entries: &'a [T],
}

#[derive(Serialize)]
struct LocalCachedTrackRef<'a> {
    norm_path: String,
    file_size: u64,
    mtime_secs: u64,
    has_embedded_art: bool,
    standalone: bool,
    track: &'a Track,
}

/// Loads rebuildable `local_library.json` with a strict 16 MiB cap (returns empty on miss/error).
pub fn load_local_library_cache(path: &Path) -> Vec<LocalCachedTrack> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Vec::new();
    };
    if !meta.file_type().is_file() || meta.len() > MAX_LOCAL_CACHE_READ_BYTES as u64 {
        return Vec::new();
    }
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut buf = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
    if file
        .take(MAX_LOCAL_CACHE_READ_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() > MAX_LOCAL_CACHE_READ_BYTES
    {
        return Vec::new();
    }
    let Ok(parsed) = serde_json::from_slice::<LocalLibraryFile>(&buf) else {
        return Vec::new();
    };
    if parsed.version != LOCAL_LIBRARY_CACHE_VERSION {
        return Vec::new();
    }
    parsed
        .entries
        .into_iter()
        .filter(|e| is_local_track_id(e.track.id) && e.track.local_path.is_some())
        .take(MAX_LOCAL_TRACKS)
        .collect()
}

fn write_serialized_local_cache<T: Serialize>(path: &Path, entries: &[T]) -> Result<(), String> {
    let payload = LocalLibraryFileRef {
        version: LOCAL_LIBRARY_CACHE_VERSION,
        entries: &entries[..entries.len().min(MAX_LOCAL_TRACKS)],
    };
    let json = serde_json::to_vec(&payload)
        .map_err(|e| format!("Failed to serialize local library cache: {e}"))?;
    if json.len() > MAX_LOCAL_CACHE_READ_BYTES {
        return Err(format!(
            "Local library cache exceeds {} MiB safety cap ({} bytes)",
            MAX_LOCAL_CACHE_READ_BYTES / (1024 * 1024),
            json.len()
        ));
    }
    write_atomic_private_opts(path, &json, false, false)
        .map_err(|e| format!("Failed to save local library cache: {e}"))
}

/// Persists rebuildable `local_library.json` via atomic `0o600` non-blocking write without
/// cloning `entries`. Enforces the same byte ceiling as `load_local_library_cache`.
pub fn save_local_library_cache(path: &Path, entries: &[LocalCachedTrack]) -> Result<(), String> {
    write_serialized_local_cache(path, entries)
}

/// Persists rebuildable `local_library.json` directly from borrowed `(tracks, meta)` slices
/// without cloning `Track` structs on the UI thread (eliminates ~12 MB transient spikes).
pub fn save_local_library_cache_refs(
    path: &Path,
    tracks: &[Track],
    meta: &[LocalTrackMeta],
) -> Result<(), String> {
    let count = tracks.len().min(meta.len()).min(MAX_LOCAL_TRACKS);
    let mut borrowed = Vec::with_capacity(count);
    for (t, m) in tracks.iter().zip(meta.iter()).take(count) {
        borrowed.push(LocalCachedTrackRef {
            norm_path: t
                .local_path
                .as_deref()
                .map(|p| normalize_path_for_id(Path::new(p)))
                .unwrap_or_default(),
            file_size: m.file_size,
            mtime_secs: m.mtime_secs,
            has_embedded_art: m.has_embedded_art,
            standalone: m.standalone,
            track: t,
        });
    }
    write_serialized_local_cache(path, &borrowed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_local_id_is_deterministic_and_sets_top_bit() {
        let p = Path::new("/music/Artist/01 - Song.flac");
        let id1 = canonical_local_track_id(p);
        let id2 = canonical_local_track_id(p);
        assert_eq!(id1, id2);
        assert!(is_local_track_id(id1));
        assert!(!is_local_track_id(123_456_789));
        assert!(!is_local_track_id(0));
    }

    #[test]
    fn normalize_path_respects_platform_semantics() {
        assert_eq!(
            normalize_path_for_id(Path::new("/music/rock/")),
            "/music/rock"
        );
        assert_eq!(normalize_path_for_id(Path::new("/")), "/");

        #[cfg(target_os = "windows")]
        {
            let raw = Path::new(r"\\?\C:\Users\Test\song.mp3");
            let plain = Path::new(r"C:\Users\Test\Song.mp3");
            assert_eq!(normalize_path_for_id(raw), normalize_path_for_id(plain));

            let unc_verbatim = Path::new(r"\\?\UNC\nas\music\a.flac");
            let unc_plain = Path::new(r"\\nas\music\a.flac");
            assert_eq!(
                normalize_path_for_id(unc_verbatim),
                normalize_path_for_id(unc_plain)
            );
        }

        #[cfg(target_os = "macos")]
        {
            let nfd = Path::new("/music/Cafe\u{0301}.mp3");
            let nfc = Path::new("/music/Caf\u{00e9}.mp3");
            assert_eq!(normalize_path_for_id(nfd), normalize_path_for_id(nfc));
            assert_ne!(
                normalize_path_for_id(Path::new("/music/A.mp3")),
                normalize_path_for_id(Path::new("/music/a.mp3"))
            );
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            assert_ne!(
                normalize_path_for_id(Path::new("/music/A.mp3")),
                normalize_path_for_id(Path::new("/music/a.mp3"))
            );
            assert_ne!(
                normalize_path_for_id(Path::new(r"/music/a\b.mp3")),
                normalize_path_for_id(Path::new("/music/a/b.mp3"))
            );
        }
    }

    #[test]
    fn local_art_key_rejects_traversal_and_non_local_ids() {
        let id = canonical_local_track_id(Path::new("/a/b.mp3"));
        let key = local_art_key(id);
        assert_eq!(parse_local_art_key(&key), Some(id));
        assert_eq!(parse_local_art_key("local-art://12345"), None);
        assert_eq!(parse_local_art_key("local-art://../etc/passwd"), None);
        assert_eq!(parse_local_art_key("https://i1.sndcdn.com/art.jpg"), None);
        assert_eq!(parse_local_art_key(&format!("{key}?x=1")), None);
    }

    #[test]
    fn sanitize_local_music_dirs_dedups_and_strips_control_chars() {
        let mut dirs = vec![
            "/music/rock/".to_string(),
            "/music/rock".to_string(),
            "   ".to_string(),
            "".to_string(),
            "/bad\0path".to_string(),
            "/music/Chill ".to_string(),
            "/music/jazz".to_string(),
        ];
        sanitize_local_music_dirs(&mut dirs);
        assert_eq!(dirs, vec!["/music/rock/", "/music/Chill ", "/music/jazz"]);
    }

    #[test]
    fn local_library_cache_roundtrip_persists_without_artwork_bytes() {
        let tmp =
            std::env::temp_dir().join(format!("motly_local_cache_{}.json", std::process::id()));
        let path = PathBuf::from("/music/test.flac");
        let id = canonical_local_track_id(&path);
        let entry = LocalCachedTrack {
            norm_path: normalize_path_for_id(&path),
            file_size: 42_000,
            mtime_secs: 1_700_000_000,
            has_embedded_art: true,
            standalone: true,
            track: Track {
                id,
                urn: format!("local:tracks:{id}"),
                title: "Test".to_string(),
                artist: "Artist".to_string(),
                duration_ms: 180_000,
                artwork_url: Some(local_art_key(id)),
                local_path: Some(path.to_string_lossy().into_owned()),
                local_has_real_tags: true,
                ..Track::default()
            },
        };
        save_local_library_cache(&tmp, &[entry]).unwrap();
        let loaded = load_local_library_cache(&tmp);
        let _ = fs::remove_file(&tmp);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].track.id, id);
        assert!(loaded[0].has_embedded_art);
        assert!(loaded[0].standalone);
        assert!(loaded[0].track.local_has_real_tags);
    }

    #[test]
    fn local_path_registry_prioritizes_active_queue_over_full_library() {
        let reg = LocalPathRegistry::new();
        let active_path = PathBuf::from("/dropped/active.flac");
        let active_id = canonical_local_track_id(&active_path);
        let active = Track {
            id: active_id,
            local_path: Some(active_path.to_string_lossy().into_owned()),
            ..Track::default()
        };
        let library: Vec<Track> = (0..MAX_LOCAL_TRACKS)
            .map(|i| {
                let p = PathBuf::from(format!("/lib/track_{i}.mp3"));
                Track {
                    id: canonical_local_track_id(&p),
                    local_path: Some(p.to_string_lossy().into_owned()),
                    ..Track::default()
                }
            })
            .collect();
        reg.replace_all_prioritized(&[std::slice::from_ref(&active), &library]);
        assert_eq!(reg.resolve(active_id), Some(active_path));
        let last_lib = library.last().expect("non-empty library");
        assert_eq!(
            reg.resolve(last_lib.id),
            last_lib.local_path.as_deref().map(PathBuf::from)
        );
    }
}
