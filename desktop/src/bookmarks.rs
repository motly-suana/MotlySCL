// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Lightweight, local per-track timestamp bookmarks (chapters / DJ set markers).
//!
//! - Stored separately from `config.json` in `<cfg_dir>/bookmarks.json` with `0o600` atomic writes.
//! - Zero background threads or timers: written only on explicit user edits.
//! - Strictly bounded in RAM, on disk (<= 6 MiB read/write cap), and on clipboard bulk paste
//!   (<= 64 KiB / <= 500 lines) so large pastes or corrupted files never stall or bloat the UI.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::write_atomic_private_opts;

/// Maximum on-disk size accepted when loading or saving `bookmarks.json` (6 MiB).
/// Covers the theoretical worst-case valid store (200 tracks × 64 range markers × 80
/// 4-byte UTF-8 label chars ≈ 4.64 MiB) with headroom while still bounding disk I/O.
pub const MAX_BOOKMARKS_FILE_BYTES: u64 = 6 * 1024 * 1024;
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
/// Minimum duration (ms) for a range bookmark; shorter spans collapse to a single timestamp point.
pub const MIN_RANGE_SPAN_MS: u32 = 1_000;

/// Single timestamp marker or highlighted range (`time_ms..=end_time_ms`) inside a track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackBookmark {
    pub time_ms: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time_ms: Option<u32>,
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
    /// Set when `load()` encountered an unreadable, oversized, or corrupted `bookmarks.json`
    /// so later saves refuse to overwrite the original user file with an empty store.
    #[serde(skip)]
    read_only_rejected: bool,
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
        .map_or(0, |d| d.as_secs().min(u64::from(u32::MAX)) as u32)
}

fn secs_to_ms_u32(secs: f64) -> u32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    (secs * 1000.0).round().min(f64::from(u32::MAX)) as u32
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

/// Formats a point bookmark (`03:15`) or range bookmark (`03:15–05:40`).
pub fn format_bookmark_span(bm: &TrackBookmark) -> String {
    match valid_range_end_ms(bm.time_ms, bm.end_time_ms) {
        Some(end_ms) => {
            format!(
                "{}–{}",
                format_timestamp_ms(bm.time_ms),
                format_timestamp_ms(end_ms)
            )
        }
        None => format_timestamp_ms(bm.time_ms),
    }
}

/// Parses a single timestamp (`03:15`) or a range (`03:15 - 05:40`, `05:40–03:15`, `03:15 -> 05:40`).
///
/// Reversed ranges are automatically normalized to `(min, max)`. Ranges shorter than 1 second
/// collapse cleanly to a single point timestamp `(start, None)`.
pub fn parse_timestamp_range_secs(raw: &str) -> Option<(f64, Option<f64>)> {
    let cleaned = raw
        .trim()
        .trim_matches(['[', ']', '(', ')', '{', '}', '<', '>']);
    if cleaned.is_empty() {
        return None;
    }
    for sep in ["->", "→", "—", "–", "-"] {
        if let Some((left, right)) = cleaned.split_once(sep) {
            if let (Some(a), Some(b)) = (parse_timestamp_secs(left), parse_timestamp_secs(right)) {
                let lo = a.min(b);
                let hi = a.max(b);
                let end = (hi - lo >= 1.0).then_some(hi);
                return Some((lo, end));
            }
        }
    }
    parse_timestamp_secs(cleaned).map(|t| (t, None))
}

/// Parses a user-entered timestamp (`SS`, `MM:SS`, `H:MM:SS`, optionally wrapped in `[]`/`()`).
pub fn parse_timestamp_secs(raw: &str) -> Option<f64> {
    let cleaned = raw
        .trim()
        .trim_matches(['[', ']', '(', ')', '{', '}', '<', '>']);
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

fn is_range_connector(token: &str) -> bool {
    matches!(token, "-" | "–" | "—" | "->" | "→")
}

/// Finds a `MM:SS` or `H:MM:SS` token (strictly requiring `:`) inside a tracklist line.
fn extract_colon_timestamp(token: &str) -> Option<f64> {
    if !token.contains(':') {
        return None;
    }
    let trimmed = token.trim_matches([
        '[', ']', '(', ')', '{', '}', '<', '>', ',', ';', '-', '–', '—', '|', '•', '·',
    ]);
    parse_timestamp_secs(trimmed)
}

/// Finds a single-token range (`03:15-05:40`, `[03:15–05:40]`, `03:15→05:40`) requiring `:`.
fn extract_colon_range(token: &str) -> Option<(f64, Option<f64>)> {
    let trimmed = token.trim_matches([
        '[', ']', '(', ')', '{', '}', '<', '>', ',', ';', '|', '•', '·',
    ]);
    for sep in ["->", "→", "—", "–", "-"] {
        if let Some((left, right)) = trimmed.split_once(sep) {
            if let (Some(a), Some(b)) = (
                extract_colon_timestamp(left),
                extract_colon_timestamp(right),
            ) {
                let lo = a.min(b);
                let hi = a.max(b);
                return Some((lo, (hi - lo >= 1.0).then_some(hi)));
            }
        }
    }
    extract_colon_timestamp(token).map(|t| (t, None))
}

/// Parses a leading timestamp or range starting at `words[idx]`, returning `(start, end, byte_end)`.
fn parse_leading_span(words: &[(usize, usize, &str)], idx: usize) -> Option<(f64, Option<f64>, usize)> {
    let (_s, first_end, first_tok) = *words.get(idx)?;
    // Spaced range: `03:15 - 05:40` or `03:15 -> 05:40`
    if let (Some((_, _, conn)), Some((_, third_end, third_tok))) =
        (words.get(idx + 1), words.get(idx + 2))
    {
        if is_range_connector(conn) {
            if let (Some(a), Some(b)) = (
                extract_colon_timestamp(first_tok),
                extract_colon_timestamp(third_tok),
            ) {
                let lo = a.min(b);
                let hi = a.max(b);
                return Some((lo, (hi - lo >= 1.0).then_some(hi), *third_end));
            }
        }
    }
    extract_colon_range(first_tok).map(|(lo, hi)| (lo, hi, first_end))
}

/// Parses a trailing timestamp or range at the end of `words`, returning `(start, end, byte_start)`.
fn parse_trailing_span(words: &[(usize, usize, &str)]) -> Option<(f64, Option<f64>, usize)> {
    let len = words.len();
    if len >= 3 {
        let (a_start, _, a_tok) = words[len - 3];
        let (_, _, conn) = words[len - 2];
        let (_, _, b_tok) = words[len - 1];
        if is_range_connector(conn) {
            if let (Some(a), Some(b)) = (
                extract_colon_timestamp(a_tok),
                extract_colon_timestamp(b_tok),
            ) {
                let lo = a.min(b);
                let hi = a.max(b);
                return Some((lo, (hi - lo >= 1.0).then_some(hi), a_start));
            }
        }
    }
    let (last_start, _, last_tok) = *words.last()?;
    extract_colon_range(last_tok).map(|(lo, hi)| (lo, hi, last_start))
}

/// Parses multi-line DJ set / YouTube / SoundCloud comment tracklists into sorted bookmarks.
///
/// Accepts point timestamps (`03:15 - Midnight City`) and range spans (`03:15 - 05:40 Drop ID`,
/// `[03:15–05:40] Drop`, `Track Name — 03:15-05:40`).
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

        // Case 1: Timestamp or range at start of line (`03:15 - Track`, `03:15 - 05:40 Drop`, `1. 03:15 | Track`).
        let mut parsed_entry: Option<(f64, Option<f64>, String)> = None;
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

        if let Some((lo, hi, byte_end)) = parse_leading_span(&words, 0) {
            let rest = trim_separators(&trimmed[byte_end..]);
            parsed_entry = Some((lo, hi, sanitize_label(rest)));
        } else if let Some((_, _, first_tok)) = words.first().copied() {
            let idx_digits = first_tok.trim_end_matches(['.', ')', ':']);
            let is_index = !idx_digits.is_empty()
                && idx_digits.chars().all(|c| c.is_ascii_digit());
            if is_index {
                if let Some((lo, hi, byte_end)) = parse_leading_span(&words, 1) {
                    let rest = trim_separators(&trimmed[byte_end..]);
                    parsed_entry = Some((lo, hi, sanitize_label(rest)));
                }
            }
        }

        // Case 2: Timestamp or range at end of line (`Track Name — 03:15`, `Track — 03:15-05:40`).
        if parsed_entry.is_none() {
            parsed_entry = parse_trailing_span(&words).and_then(|(lo, hi, byte_start)| {
                let head = trim_separators(&trimmed[..byte_start]);
                (!head.is_empty()).then(|| (lo, hi, sanitize_label(head)))
            });
        }

        let Some((secs, end_secs, label)) = parsed_entry else {
            continue;
        };
        let time_ms = secs_to_ms_u32(secs);
        if max_ms.is_some_and(|cap| time_ms > cap.saturating_add(1_000)) {
            continue;
        }
        let clamped_ms = max_ms.map_or(time_ms, |cap| time_ms.min(cap));
        let raw_end_ms = end_secs.map(|es| {
            let raw_end = secs_to_ms_u32(es);
            max_ms.map_or(raw_end, |cap| raw_end.min(cap))
        });
        if let Some(existing_idx) = nearest_dedup_index(&out, clamped_ms) {
            let existing = &mut out[existing_idx];
            let (end_time_ms, final_label) =
                normalize_bookmark_fields(existing.time_ms, raw_end_ms, label);
            existing.end_time_ms = end_time_ms;
            existing.label = final_label;
        } else {
            let (end_time_ms, final_label) =
                normalize_bookmark_fields(clamped_ms, raw_end_ms, label);
            out.push(TrackBookmark {
                time_ms: clamped_ms,
                end_time_ms,
                label: final_label,
            });
            if out.len() >= MAX_BOOKMARKS_PER_TRACK {
                break;
            }
        }
    }

    out.sort_by_key(|b| b.time_ms);
    out
}

/// Formats bookmarks as portable `MM:SS Label` / `MM:SS–MM:SS Label` lines for clipboard export.
pub fn format_tracklist_text(items: &[TrackBookmark]) -> String {
    items
        .iter()
        .map(|b| format!("{} {}", format_bookmark_span(b), b.label))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Returns the active bookmark at `target_ms`: prefers a range containing `target_ms`,
/// otherwise falls back to the most recent open point bookmark at or before `target_ms`.
pub fn active_bookmark_at(items: &[TrackBookmark], target_ms: u32) -> Option<&TrackBookmark> {
    if items.is_empty() {
        return None;
    }
    let idx = items.partition_point(|b| b.time_ms <= target_ms);
    if idx == 0 {
        return None;
    }
    if let Some(range_bm) = items[..idx]
        .iter()
        .rev()
        .find(|b| b.end_time_ms.is_some_and(|end| target_ms <= end))
    {
        return Some(range_bm);
    }
    items[..idx]
        .iter()
        .rev()
        .find(|b| b.end_time_ms.is_none())
}

fn nearest_dedup_index(items: &[TrackBookmark], time_ms: u32) -> Option<usize> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| {
            let dist = b.time_ms.abs_diff(time_ms);
            (dist < DEDUP_WINDOW_MS).then_some((dist, b.time_ms, idx))
        })
        .min()
        .map(|(_, _, idx)| idx)
}

fn valid_range_end_ms(time_ms: u32, raw_end_ms: Option<u32>) -> Option<u32> {
    raw_end_ms.filter(|&end_ms| {
        end_ms
            .checked_sub(time_ms)
            .is_some_and(|span| span >= MIN_RANGE_SPAN_MS)
    })
}

fn normalize_bookmark_fields(
    time_ms: u32,
    raw_end_ms: Option<u32>,
    clean_label: String,
) -> (Option<u32>, String) {
    let end_time_ms = valid_range_end_ms(time_ms, raw_end_ms);
    let label = if clean_label.is_empty() {
        format_timestamp_ms(time_ms)
    } else {
        clean_label
    };
    (end_time_ms, label)
}

impl BookmarkStore {
    /// Loads `<cfg_dir>/bookmarks.json` with a hard `MAX_BOOKMARKS_FILE_BYTES` (6 MiB) read cap.
    /// When an existing file is oversized, unreadable, invalid UTF-8, or corrupt JSON, creates a
    /// one-time `0o600` `bookmarks.json.bad` backup and enters read-only recovery mode so future
    /// edits never clobber the user's original file.
    pub fn load(cfg_path: &Path) -> Self {
        let path = bookmarks_path(cfg_path);
        let reject_existing = || {
            let _ = crate::config::copy_rejected_backup_once_capped(
                &path,
                &path.with_extension("json.bad"),
                MAX_BOOKMARKS_FILE_BYTES,
            );
            Self {
                entries: Vec::new(),
                read_only_rejected: true,
            }
        };
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(_) => return reject_existing(),
        };
        if file
            .metadata()
            .is_ok_and(|meta| meta.len() > MAX_BOOKMARKS_FILE_BYTES)
        {
            return reject_existing();
        }
        let mut buf = Vec::new();
        let mut limited = file.take(MAX_BOOKMARKS_FILE_BYTES + 1);
        if limited.read_to_end(&mut buf).is_err() || buf.len() as u64 > MAX_BOOKMARKS_FILE_BYTES {
            return reject_existing();
        }
        let Ok(raw) = String::from_utf8(buf) else {
            return reject_existing();
        };
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let Ok(mut store) = serde_json::from_str::<Self>(raw) else {
            return reject_existing();
        };
        store.read_only_rejected = false;
        store.sanitize();
        store
    }

    /// Persists bookmarks atomically with `0o600` permissions (never touches `config.json`).
    ///
    /// Rejects serialized payloads above `MAX_BOOKMARKS_FILE_BYTES` before replacing the file
    /// on disk so `save()` can never write a store that `load()` would refuse to open, and
    /// surfaces unexpected filesystem errors when removing the file for an empty store.
    pub fn save(&self, cfg_path: &Path) -> Result<(), String> {
        if self.read_only_rejected {
            return Err("Bookmarks storage is in read-only recovery mode".to_string());
        }
        let path = bookmarks_path(cfg_path);
        if self.entries.is_empty() {
            return match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("Failed to remove bookmarks file: {e}")),
            };
        }
        let json = serde_json::to_vec(self)
            .map_err(|e| format!("Failed to serialize bookmarks: {e}"))?;
        if json.len() as u64 > MAX_BOOKMARKS_FILE_BYTES {
            return Err(format!(
                "Bookmarks file exceeds maximum size ({} > {} bytes)",
                json.len(),
                MAX_BOOKMARKS_FILE_BYTES
            ));
        }
        write_atomic_private_opts(&path, &json, false, true)
    }

    /// Applies `mutate` to `self`, persists to `cfg_path` when `changed(&result)` is `true`,
    /// and rolls back `self` if saving fails or `read_only` blocks disk writes so in-memory
    /// state stays consistent with disk.
    pub fn mutate_and_save<T>(
        &mut self,
        cfg_path: &Path,
        read_only: bool,
        mutate: impl FnOnce(&mut Self) -> T,
        changed: impl FnOnce(&T) -> bool,
    ) -> Result<T, String> {
        let snapshot = self.clone();
        let result = mutate(self);
        if !changed(&result) {
            return Ok(result);
        }
        if read_only || self.read_only_rejected {
            *self = snapshot;
            return Err("Storage is in read-only recovery mode".to_string());
        }
        if let Err(err) = self.save(cfg_path) {
            *self = snapshot;
            return Err(err);
        }
        Ok(result)
    }

    /// Drops all in-memory bookmark allocations immediately (used when disabling feature toggle).
    pub fn clear_memory(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
    }

    /// Resets in-memory bookmarks and clears read-only recovery state after a full Factory Reset purge.
    pub fn reset_after_purge(&mut self) {
        self.clear_memory();
        self.read_only_rejected = false;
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

    /// Adds a point or range bookmark (auto-normalizing reversed start/end to `(min, max)` and
    /// collapsing ranges shorter than `MIN_RANGE_SPAN_MS` to a single point marker).
    pub fn add_or_update(
        &mut self,
        track_id: u64,
        time_secs: f64,
        end_secs: Option<f64>,
        label: &str,
        duration_secs: Option<f64>,
    ) -> bool {
        if track_id == 0 {
            return false;
        }
        let clamp_opt = |s: f64| match duration_secs {
            Some(d) if d.is_finite() && d > 0.0 => s.clamp(0.0, d),
            _ => s.max(0.0),
        };
        let (start_s, end_opt_s) = match end_secs.filter(|e| e.is_finite()) {
            Some(e) => {
                let a = clamp_opt(time_secs);
                let b = clamp_opt(e);
                (a.min(b), Some(a.max(b)))
            }
            None => (clamp_opt(time_secs), None),
        };
        let time_ms = secs_to_ms_u32(start_s);
        let raw_end_ms = end_opt_s.map(secs_to_ms_u32);
        let clean = sanitize_label(label);

        if let Some(pos) = self.entries.iter().position(|e| e.track_id == track_id) {
            if let Some(item_idx) = nearest_dedup_index(&self.entries[pos].items, time_ms) {
                let existing = &mut self.entries[pos].items[item_idx];
                let (end_time_ms, final_label) =
                    normalize_bookmark_fields(existing.time_ms, raw_end_ms, clean);
                existing.end_time_ms = end_time_ms;
                existing.label = final_label;
            } else {
                if self.entries[pos].items.len() >= MAX_BOOKMARKS_PER_TRACK {
                    return false;
                }
                let (end_time_ms, final_label) =
                    normalize_bookmark_fields(time_ms, raw_end_ms, clean);
                self.entries[pos].items.push(TrackBookmark {
                    time_ms,
                    end_time_ms,
                    label: final_label,
                });
                self.entries[pos].items.sort_by_key(|b| b.time_ms);
            }
            self.entries[pos].updated_at = now_unix_secs_u32();
            self.promote_entry_to_front(pos);
            return true;
        }

        let (end_time_ms, final_label) = normalize_bookmark_fields(time_ms, raw_end_ms, clean);
        self.entries.insert(
            0,
            TrackBookmarksEntry {
                track_id,
                updated_at: now_unix_secs_u32(),
                items: vec![TrackBookmark {
                    time_ms,
                    end_time_ms,
                    label: final_label,
                }],
            },
        );
        self.enforce_track_cap();
        true
    }

    pub fn rename_by_time(&mut self, track_id: u64, time_ms: u32, new_label: &str) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.track_id == track_id) else {
            return false;
        };
        let clean = sanitize_label(new_label);
        if clean.is_empty() {
            return false;
        }
        let Some(item) = self.entries[pos]
            .items
            .iter_mut()
            .find(|b| b.time_ms == time_ms)
        else {
            return false;
        };
        item.label = clean;
        self.entries[pos].updated_at = now_unix_secs_u32();
        self.promote_entry_to_front(pos);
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
            self.promote_entry_to_front(pos);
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
            if self.add_or_update(
                track_id,
                f64::from(bm.time_ms) / 1000.0,
                bm.end_time_ms.map(|e| f64::from(e) / 1000.0),
                &bm.label,
                duration_secs,
            ) {
                applied += 1;
            }
        }
        applied
    }

    fn promote_entry_to_front(&mut self, pos: usize) {
        if pos > 0 && pos < self.entries.len() {
            self.entries[..=pos].rotate_right(1);
        }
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
                    let end_time_ms = valid_range_end_ms(bm.time_ms, bm.end_time_ms);
                    items.push(TrackBookmark {
                        time_ms: bm.time_ms,
                        end_time_ms,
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

        // Range parsing (forward, reversed, and <1s jitter collapse)
        assert_eq!(parse_timestamp_range_secs("03:15 - 05:40"), Some((195.0, Some(340.0))));
        assert_eq!(parse_timestamp_range_secs("05:40–03:15"), Some((195.0, Some(340.0))));
        assert_eq!(parse_timestamp_range_secs("[01:00 -> 01:00]"), Some((60.0, None)));
        assert_eq!(parse_timestamp_range_secs("03:15"), Some((195.0, None)));
    }

    #[test]
    fn parses_soundcloud_comment_tracklists_with_mixed_separators() {
        let raw = "\
            00:00 Intro\n\
            03:15 – Midnight City\n\
            07:42 — Track Two\n\
            [12:05] | Deep House ID\n\
            1. 18:30 · Sunset Groove\n\
            20:00 - 21:30 Peak Drop\n\
            Final Drop — 24:10-25:00\n\
            garbage line without timestamp\n";
        let items = parse_tracklist_text(raw, Some(1800.0));
        assert_eq!(items.len(), 7);
        assert_eq!(items[0].label, "Intro");
        assert_eq!(items[1].label, "Midnight City");
        assert_eq!(items[2].label, "Track Two");
        assert_eq!(items[3].label, "Deep House ID");
        assert_eq!(items[4].label, "Sunset Groove");
        assert_eq!(items[5].label, "Peak Drop");
        assert_eq!(items[5].time_ms, 1_200_000);
        assert_eq!(items[5].end_time_ms, Some(1_290_000));
        assert_eq!(items[6].label, "Final Drop");
        assert_eq!(items[6].time_ms, 1_450_000);
        assert_eq!(items[6].end_time_ms, Some(1_500_000));
    }

    #[test]
    fn paste_parser_enforces_64kib_and_500_line_guards() {
        use std::fmt::Write;
        let mut huge = String::new();
        for i in 0..800 {
            let _ = writeln!(huge, "{:02}:{:02} - Track {i}", i / 60, i % 60);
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
    fn load_rejects_files_over_size_cap() {
        let (dir, cfg) = temp_cfg_path("oversize");
        let bm_path = bookmarks_path(&cfg);
        let big = vec![b' '; (MAX_BOOKMARKS_FILE_BYTES as usize) + 64];
        fs::write(&bm_path, big).unwrap();
        let store = BookmarkStore::load(&cfg);
        assert!(store.bookmarks_for(1).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_multibyte_store_round_trips_and_save_rejects_oversize_without_clobbering() {
        let (dir, cfg) = temp_cfg_path("max_multibyte");
        let label = "🎵".repeat(MAX_LABEL_CHARS);
        let mut store = BookmarkStore::default();
        for tid in 1..=(MAX_BOOKMARKED_TRACKS as u64) {
            for idx in 0..MAX_BOOKMARKS_PER_TRACK {
                let start = (idx as f64) * 2.0;
                assert!(store.add_or_update(tid, start, Some(start + 1.0), &label, None));
            }
        }
        store.save(&cfg).unwrap();
        let loaded = BookmarkStore::load(&cfg);
        assert_eq!(loaded.entries.len(), MAX_BOOKMARKED_TRACKS);
        assert_eq!(loaded.bookmarks_for(1).len(), MAX_BOOKMARKS_PER_TRACK);
        assert_eq!(loaded.bookmarks_for(1)[0].label, label);
        assert_eq!(loaded.bookmarks_for(1)[0].end_time_ms, Some(1_000));

        // Oversize payload constructed past public caps must be rejected before replacing disk.
        let before_bytes = fs::read(bookmarks_path(&cfg)).unwrap();
        let mut oversized = store;
        oversized.entries.push(TrackBookmarksEntry {
            track_id: 999_999,
            updated_at: 1,
            items: vec![TrackBookmark {
                time_ms: 0,
                end_time_ms: None,
                label: "x".repeat((MAX_BOOKMARKS_FILE_BYTES as usize) + 16),
            }],
        });
        assert!(oversized.save(&cfg).is_err());
        assert_eq!(fs::read(bookmarks_path(&cfg)).unwrap(), before_bytes);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_save_ignores_missing_file_and_surfaces_other_errors() {
        let (dir, cfg) = temp_cfg_path("empty_save");
        // Missing file is a benign no-op.
        BookmarkStore::default().save(&cfg).unwrap();

        // Removing an existing bookmarks file when cleared to empty succeeds cleanly.
        let mut live = BookmarkStore::default();
        assert!(live.add_or_update(1, 5.0, None, "Temp", Some(30.0)));
        live.save(&cfg).unwrap();
        assert!(bookmarks_path(&cfg).is_file());
        assert!(live.clear_track(1));
        live.save(&cfg).unwrap();
        assert!(!bookmarks_path(&cfg).exists());

        // A directory at `bookmarks.json` cannot be removed as a file and must error.
        fs::create_dir(bookmarks_path(&cfg)).unwrap();
        assert!(BookmarkStore::default().save(&cfg).is_err());

        // `mutate_and_save` rolls back in-memory mutations when disk persistence fails.
        let mut store = BookmarkStore::default();
        assert!(store.add_or_update(42, 10.0, None, "Keep me", Some(60.0)));
        assert!(store
            .mutate_and_save(&cfg, false, |s| s.clear_track(42), |&cleared| cleared)
            .is_err());
        assert_eq!(store.bookmarks_for(42).len(), 1);
        assert_eq!(store.bookmarks_for(42)[0].label, "Keep me");

        // No-op mutations do not touch disk even when the path is blocked.
        assert!(!store
            .mutate_and_save(&cfg, false, |s| s.clear_track(999), |&cleared| cleared)
            .unwrap());

        // Read-only recovery mode rejects changing mutations without touching disk and rolls back.
        let ro_cfg = dir.join("ro_dir").join("config.json");
        assert!(store
            .mutate_and_save(
                &ro_cfg,
                true,
                |s| s.add_or_update(42, 20.0, None, "Blocked", Some(60.0)),
                |&added| added,
            )
            .is_err());
        assert_eq!(store.bookmarks_for(42).len(), 1);
        assert!(!bookmarks_path(&ro_cfg).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mru_updates_only_on_successful_edits_and_dedup_keeps_nearest_timestamp() {
        // 1. Renaming a bookmark on the oldest track counts as recent use and prevents eviction.
        let mut store = BookmarkStore::default();
        for tid in 1..=(MAX_BOOKMARKED_TRACKS as u64) {
            assert!(store.add_or_update(tid, 10.0, None, "Initial", Some(60.0)));
        }
        assert_eq!(store.entries.last().map(|e| e.track_id), Some(1));
        assert!(store.rename_by_time(1, 10_000, "Recently renamed"));
        assert_eq!(store.entries.first().map(|e| e.track_id), Some(1));
        assert!(store.add_or_update(
            MAX_BOOKMARKED_TRACKS as u64 + 1,
            10.0,
            None,
            "New",
            Some(60.0),
        ));
        assert_eq!(store.bookmarks_for(1).len(), 1);
        assert_eq!(store.bookmarks_for(1)[0].label, "Recently renamed");
        assert!(store.bookmarks_for(2).is_empty());

        // Failed rename must not move a track to the front.
        let oldest_tid = store.entries.last().unwrap().track_id;
        assert!(!store.rename_by_time(oldest_tid, 10_000, "   "));
        assert_eq!(store.entries.last().map(|e| e.track_id), Some(oldest_tid));

        // 2. Rejected add at 64-marker capacity must not move track A ahead of track B,
        // while updating an existing marker on a full track succeeds and promotes it.
        let mut cap_store = BookmarkStore::default();
        for idx in 0..MAX_BOOKMARKS_PER_TRACK {
            assert!(cap_store.add_or_update(10, (idx as f64) * 2.0, None, "A", None));
        }
        assert!(cap_store.add_or_update(20, 5.0, None, "B", None));
        assert_eq!(cap_store.entries[0].track_id, 20);
        assert!(!cap_store.add_or_update(10, 500.0, None, "Overflow", None));
        assert_eq!(cap_store.entries[0].track_id, 20);
        assert!(cap_store.add_or_update(10, 0.0, None, "Updated A0", None));
        assert_eq!(cap_store.entries[0].track_id, 10);
        assert_eq!(cap_store.bookmarks_for(10)[0].label, "Updated A0");

        // Removing a marker while others remain also promotes the edited track; missing removes do not.
        assert!(!cap_store.remove_by_time(20, 999_000));
        assert_eq!(cap_store.entries[0].track_id, 10);
        assert!(cap_store.add_or_update(20, 15.0, None, "B2", None));
        assert!(cap_store.add_or_update(30, 5.0, None, "C", None));
        assert_eq!(cap_store.entries[0].track_id, 30);
        assert!(cap_store.remove_by_time(20, 15_000));
        assert_eq!(cap_store.entries[0].track_id, 20);

        // 3. Updating within the 1s dedup window targets the nearest marker without drifting its
        // timestamp into collision with a neighbor on reload.
        let (dir, cfg) = temp_cfg_path("dedup_nearest");
        let mut dedup = BookmarkStore::default();
        assert!(dedup.add_or_update(7, 10.0, None, "First", Some(60.0)));
        assert!(dedup.add_or_update(7, 11.2, None, "Second", Some(60.0)));
        assert!(dedup.add_or_update(7, 10.8, Some(11.9), "Nearer", Some(60.0)));
        assert_eq!(dedup.bookmarks_for(7).len(), 2);
        assert_eq!(dedup.bookmarks_for(7)[0].time_ms, 10_000);
        assert_eq!(dedup.bookmarks_for(7)[0].label, "First");
        assert_eq!(dedup.bookmarks_for(7)[1].time_ms, 11_200);
        assert_eq!(dedup.bookmarks_for(7)[1].label, "Nearer");
        // 11.9s - 11.2s = 0.7s < MIN_RANGE_SPAN_MS, so range collapses consistently with sanitize().
        assert_eq!(dedup.bookmarks_for(7)[1].end_time_ms, None);

        dedup.save(&cfg).unwrap();
        let reloaded = BookmarkStore::load(&cfg);
        assert_eq!(reloaded.bookmarks_for(7), dedup.bookmarks_for(7));

        // 4. Range span checks use checked subtraction so timestamps near u32::MAX never saturate
        // into zero-length ranges.
        let mut edge = BookmarkStore::default();
        assert!(edge.add_or_update(9, 4_294_968.0, None, "Max", None));
        assert!(edge.add_or_update(9, 4_294_967.0, Some(4_294_968.0), "ZeroSpan", None));
        assert_eq!(edge.bookmarks_for(9)[0].time_ms, u32::MAX);
        assert_eq!(edge.bookmarks_for(9)[0].end_time_ms, None);
        assert_eq!(
            format_bookmark_span(&TrackBookmark {
                time_ms: u32::MAX,
                end_time_ms: Some(u32::MAX),
                label: "Max".to_string(),
            }),
            format_timestamp_ms(u32::MAX)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trip_persistence_active_chapter_and_mru_eviction() {
        let (dir, cfg) = temp_cfg_path("roundtrip");
        let mut store = BookmarkStore::default();
        // Reversed range (250s -> 195s) must normalize to (195s..=250s).
        assert!(store.add_or_update(42, 250.0, Some(195.0), "Midnight City", Some(600.0)));
        assert!(store.add_or_update(42, 10.0, None, "Intro", Some(600.0)));
        assert_eq!(store.bookmarks_for(42).len(), 2);
        assert_eq!(store.bookmarks_for(42)[1].time_ms, 195_000);
        assert_eq!(store.bookmarks_for(42)[1].end_time_ms, Some(250_000));
        assert_eq!(active_bookmark_at(store.bookmarks_for(42), 5_000), None);
        assert_eq!(
            active_bookmark_at(store.bookmarks_for(42), 60_000).map(|b| b.label.as_str()),
            Some("Intro")
        );
        assert_eq!(
            active_bookmark_at(store.bookmarks_for(42), 220_000).map(|b| b.label.as_str()),
            Some("Midnight City")
        );
        // Past the range end (280s > 250s), falls back to the open point bookmark "Intro".
        assert_eq!(
            active_bookmark_at(store.bookmarks_for(42), 280_000).map(|b| b.label.as_str()),
            Some("Intro")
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
        assert_eq!(loaded.bookmarks_for(42)[1].end_time_ms, Some(250_000));
        assert_eq!(
            format_tracklist_text(loaded.bookmarks_for(42)),
            "00:10 Opening\n03:15–04:10 Midnight City"
        );
        assert!(loaded.remove_by_time(42, 10_000));
        assert_eq!(loaded.bookmarks_for(42).len(), 1);

        // MRU cap enforcement
        let mut big = BookmarkStore::default();
        for tid in 1..=(MAX_BOOKMARKED_TRACKS as u64 + 25) {
            big.add_or_update(tid, 5.0, None, "T", Some(60.0));
        }
        assert_eq!(big.entries.len(), MAX_BOOKMARKED_TRACKS);
        assert!(big.bookmarks_for(1).is_empty());
        assert_eq!(
            big.bookmarks_for(MAX_BOOKMARKED_TRACKS as u64 + 25).len(),
            1
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_bookmarks_creates_bad_backup_and_blocks_overwrite() {
        let dir = std::env::temp_dir().join(format!(
            "motly_bookmarks_corrupt_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("config.json");
        let bm_path = bookmarks_path(&cfg);
        let bad_path = bm_path.with_extension("json.bad");
        let corrupt = b"{not valid bookmarks json";
        fs::write(&bm_path, corrupt).unwrap();

        let mut loaded = BookmarkStore::load(&cfg);
        assert!(loaded.is_empty());
        assert!(loaded.read_only_rejected);
        assert_eq!(fs::read(&bad_path).unwrap(), corrupt);

        // Subsequent mutations & saves refuse to clobber the user's corrupt file.
        let err = loaded
            .mutate_and_save(
                &cfg,
                false,
                |s| s.add_or_update(42, 10.0, None, "Intro", Some(60.0)),
                |&changed| changed,
            )
            .unwrap_err();
        assert!(err.contains("read-only"));
        assert!(loaded.is_empty());
        assert_eq!(fs::read(&bm_path).unwrap(), corrupt);
        assert!(loaded.save(&cfg).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
