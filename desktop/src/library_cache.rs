// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Lightweight local library cache (`library_cache.json`) for signed-in accounts.
//!
//! Persists a bounded snapshot of liked tracks and SoundCloud playlists so reopening
//! MotlySCL restores the user's library instantaneously before background refresh
//! finishes (and stays resilient across brief offline/startup hiccups).
//! Always purged on explicit logout or when a different user signs in.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{
    read_file_to_string_bounded, write_atomic_private_opts, MAX_LARGE_JSON_BYTES,
};
use crate::models::{Playlist, Track, User};

pub const MAX_CACHED_LIKES: usize = 200;
pub const MAX_CACHED_PLAYLISTS: usize = 60;
pub const MAX_CACHED_TRACKS_PER_PLAYLIST: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedLibrary {
    pub user: Option<User>,
    #[serde(default)]
    pub likes_tracks: Vec<Track>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
}

pub fn library_cache_path(cfg_path: &Path) -> PathBuf {
    cfg_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("library_cache.json")
}

/// Loads the last cached signed-in library snapshot from `cache_path`, falling back
/// transparently to the legacy `<cfg_dir>/library_cache.json` location during upgrades.
pub fn load_library_cache_at(cache_path: &Path, legacy_cfg_path: &Path) -> Option<CachedLibrary> {
    let raw = read_file_to_string_bounded(cache_path, MAX_LARGE_JSON_BYTES)
        .or_else(|_| {
            let legacy = library_cache_path(legacy_cfg_path);
            if legacy != cache_path {
                read_file_to_string_bounded(&legacy, MAX_LARGE_JSON_BYTES)
            } else {
                Err(std::io::Error::from(std::io::ErrorKind::NotFound))
            }
        })
        .ok()?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    let mut cached = serde_json::from_str::<CachedLibrary>(raw).ok()?;
    if cached.likes_tracks.len() > MAX_CACHED_LIKES {
        cached.likes_tracks.truncate(MAX_CACHED_LIKES);
        cached.likes_tracks.shrink_to_fit();
    }
    if cached.playlists.len() > MAX_CACHED_PLAYLISTS {
        cached.playlists.truncate(MAX_CACHED_PLAYLISTS);
        cached.playlists.shrink_to_fit();
    }
    for pl in &mut cached.playlists {
        if pl.tracks.len() > MAX_CACHED_TRACKS_PER_PLAYLIST {
            pl.tracks.truncate(MAX_CACHED_TRACKS_PER_PLAYLIST);
            pl.tracks.shrink_to_fit();
        }
    }
    Some(cached)
}

/// Loads the last cached signed-in library snapshot (if present and valid JSON).
#[cfg(test)]
pub fn load_library_cache(cfg_path: &Path) -> Option<CachedLibrary> {
    load_library_cache_at(&library_cache_path(cfg_path), cfg_path)
}

#[derive(Serialize)]
struct BorrowedPlaylist<'a> {
    id: u64,
    title: &'a str,
    creator: &'a str,
    creator_id: Option<u64>,
    is_album: bool,
    artwork_url: Option<&'a str>,
    track_count: usize,
    tracks: &'a [Track],
}

#[derive(Serialize)]
struct BorrowedCachedLibrary<'a> {
    user: Option<&'a User>,
    likes_tracks: &'a [Track],
    playlists: Vec<BorrowedPlaylist<'a>>,
}

/// Atomically persists a bounded library snapshot to `cache_path` without cloning
/// `User`, liked tracks, or playlist track vectors.
pub fn save_library_cache_refs_at(
    cache_path: &Path,
    user: Option<&User>,
    likes: &[Track],
    playlists: &[&Playlist],
) -> Result<(), String> {
    let likes_tracks = &likes[..likes.len().min(MAX_CACHED_LIKES)];
    let borrowed_playlists: Vec<BorrowedPlaylist<'_>> = playlists
        .iter()
        .take(MAX_CACHED_PLAYLISTS)
        .map(|pl| BorrowedPlaylist {
            id: pl.id,
            title: &pl.title,
            creator: &pl.creator,
            creator_id: pl.creator_id,
            is_album: pl.is_album,
            artwork_url: pl.artwork_url.as_deref(),
            track_count: pl.track_count,
            tracks: &pl.tracks[..pl.tracks.len().min(MAX_CACHED_TRACKS_PER_PLAYLIST)],
        })
        .collect();
    let payload = BorrowedCachedLibrary {
        user,
        likes_tracks,
        playlists: borrowed_playlists,
    };
    let bytes = serde_json::to_vec(&payload)
        .map_err(|e| format!("Failed to serialize library cache: {e}"))?;
    write_atomic_private_opts(cache_path, &bytes, false, false)
}

/// Atomically persists a bounded library snapshot from borrowed playlist references,
/// avoiding redundant intermediate `Vec<Playlist>` clones and UI-blocking `sync_all`.
#[cfg(test)]
pub fn save_library_cache_refs(
    cfg_path: &Path,
    user: Option<&User>,
    likes: &[Track],
    playlists: &[&Playlist],
) -> Result<(), String> {
    save_library_cache_refs_at(&library_cache_path(cfg_path), user, likes, playlists)
}

/// Removes both the current and legacy local library cache files from disk (logout / reset).
pub fn clear_library_cache_at(cache_path: &Path, legacy_cfg_path: &Path) {
    let _ = fs::remove_file(cache_path);
    let legacy = library_cache_path(legacy_cfg_path);
    if legacy != cache_path {
        let _ = fs::remove_file(legacy);
    }
}

/// Removes the local library cache from disk (called on logout).
#[cfg(test)]
pub fn clear_library_cache(cfg_path: &Path) {
    let _ = fs::remove_file(library_cache_path(cfg_path));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn sample_track(id: u64) -> Track {
        Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: format!("Song {id}"),
            artist: "Artist".to_string(),
            artist_id: Some(7),
            duration_ms: 180_000,
            artwork_url: Some("https://i1.sndcdn.com/artworks-1-t200x200.jpg".to_string()),
            created_at: Some("2025-01-01T00:00:00Z".to_string()),
            liked: true,
            ..Default::default()
        }
    }

    #[test]
    fn roundtrips_and_enforces_caps_and_clears_on_logout() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_libcache_{}_{}", std::process::id(), seq));
        let cfg_path = dir.join("config.json");

        let user = User {
            id: 42,
            urn: Some("soundcloud:users:42".to_string()),
            username: "Tester".to_string(),
            avatar_url: None,
            permalink_url: None,
            subscription_plan: None,
            is_go_plus: false,
        };
        let likes: Vec<Track> = (1..=250).map(sample_track).collect();
        let playlist = Playlist {
            id: 99,
            title: "My Mix".to_string(),
            creator: "Tester".to_string(),
            creator_id: Some(42),
            is_album: false,
            artwork_url: None,
            track_count: 80,
            tracks: (1..=80).map(sample_track).collect(),
        };

        save_library_cache_refs(&cfg_path, Some(&user), &likes, &[&playlist])
            .expect("save cache");
        let loaded = load_library_cache(&cfg_path).expect("load cache");
        assert_eq!(loaded.user.as_ref().map(|u| u.id), Some(42));
        assert_eq!(loaded.likes_tracks.len(), MAX_CACHED_LIKES);
        assert_eq!(loaded.playlists.len(), 1);
        assert_eq!(loaded.playlists[0].tracks.len(), MAX_CACHED_TRACKS_PER_PLAYLIST);

        clear_library_cache(&cfg_path);
        assert!(load_library_cache(&cfg_path).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn borrowed_serialization_matches_owned_schema_byte_for_byte() {
        let user = User {
            id: 7,
            urn: Some("soundcloud:users:7".to_string()),
            username: "ParityUser".to_string(),
            avatar_url: Some("https://i1.sndcdn.com/avatars-7.jpg".to_string()),
            permalink_url: None,
            subscription_plan: Some("Go+".to_string()),
            is_go_plus: true,
        };
        let likes: Vec<Track> = (1..=3).map(sample_track).collect();
        let playlist = Playlist {
            id: 101,
            title: "Parity Playlist".to_string(),
            creator: "ParityUser".to_string(),
            creator_id: Some(7),
            is_album: true,
            artwork_url: Some("https://i1.sndcdn.com/artworks-101.jpg".to_string()),
            track_count: 2,
            tracks: (10..=11).map(sample_track).collect(),
        };

        let owned = CachedLibrary {
            user: Some(user.clone()),
            likes_tracks: likes.clone(),
            playlists: vec![playlist.clone()],
        };
        let borrowed = BorrowedCachedLibrary {
            user: Some(&user),
            likes_tracks: &likes,
            playlists: vec![BorrowedPlaylist {
                id: playlist.id,
                title: &playlist.title,
                creator: &playlist.creator,
                creator_id: playlist.creator_id,
                is_album: playlist.is_album,
                artwork_url: playlist.artwork_url.as_deref(),
                track_count: playlist.track_count,
                tracks: &playlist.tracks,
            }],
        };

        assert_eq!(
            serde_json::to_vec(&borrowed).expect("borrowed json"),
            serde_json::to_vec(&owned).expect("owned json"),
            "zero-clone borrowed serializer must emit byte-identical JSON to CachedLibrary"
        );
    }

    #[test]
    fn load_library_cache_shrinks_oversized_vectors_after_truncation() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "motly_libcache_shrink_{}_{}",
            std::process::id(),
            seq
        ));
        fs::create_dir_all(&dir).expect("create dir");
        let cfg_path = dir.join("config.json");
        let oversized = CachedLibrary {
            user: None,
            likes_tracks: (1..=1000).map(sample_track).collect(),
            playlists: (1..=150)
                .map(|id| Playlist {
                    id,
                    title: format!("PL {id}"),
                    creator: "User".into(),
                    creator_id: Some(1),
                    is_album: false,
                    artwork_url: None,
                    track_count: 100,
                    tracks: (1..=100).map(sample_track).collect(),
                })
                .collect(),
        };
        let bytes = serde_json::to_vec(&oversized).expect("serialize oversized");
        fs::write(library_cache_path(&cfg_path), bytes).expect("write oversized");

        let loaded = load_library_cache(&cfg_path).expect("load oversized");
        assert_eq!(loaded.likes_tracks.len(), MAX_CACHED_LIKES);
        assert_eq!(loaded.likes_tracks.capacity(), MAX_CACHED_LIKES);
        assert_eq!(loaded.playlists.len(), MAX_CACHED_PLAYLISTS);
        assert_eq!(loaded.playlists.capacity(), MAX_CACHED_PLAYLISTS);
        assert_eq!(loaded.playlists[0].tracks.len(), MAX_CACHED_TRACKS_PER_PLAYLIST);
        assert_eq!(
            loaded.playlists[0].tracks.capacity(),
            MAX_CACHED_TRACKS_PER_PLAYLIST
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
