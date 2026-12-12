//! Lightweight, local per-track timestamp bookmarks (chapters / DJ set markers).
//!
//! - Stored separately from `config.json` in `<cfg_dir>/bookmarks.json` with `0o600` atomic writes.
//! - Zero background threads or timers: written only on explicit user edits.
//! - Strictly bounded in RAM, on disk (<= 2 MiB read cap), and on clipboard bulk paste
//!   (<= 64 KiB / <= 500 lines) so large pastes or corrupted files never stall or bloat the UI.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::write_atomic_private_opts;

/// Maximum on-disk size accepted when loading `bookmarks.json` (2 MiB).
pub const MAX_BOOKMARKS_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum number of tracks retained in MRU order.
pub const MAX_BOOKMARKED_TRACKS: usize = 200;
/// Maximum number of timestamp bookmarks stored per track.
pub const MAX_BOOKMARKS_PER_TRACK: usize = 64;
/// Maximum character length for a bookmark label.
pub const MAX_LABEL_CHARS: usize = 80;
/// Maximum UTF-8 bytes processed during bulk tracklist clipboard paste (64 KiB).
pub const MAX_PASTE_BYTES: usize = 64 * 1024;
/// Maximum lines scanned during bulk tracklist clipboard paste.
pub const MAX_PASTE_LINES: usize = 500;
/// Bookmarks within this window (ms) are treated as the same marker on update/import.
const DEDUP_WINDOW_MS: u32 = 1_000;

/// Single timestamp marker inside a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackBookmark {
    pub time_ms: u32,
    pub label: String,
}

/// All saved bookmarks for a single SoundCloud track ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackBookmarksEntry {
    pub track_id: u64,
    #[serde(default)]
    pub updated_at: u32,
    #[serde(default)]
    pub items: Vec<TrackBookmark>,
}

/// Bounded MRU store persisted to `<cfg_dir>/bookmarks.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BookmarkStore {
    entries: Vec<TrackBookmarksEntry>,
}

pub fn bookmarks_path(cfg_path: &Path) -> PathBuf {
    cfg_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("bookmarks.json")
}

fn now_unix_secs_u32() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().min(u32::MAX as u64) as u32)
        .unwrap_or(0)
}

fn secs_to_ms_u32(secs: f64) -> u32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    (secs * 1000.0).round().min(u32::MAX as f64) as u32
}

/// Sanitizes a single bookmark label (strips control chars, collapses whitespace, caps length).
pub fn sanitize_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_LABEL_CHARS));
    let mut prev_space = true;
    let mut chars = 0usize;
    for ch in raw.chars() {
        if ch.is_control() {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && chars < MAX_LABEL_CHARS {
                out.push(' ');
                chars += 1;
                prev_space = true;
            }
            continue;
        }
        if chars >= MAX_LABEL_CHARS {
            break;
        }
        out.push(ch);
        chars += 1;
        prev_space = false;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Formats a millisecond timestamp as `MM:SS` or `H:MM:SS`.
pub fn format_timestamp_ms(ms: u32) -> String {
    let total_secs = ms / 1000;
    let hrs = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hrs > 0 {
        format!("{hrs}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Parses a user-entered timestamp (`SS`, `MM:SS`, `H:MM:SS`, optionally wrapped in `[]`/`()`).
pub fn parse_timestamp_secs(raw: &str) -> Option<f64> {
    let cleaned = raw
        .trim()
        .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | '{' | '}' | '<' | '>'));
    if cleaned.is_empty() {
        return None;
    }
    let parts: Vec<&str> = cleaned.split(':').collect();
    match parts.as_slice() {
        [s_str] => {
            if !s_str.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let s: u64 = s_str.parse().ok()?;
            Some(s as f64)
        }
        [m_str, s_str] => {
            if m_str.is_empty()
                || s_str.len() != 2
                || !m_str.chars().all(|c| c.is_ascii_digit())
                || !s_str.chars().all(|c| c.is_ascii_digit())
            {
                return None;
            }
            let m: u64 = m_str.parse().ok()?;
            let s: u64 = s_str.parse().ok()?;
            if s >= 60 {
                return None;
            }
            Some((m.saturating_mul(60).saturating_add(s)) as f64)
        }
        [h_str, m_str, s_str] => {
            if h_str.is_empty()
                || m_str.len() != 2
                || s_str.len() != 2
                || !h_str.chars().all(|c| c.is_ascii_digit())
                || !m_str.chars().all(|c| c.is_ascii_digit())
                || !s_str.chars().all(|c| c.is_ascii_digit())
            {
                return None;
            }
            let h: u64 = h_str.parse().ok()?;
            let m: u64 = m_str.parse().ok()?;
            let s: u64 = s_str.parse().ok()?;
            if m >= 60 || s >= 60 {
                return None;
            }
            Some(
                (h.saturating_mul(3600)
                    .saturating_add(m.saturating_mul(60))
                    .saturating_add(s)) as f64,
            )
        }
        _ => None,
    }
}

fn is_separator_char(c: char) -> bool {
    matches!(c, '-' | '–' | '—' | '|' | ':' | '•' | '·' | '/')
}

fn trim_separators(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || is_separator_char(c))
}

/// Finds a `MM:SS` or `H:MM:SS` token (strictly requiring `:`) inside a tracklist line.
fn extract_colon_timestamp(token: &str) -> Option<f64> {
    if !token.contains(':') {
        return None;
    }
    let trimmed = token.trim_matches(|c: char| {
        matches!(
            c,
            '[' | ']' | '(' | ')' | '{' | '}' | '<' | '>' | ',' | ';' | '-' | '–' | '—' | '|' | '•' | '·'
        )
    });
    parse_timestamp_secs(trimmed)
}

/// Parses multi-line DJ set / YouTube / SoundCloud comment tracklists into sorted bookmarks.
///
/// Accepts formats such as:
/// - `03:15 Midnight City`
/// - `03:15 - Midnight City` / `03:15 – Midnight City` / `03:15 — Midnight City` / `03:15 | Midnight City`
/// - `[1:02:40] Drop ID` / `(04:20) Track Name`
/// - `Track Name — 03:15` (trailing timestamp)
///
/// Enforces hard `MAX_PASTE_BYTES` (64 KiB) and `MAX_PASTE_LINES` (500) guards to keep UI instant.
pub fn parse_tracklist_text(raw: &str, max_duration_secs: Option<f64>) -> Vec<TrackBookmark> {
    let mut end = raw.len().min(MAX_PASTE_BYTES);
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    let bounded = &raw[..end];

    let max_ms = max_duration_secs
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(secs_to_ms_u32);

    let mut out: Vec<TrackBookmark> = Vec::new();
    for line in bounded.lines().take(MAX_PASTE_LINES) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // Case 1: Timestamp at start of line (most common: `03:15 - Track`, `[03:15] Track`, `1. 03:15 | Track`).
        let mut parsed_pair: Option<(f64, String)> = None;
        let words: Vec<(usize, usize, &str)> = {
            let mut v = Vec::new();
            let mut idx = 0usize;
            for part in trimmed.split_whitespace() {
                if let Some(rel) = trimmed[idx..].find(part) {
                    let start = idx + rel;
                    let finish = start + part.len();
                    v.push((start, finish, part));
                    idx = finish;
                }
            }
            v
        };

        if let Some((_s, first_end, first_tok)) = words.first().copied() {
            if let Some(secs) = extract_colon_timestamp(first_tok) {
                let rest = trim_separators(&trimmed[first_end..]);
                parsed_pair = Some((secs, sanitize_label(rest)));
            } else if words.len() >= 2 {
                // Allow optional leading list numbering like `1.` or `01)` before timestamp.
                let idx_digits = first_tok.trim_end_matches(|c| matches!(c, '.' | ')' | ':'));
                let is_index = !idx_digits.is_empty()
                    && idx_digits.chars().all(|c| c.is_ascii_digit());
                if is_index {
                    let (_s2, second_end, second_tok) = words[1];
                    if let Some(secs) = extract_colon_timestamp(second_tok) {
                        let rest = trim_separators(&trimmed[second_end..]);
                        parsed_pair = Some((secs, sanitize_label(rest)));
                    }
                }
            }
        }

        // Case 2: Timestamp at end of line (`Track Name — 03:15`, `Track Name [03:15]`).
        if parsed_pair.is_none() {
            if let Some((last_start, _e, last_tok)) = words.last().copied() {
                if let Some(secs) = extract_colon_timestamp(last_tok) {
                    let head = trim_separators(&trimmed[..last_start]);
                    if !head.is_empty() {
                        parsed_pair = Some((secs, sanitize_label(head)));
                    }
                }
            }
        }

        let Some((secs, mut label)) = parsed_pair else {
            continue;
        };
        let time_ms = secs_to_ms_u32(secs);
        if let Some(cap) = max_ms {
            if time_ms > cap.saturating_add(1_000) {
                continue;
            }
        }
        let clamped_ms = max_ms.map(|cap| time_ms.min(cap)).unwrap_or(time_ms);
        if label.is_empty() {
            label = format_timestamp_ms(clamped_ms);
        }
        if let Some(existing) = out
            .iter_mut()
            .find(|b| b.time_ms.abs_diff(clamped_ms) < DEDUP_WINDOW_MS)
        {
            existing.label = label;
        } else {
            out.push(TrackBookmark {
                time_ms: clamped_ms,
                label,
            });
            if out.len() >= MAX_BOOKMARKS_PER_TRACK {
                break;
            }
        }
    }

    out.sort_by_key(|b| b.time_ms);
    out
}

/// Formats bookmarks as portable `MM:SS Label` lines for clipboard export.
pub fn format_tracklist_text(items: &[TrackBookmark]) -> String {
    items
        .iter()
        .map(|b| format!("{} {}", format_timestamp_ms(b.time_ms), b.label))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Returns the most recent bookmark at or before `target_ms` (active chapter/segment).
pub fn active_bookmark_at(items: &[TrackBookmark], target_ms: u32) -> Option<&TrackBookmark> {
    if items.is_empty() {
        return None;
    }
    let idx = items.partition_point(|b| b.time_ms <= target_ms);
    if idx > 0 {
        Some(&items[idx - 1])
    } else {
        None
    }
}

impl BookmarkStore {
    /// Loads `<cfg_dir>/bookmarks.json` with a hard `MAX_BOOKMARKS_FILE_BYTES` (2 MiB) read cap.
    pub fn load(cfg_path: &Path) -> Self {
        let path = bookmarks_path(cfg_path);
        let Ok(file) = fs::File::open(&path) else {
            return Self::default();
        };
        if let Ok(meta) = file.metadata() {
            if meta.len() > MAX_BOOKMARKS_FILE_BYTES {
                return Self::default();
            }
        }
        let mut buf = Vec::new();
        let mut limited = file.take(MAX_BOOKMARKS_FILE_BYTES + 1);
        if limited.read_to_end(&mut buf).is_err() || buf.len() as u64 > MAX_BOOKMARKS_FILE_BYTES {
            return Self::default();
        }
        let Ok(raw) = String::from_utf8(buf) else {
            return Self::default();
        };
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let mut store = serde_json::from_str::<Self>(raw).unwrap_or_default();
        store.sanitize();
        store
    }

    /// Persists bookmarks atomically with `0o600` permissions (never touches `config.json`).
    pub fn save(&self, cfg_path: &Path) -> Result<(), String> {
        let path = bookmarks_path(cfg_path);
        if self.entries.is_empty() {
            let _ = fs::remove_file(&path);
            return Ok(());
        }
        let json = serde_json::to_vec(self)
            .map_err(|e| format!("Failed to serialize bookmarks: {e}"))?;
        write_atomic_private_opts(&path, &json, false, false)
    }

    /// Drops all in-memory bookmark allocations immediately (used when disabling feature toggle).
    pub fn clear_memory(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bookmarks_for(&self, track_id: u64) -> &[TrackBookmark] {
        self.entries
            .iter()
            .find(|e| e.track_id == track_id)
            .map(|e| e.items.as_slice())
            .unwrap_or(&[])
    }

    /// Adds a bookmark (or updates label if another bookmark exists within 1 second).
    pub fn add_or_update(
        &mut self,
        track_id: u64,
        time_secs: f64,
        label: &str,
        duration_secs: Option<f64>,
    ) -> bool {
        if track_id == 0 {
            return false;
        }
        let clamped_secs = match duration_secs {
            Some(d) if d.is_finite() && d > 0.0 => time_secs.clamp(0.0, d),
            _ => time_secs.max(0.0),
        };
        let time_ms = secs_to_ms_u32(clamped_secs);
        let mut clean = sanitize_label(label);
        if clean.is_empty() {
            clean = format_timestamp_ms(time_ms);
        }

        let entry = self.get_or_create_entry_mut(track_id);
        if let Some(existing) = entry
            .items
            .iter_mut()
            .find(|b| b.time_ms.abs_diff(time_ms) < DEDUP_WINDOW_MS)
        {
            existing.time_ms = time_ms;
            existing.label = clean;
        } else {
            if entry.items.len() >= MAX_BOOKMARKS_PER_TRACK {
                return false;
            }
            entry.items.push(TrackBookmark {
                time_ms,
                label: clean,
            });
        }
        entry.items.sort_by_key(|b| b.time_ms);
        entry.updated_at = now_unix_secs_u32();
        self.enforce_track_cap();
        true
    }

    pub fn rename_by_time(&mut self, track_id: u64, time_ms: u32, new_label: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.track_id == track_id) else {
            return false;
        };
        let Some(item) = entry.items.iter_mut().find(|b| b.time_ms == time_ms) else {
            return false;
        };
        let clean = sanitize_label(new_label);
        if clean.is_empty() {
            return false;
        }
        item.label = clean;
        entry.updated_at = now_unix_secs_u32();
        true
    }

    pub fn remove_by_time(&mut self, track_id: u64, time_ms: u32) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.track_id == track_id) else {
            return false;
        };
        let before = self.entries[pos].items.len();
        self.entries[pos].items.retain(|b| b.time_ms != time_ms);
        if self.entries[pos].items.len() == before {
            return false;
        }
        if self.entries[pos].items.is_empty() {
            self.entries.remove(pos);
        } else {
            self.entries[pos].updated_at = now_unix_secs_u32();
        }
        true
    }

    pub fn clear_track(&mut self, track_id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.track_id != track_id);
        self.entries.len() != before
    }

    /// Bulk-imports parsed timestamps into `track_id`, returning how many markers were added/updated.
    pub fn import_tracklist(
        &mut self,
        track_id: u64,
        raw: &str,
        duration_secs: Option<f64>,
    ) -> usize {
        if track_id == 0 {
            return 0;
        }
        let parsed = parse_tracklist_text(raw, duration_secs);
        if parsed.is_empty() {
            return 0;
        }
        let mut applied = 0usize;
        for bm in parsed {
            if self.add_or_update(track_id, bm.time_ms as f64 / 1000.0, &bm.label, duration_secs) {
                applied += 1;
            }
        }
        applied
    }

    fn get_or_create_entry_mut(&mut self, track_id: u64) -> &mut TrackBookmarksEntry {
        if let Some(pos) = self.entries.iter().position(|e| e.track_id == track_id) {
            let item = self.entries.remove(pos);
            self.entries.insert(0, item);
        } else {
            self.entries.insert(
                0,
                TrackBookmarksEntry {
                    track_id,
                    updated_at: now_unix_secs_u32(),
                    items: Vec::new(),
                },
            );
        }
        &mut self.entries[0]
    }

    fn enforce_track_cap(&mut self) {
        if self.entries.len() > MAX_BOOKMARKED_TRACKS {
            self.entries.truncate(MAX_BOOKMARKED_TRACKS);
        }
    }

    fn sanitize(&mut self) {
        let mut seen = Vec::with_capacity(self.entries.len().min(MAX_BOOKMARKED_TRACKS));
        let mut cleaned = Vec::with_capacity(self.entries.len().min(MAX_BOOKMARKED_TRACKS));
        for mut entry in std::mem::take(&mut self.entries) {
            if entry.track_id == 0 || seen.contains(&entry.track_id) {
                continue;
            }
            seen.push(entry.track_id);
            let mut items = Vec::with_capacity(entry.items.len().min(MAX_BOOKMARKS_PER_TRACK));
            for bm in entry.items {
                let mut lbl = sanitize_label(&bm.label);
                if lbl.is_empty() {
                    lbl = format_timestamp_ms(bm.time_ms);
                }
                if !items
                    .iter()
                    .any(|x: &TrackBookmark| x.time_ms.abs_diff(bm.time_ms) < DEDUP_WINDOW_MS)
                {
                    items.push(TrackBookmark {
                        time_ms: bm.time_ms,
                        label: lbl,
                    });
                    if items.len() >= MAX_BOOKMARKS_PER_TRACK {
                        break;
                    }
                }
            }
            if items.is_empty() {
                continue;
            }
            items.sort_by_key(|b| b.time_ms);
            entry.items = items;
            cleaned.push(entry);
            if cleaned.len() >= MAX_BOOKMARKED_TRACKS {
                break;
            }
        }
        self.entries = cleaned;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_cfg_path(tag: &str) -> (PathBuf, PathBuf) {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "motly_bm_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.json");
        (dir, cfg)
    }

    #[test]
    fn parses_timestamps_and_formats_cleanly() {
        assert_eq!(parse_timestamp_secs("00:00"), Some(0.0));
        assert_eq!(parse_timestamp_secs("03:15"), Some(195.0));
        assert_eq!(parse_timestamp_secs("[1:02:40]"), Some(3760.0));
        assert_eq!(parse_timestamp_secs("(45)"), Some(45.0));
        assert_eq!(parse_timestamp_secs("03:75"), None);
        assert_eq!(parse_timestamp_secs("not-a-time"), None);
        assert_eq!(format_timestamp_ms(195_000), "03:15");
        assert_eq!(format_timestamp_ms(3_760_000), "1:02:40");
    }

    #[test]
    fn parses_soundcloud_comment_tracklists_with_mixed_separators() {
        let raw = "\
            00:00 Intro\n\
            03:15 – Midnight City\n\
            07:42 — Track Two\n\
            [12:05] | Deep House ID\n\
            1. 18:30 · Sunset Groove\n\
            Final Drop — 24:10\n\
            garbage line without timestamp\n";
        let items = parse_tracklist_text(raw, Some(1800.0));
        assert_eq!(items.len(), 6);
        assert_eq!(items[0].label, "Intro");
        assert_eq!(items[1].label, "Midnight City");
        assert_eq!(items[2].label, "Track Two");
        assert_eq!(items[3].label, "Deep House ID");
        assert_eq!(items[4].label, "Sunset Groove");
        assert_eq!(items[5].label, "Final Drop");
        assert_eq!(items[5].time_ms, 1_450_000);
    }

    #[test]
    fn paste_parser_enforces_64kib_and_500_line_guards() {
        let mut huge = String::new();
        for i in 0..800 {
            huge.push_str(&format!("{:02}:{:02} - Track {}\n", i / 60, i % 60, i));
        }
        // Should finish immediately and cap to MAX_BOOKMARKS_PER_TRACK.
        let items = parse_tracklist_text(&huge, None);
        assert_eq!(items.len(), MAX_BOOKMARKS_PER_TRACK);

        // Multi-byte UTF-8 boundary right around 64 KiB must never panic.
        let utf8_huge = "00:10 — Nhạc chill tiếng Việt 🎵\n".repeat(3000);
        assert!(utf8_huge.len() > MAX_PASTE_BYTES);
        let items2 = parse_tracklist_text(&utf8_huge, None);
        assert_eq!(items2.len(), 1);
    }

    #[test]
    fn load_rejects_files_over_2mib_cap() {
        let (dir, cfg) = temp_cfg_path("oversize");
        let bm_path = bookmarks_path(&cfg);
        let big = vec![b' '; (MAX_BOOKMARKS_FILE_BYTES as usize) + 64];
        fs::write(&bm_path, big).unwrap();
        let store = BookmarkStore::load(&cfg);
        assert!(store.bookmarks_for(1).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trip_persistence_active_chapter_and_mru_eviction() {
        let (dir, cfg) = temp_cfg_path("roundtrip");
        let mut store = BookmarkStore::default();
        assert!(store.add_or_update(42, 195.0, "Midnight City", Some(600.0)));
        assert!(store.add_or_update(42, 10.0, "Intro", Some(600.0)));
        assert_eq!(store.bookmarks_for(42).len(), 2);
        assert_eq!(active_bookmark_at(store.bookmarks_for(42), 5_000), None);
        assert_eq!(
            active_bookmark_at(store.bookmarks_for(42), 60_000).map(|b| b.label.as_str()),
            Some("Intro")
        );
        assert_eq!(
            active_bookmark_at(store.bookmarks_for(42), 220_000).map(|b| b.label.as_str()),
            Some("Midnight City")
        );

        assert!(store.rename_by_time(42, 10_000, "Opening"));
        store.save(&cfg).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(bookmarks_path(&cfg))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let mut loaded = BookmarkStore::load(&cfg);
        assert_eq!(loaded.bookmarks_for(42).len(), 2);
        assert_eq!(loaded.bookmarks_for(42)[0].label, "Opening");
        assert_eq!(
            format_tracklist_text(loaded.bookmarks_for(42)),
            "00:10 Opening\n03:15 Midnight City"
        );
        assert!(loaded.remove_by_time(42, 10_000));
        assert_eq!(loaded.bookmarks_for(42).len(), 1);

        // MRU cap enforcement
        let mut big = BookmarkStore::default();
        for tid in 1..=(MAX_BOOKMARKED_TRACKS as u64 + 25) {
            big.add_or_update(tid, 5.0, "T", Some(60.0));
        }
        assert_eq!(big.entries.len(), MAX_BOOKMARKED_TRACKS);
        assert!(big.bookmarks_for(1).is_empty());
        assert_eq!(
            big.bookmarks_for(MAX_BOOKMARKED_TRACKS as u64 + 25).len(),
            1
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
