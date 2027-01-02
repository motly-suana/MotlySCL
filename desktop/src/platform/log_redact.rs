// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Linear-time, zero-regex panic & crash log redaction and bounded file rotation.
//!
//! Designed to be safe inside `std::panic::set_hook`:
//! - Pre-truncates oversized panic payloads before redaction to prevent memory/CPU spikes.
//! - Uses only `O(n)` byte/char scans (no regex compilation or backtracking).
//! - Clamps output strictly on valid UTF-8 character boundaries so it can never double-panic.

use std::path::{Path, PathBuf};

/// Hard cap per written crash log entry (bytes).
pub const MAX_CRASH_LOG_ENTRY_BYTES: usize = 4096;
/// Hard cap for `crash.log` before rotating once to `crash.log.1` (256 KiB).
pub const MAX_CRASH_LOG_FILE_BYTES: u64 = 256 * 1024;
/// Raw pre-truncation cap before running redaction passes (8 KiB).
const PRE_TRUNCATE_BYTES: usize = MAX_CRASH_LOG_ENTRY_BYTES * 2;

const SENSITIVE_KEYS: &[&str] = &[
    "track_authorization",
    "web_discover_token",
    "oauth_session_id",
    "authorization",
    "refresh_token",
    "access_token",
    "x-session-id",
    "oauth_token",
    "client_id",
    "password",
    "secret",
    "bearer",
];

/// Truncates `input` to at most `max_bytes` bytes without ever splitting a multi-byte UTF-8 char.
pub fn truncate_utf8_safe(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

/// Redacts OS user home directories, URL query strings/fragments, sensitive key-value secrets,
/// JWTs, and legacy SoundCloud OAuth tokens from crash text in `O(n)` time, clamped to
/// `<= MAX_CRASH_LOG_ENTRY_BYTES` on a valid UTF-8 boundary.
pub fn redact_crash_text(input: &str, home_dir: Option<&str>) -> String {
    let pre = truncate_utf8_safe(input, PRE_TRUNCATE_BYTES);
    let step1 = match home_dir {
        Some(h) => redact_exact_home_dir(pre, h),
        None => pre.to_string(),
    };
    let step2 = redact_generic_home_paths(&step1);
    let step3 = redact_url_queries_and_fragments(&step2);
    let step4 = redact_sensitive_key_values(&step3);
    let step5 = redact_standalone_tokens(&step4);
    let clamped = truncate_utf8_safe(&step5, MAX_CRASH_LOG_ENTRY_BYTES);
    if clamped.len() == step5.len() {
        step5
    } else {
        clamped.to_string()
    }
}

/// Rotates `log_path` to `<log_path>.1` when it is a regular file at or above `max_bytes`,
/// bounding on-disk crash log growth without following symlinks.
pub fn rotate_crash_log_if_oversized(log_path: &Path, max_bytes: u64) {
    let Ok(meta) = std::fs::symlink_metadata(log_path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() < max_bytes {
        return;
    }
    let mut backup_os = log_path.as_os_str().to_os_string();
    backup_os.push(".1");
    let backup = PathBuf::from(backup_os);
    if let Ok(bmeta) = std::fs::symlink_metadata(&backup) {
        if bmeta.file_type().is_dir() {
            return;
        }
        let _ = std::fs::remove_file(&backup);
    }
    let _ = std::fs::rename(log_path, &backup);
}

#[inline]
fn is_path_stop_byte(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'/' | b'\\' | b'"' | b'\'' | b')' | b']' | b'}' | b'>' | b',' | b';'
        )
}

#[inline]
fn is_url_stop_byte(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b')' | b']' | b'}' | b'>' | b',')
}

#[inline]
fn is_value_stop_byte(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'&' | b',' | b';' | b'}' | b']' | b')' | b'"' | b'\'' | b'<' | b'>'
        )
}

#[inline]
fn is_base64url_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

#[inline]
fn is_key_boundary_before(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || !(bytes[idx - 1].is_ascii_alphanumeric() || bytes[idx - 1] == b'_')
}

fn redact_exact_home_dir(input: &str, home_dir: &str) -> String {
    let trimmed = home_dir.trim_end_matches(['/', '\\']);
    if trimmed.len() < 4 {
        return input.to_string();
    }
    let alt = if trimmed.contains('\\') {
        Some(trimmed.replace('\\', "/"))
    } else if trimmed.contains('/') {
        Some(trimmed.replace('/', "\\"))
    } else {
        None
    };
    let case_insensitive = trimmed.len() >= 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':';

    let mut out = replace_path_prefix(input, trimmed, case_insensitive);
    if let Some(ref alt_path) = alt {
        if alt_path != trimmed {
            out = replace_path_prefix(&out, alt_path, case_insensitive);
        }
    }
    out
}

fn replace_path_prefix(input: &str, needle: &str, case_insensitive: bool) -> String {
    let nlen = needle.len();
    if nlen == 0 || input.len() < nlen {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let nbytes = needle.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;

    while i + nlen <= bytes.len() {
        let matched = if input.is_char_boundary(i) && input.is_char_boundary(i + nlen) {
            if case_insensitive {
                bytes[i..i + nlen].eq_ignore_ascii_case(nbytes)
            } else {
                &bytes[i..i + nlen] == nbytes
            }
        } else {
            false
        };
        if matched {
            let before_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after_ok = i + nlen == bytes.len() || is_path_stop_byte(bytes[i + nlen]);
            if before_ok && after_ok {
                out.push_str(&input[last..i]);
                out.push('~');
                i += nlen;
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&input[last..]);
    out
}

fn match_generic_home_prefix(bytes: &[u8], i: usize) -> Option<usize> {
    let rest = &bytes[i..];
    if rest.starts_with(b"/home/") {
        return Some(6);
    }
    if rest.starts_with(b"/Users/") {
        return Some(7);
    }
    if rest.len() >= 9
        && rest[0].is_ascii_alphabetic()
        && rest[1] == b':'
        && (rest[2] == b'\\' || rest[2] == b'/')
        && rest[3..8].eq_ignore_ascii_case(b"users")
        && (rest[8] == b'\\' || rest[8] == b'/')
    {
        return Some(9);
    }
    None
}

fn redact_generic_home_paths(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;

    while i < bytes.len() {
        if let Some(plen) = match_generic_home_prefix(bytes, i) {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if before_ok && input.is_char_boundary(i) {
                let user_start = i + plen;
                let mut user_end = user_start;
                while user_end < bytes.len() && !is_path_stop_byte(bytes[user_end]) {
                    user_end += 1;
                }
                if user_end > user_start && input.is_char_boundary(user_end) {
                    out.push_str(&input[last..i]);
                    out.push('~');
                    i = user_end;
                    last = i;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&input[last..]);
    out
}

fn redact_url_queries_and_fragments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;

    while i < bytes.len() {
        let rest = &bytes[i..];
        let scheme_len = if rest.len() >= 8 && rest[..8].eq_ignore_ascii_case(b"https://") {
            Some(8)
        } else if rest.len() >= 7 && rest[..7].eq_ignore_ascii_case(b"http://") {
            Some(7)
        } else {
            None
        };
        if let Some(slen) = scheme_len {
            if input.is_char_boundary(i) {
                let mut end = i + slen;
                let mut marker: Option<(usize, u8)> = None;
                while end < bytes.len() && !is_url_stop_byte(bytes[end]) {
                    if marker.is_none() && (bytes[end] == b'?' || bytes[end] == b'#') {
                        marker = Some((end, bytes[end]));
                    }
                    end += 1;
                }
                if let Some((mpos, ch)) = marker {
                    if input.is_char_boundary(mpos) && input.is_char_boundary(end) {
                        out.push_str(&input[last..mpos]);
                        out.push(ch as char);
                        out.push_str("[REDACTED]");
                        i = end;
                        last = i;
                        continue;
                    }
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&input[last..]);
    out
}

fn redact_sensitive_key_values(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;

    while i < bytes.len() {
        if !is_key_boundary_before(bytes, i) || !input.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let rest = &bytes[i..];
        let matched_key = SENSITIVE_KEYS.iter().copied().find(|&k| {
            rest.len() >= k.len() && rest[..k.len()].eq_ignore_ascii_case(k.as_bytes())
        });
        let Some(key) = matched_key else {
            i += 1;
            continue;
        };

        let mut j = i + key.len();
        // Optional closing quote around JSON key name, e.g. `"oauth_token": "..."`
        if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
            j += 1;
        }
        let sep_start = j;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        let has_sep = if j < bytes.len() && (bytes[j] == b'=' || bytes[j] == b':') {
            j += 1;
            true
        } else {
            key == "bearer" && j > sep_start
        };
        if !has_sep {
            i += key.len();
            continue;
        }
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        // Unwrap Rust Debug `Some(...)` wrapper so inner secret string is redacted cleanly.
        if bytes[j..].starts_with(b"Some(") {
            j += 5;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
        }
        // Optional opening quote
        let mut quote: Option<u8> = None;
        if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
            quote = Some(bytes[j]);
            j += 1;
        }
        // Preserve `Bearer ` / `OAuth ` auth scheme prefix while redacting the credential.
        if bytes[j..].len() >= 7 && bytes[j..j + 7].eq_ignore_ascii_case(b"bearer ") {
            j += 7;
        } else if bytes[j..].len() >= 6 && bytes[j..j + 6].eq_ignore_ascii_case(b"oauth ") {
            j += 6;
        }
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        let val_start = j;
        let mut val_end = val_start;
        if let Some(q) = quote {
            while val_end < bytes.len() && bytes[val_end] != q && bytes[val_end] != b'\n' {
                val_end += 1;
            }
        } else {
            while val_end < bytes.len() && !is_value_stop_byte(bytes[val_end]) {
                val_end += 1;
            }
        }
        if val_end > val_start && input.is_char_boundary(val_start) && input.is_char_boundary(val_end)
        {
            let val = &input[val_start..val_end];
            if val != "None" && val != "<redacted>" && val != "[REDACTED]" {
                out.push_str(&input[last..val_start]);
                out.push_str("[REDACTED]");
                i = val_end;
                last = i;
                continue;
            }
        }
        i = val_end.max(i + key.len());
    }
    out.push_str(&input[last..]);
    out
}

fn match_jwt_span(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 && is_base64url_byte(bytes[i - 1]) {
        return None;
    }
    if bytes.len().saturating_sub(i) < 14 || &bytes[i..i + 3] != b"eyJ" {
        return None;
    }
    let mut j = i;
    let mut segs = 0u8;
    loop {
        let seg_start = j;
        while j < bytes.len() && is_base64url_byte(bytes[j]) {
            j += 1;
        }
        if j - seg_start < 4 {
            return None;
        }
        segs += 1;
        if segs == 3 {
            return Some(j);
        }
        if j >= bytes.len() || bytes[j] != b'.' {
            return None;
        }
        j += 1;
    }
}

fn match_legacy_sc_token_span(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_' || bytes[i - 1] == b'-')
    {
        return None;
    }
    if bytes.len().saturating_sub(i) < 16 || &bytes[i..i + 2] != b"2-" {
        return None;
    }
    let mut j = i + 2;
    let d1_start = j;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j - d1_start < 3 || j >= bytes.len() || bytes[j] != b'-' {
        return None;
    }
    j += 1;
    let d2_start = j;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j - d2_start < 3 || j >= bytes.len() || bytes[j] != b'-' {
        return None;
    }
    j += 1;
    let tail_start = j;
    while j < bytes.len() && is_base64url_byte(bytes[j]) {
        j += 1;
    }
    if j - tail_start < 6 {
        return None;
    }
    Some(j)
}

fn redact_standalone_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    let mut last = 0usize;

    while i < bytes.len() {
        let span_end = match_jwt_span(bytes, i).or_else(|| match_legacy_sc_token_span(bytes, i));
        if let Some(end) = span_end {
            if input.is_char_boundary(i) && input.is_char_boundary(end) {
                out.push_str(&input[last..i]);
                out.push_str("[REDACTED]");
                i = end;
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&input[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_unix_macos_and_windows_home_paths() {
        let linux = redact_crash_text(
            "failed reading /home/alice/.config/motlyscl/config.json",
            Some("/home/alice"),
        );
        assert_eq!(linux, "failed reading ~/.config/motlyscl/config.json");

        let mac = redact_crash_text(
            "panic at /Users/bob/Library/Application Support/MotlySCL/db",
            None,
        );
        assert_eq!(mac, "panic at ~/Library/Application Support/MotlySCL/db");

        let win = redact_crash_text(
            r"cannot open C:\Users\Charlie\AppData\Roaming\MotlySCL\config.json",
            Some(r"c:\users\charlie\"),
        );
        assert_eq!(win, r"cannot open ~\AppData\Roaming\MotlySCL\config.json");

        let win_slash = redact_crash_text(
            "failed at D:/Users/Dana/Music/track.flac",
            None,
        );
        assert_eq!(win_slash, "failed at ~/Music/track.flac");
    }

    #[test]
    fn ignores_short_root_home_dir_under_4_chars() {
        let out = redact_crash_text("path /etc/hosts and C:\\Windows", Some("/"));
        assert_eq!(out, "path /etc/hosts and C:\\Windows");

        let win_root = redact_crash_text("path C:\\Windows\\System32", Some("C:\\"));
        assert_eq!(win_root, "path C:\\Windows\\System32");
    }

    #[test]
    fn redacts_url_query_and_preserves_host_and_path() {
        let raw = "GET https://api-v2.soundcloud.com/tracks/123?client_id=abc123&oauth_token=xyz failed (https://cf-media.sndcdn.com/audio.mp3#frag=1)";
        let out = redact_crash_text(raw, None);
        assert!(out.contains("https://api-v2.soundcloud.com/tracks/123?[REDACTED]"));
        assert!(out.contains("https://cf-media.sndcdn.com/audio.mp3#[REDACTED]"));
        assert!(!out.contains("abc123"));
        assert!(!out.contains("xyz"));
        assert!(!out.contains("frag=1"));
    }

    #[test]
    fn redacts_jwt_legacy_tokens_and_auth_headers() {
        // Synthesize JWT dynamically so static secret scanners never mistake test fixtures for live tokens.
        let fake_jwt = [
            "eyJ",
            "hbGciOiJIUzI1NiJ9",
            ".",
            "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
            ".",
            "signaturePartABCDEF1234",
        ]
        .concat();
        let fake_legacy = ["2", "291847", "99887766", "SecretSuffix99"].join("-");
        let raw = format!(
            "Authorization: OAuth {fake_jwt}, x-session-id: sess_991122, raw={fake_legacy}, secret=\"top_secret\", oauth_token: Some(\"raw_debug_tok\")"
        );
        let out = redact_crash_text(&raw, None);
        assert!(!out.contains(&fake_jwt));
        assert!(!out.contains(&fake_legacy));
        assert!(!out.contains("sess_991122"));
        assert!(!out.contains("top_secret"));
        assert!(!out.contains("raw_debug_tok"));
        assert!(out.contains("[REDACTED]"));
    }

    #[test]
    fn truncates_at_4096_bytes_on_vietnamese_and_emoji_utf8_boundary_without_panic() {
        let chunk = "Tiếng Việt 🎵 nhạc rất hay ";
        let huge = chunk.repeat(400);
        assert!(huge.len() > MAX_CRASH_LOG_ENTRY_BYTES * 2);
        let out = redact_crash_text(&huge, None);
        assert!(out.len() <= MAX_CRASH_LOG_ENTRY_BYTES);
        assert!(std::str::from_utf8(out.as_bytes()).is_ok());

        for cut in 0..chunk.len() {
            let sliced = truncate_utf8_safe(chunk, cut);
            assert!(sliced.len() <= cut);
            assert!(std::str::from_utf8(sliced.as_bytes()).is_ok());
        }
    }

    #[test]
    fn pretruncates_huge_panic_payload_safely() {
        let huge = "A".repeat(1_000_000);
        let out = redact_crash_text(&huge, Some("/home/tester"));
        assert_eq!(out.len(), MAX_CRASH_LOG_ENTRY_BYTES);
    }

    #[test]
    fn rotates_oversized_crash_log_and_keeps_single_backup() {
        let base = std::env::temp_dir().join(format!(
            "motly_crash_rotate_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let log = base.join("crash.log");
        let backup = base.join("crash.log.1");

        std::fs::write(&log, b"small").unwrap();
        rotate_crash_log_if_oversized(&log, 64);
        assert!(log.exists());
        assert!(!backup.exists());

        std::fs::write(&log, vec![b'X'; 128]).unwrap();
        rotate_crash_log_if_oversized(&log, 64);
        assert!(!log.exists());
        assert_eq!(std::fs::metadata(&backup).unwrap().len(), 128);

        // Second rotation overwrites `.1` cleanly.
        std::fs::write(&log, vec![b'Y'; 96]).unwrap();
        rotate_crash_log_if_oversized(&log, 64);
        assert!(!log.exists());
        assert_eq!(std::fs::metadata(&backup).unwrap().len(), 96);

        let _ = std::fs::remove_dir_all(&base);
    }
}
