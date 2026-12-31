// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-extra-dependency parsers for LRC, YRC, and `lyricsfile` formats:
//! - Standard LRC & Enhanced LRC (`<mm:ss.xx>word`, `[offset:+/-ms]`, duet `v1:`/`[v2]`, `[bg:...]`)
//! - NetEase Cloud Music word-timed YRC (`[line_ms,dur](word_ms,dur,0)text`)
//! - LRCLIB `lyricsfile` YAML subset (bounded <= 512 KiB & <= 5,000 lines, UTF-8 safe)

use super::{LyricLine, LyricWord, SyncPrecision, MAX_LYRICS_BYTES};

const MAX_LYRICSFILE_LINES: usize = 5_000;
pub(crate) const MAX_PARSED_LYRIC_LINES: usize = 1_500;
pub(crate) const MAX_WORDS_PER_LINE: usize = 256;
/// Sanity upper bounds on upstream syllable/line durations so malformed provider metadata
/// (e.g., 60s-90s end timestamps on a final line) never keeps finished lyrics lit indefinitely.
pub(crate) const MAX_WORD_DURATION_SECS: f64 = 12.0;
pub(crate) const MAX_LINE_DURATION_SECS: f64 = 25.0;

#[derive(Debug, Clone, Default)]
pub struct ParsedLyricsFile {
    pub lines: Vec<LyricLine>,
    pub instrumental: bool,
    pub precision: SyncPrecision,
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let mut parts = tag.split(':');
    let first = parts.next()?.trim().parse::<f64>().ok()?;
    let second = parts.next()?.trim().parse::<f64>().ok()?;
    let third = match parts.next() {
        Some(raw) => {
            if parts.next().is_some() {
                return None;
            }
            Some(raw.trim().parse::<f64>().ok()?)
        }
        None => None,
    };
    let (h, m, s) = match third {
        Some(secs) => (first, second, secs),
        None => (0.0, first, second),
    };
    if !h.is_finite() || !m.is_finite() || !s.is_finite() || h < 0.0 || m < 0.0 || s < 0.0 {
        return None;
    }
    let total = h * 3600.0 + m * 60.0 + s;
    if !total.is_finite() || total > 86_400.0 * 7.0 {
        return None;
    }
    Some(total)
}

/// Parses optional Enhanced LRC word tags (`<mm:ss.xx>word`) within a single line.
fn parse_enhanced_lrc_words(raw: &str) -> (String, Vec<LyricWord>) {
    if !raw.contains('<') || !raw.contains('>') {
        return (raw.trim().to_string(), Vec::new());
    }
    let mut words: Vec<LyricWord> = Vec::new();
    let mut plain = String::with_capacity(raw.len());
    let mut rest = raw;
    let mut current_time: Option<f64> = None;

    while let Some(open) = rest.find('<') {
        let before = &rest[..open];
        if !before.is_empty() {
            if let Some(t) = current_time {
                if words.len() < MAX_WORDS_PER_LINE {
                    words.push(LyricWord {
                        time_secs: t,
                        duration_secs: 0.0,
                        text: before.to_string(),
                    });
                }
            }
            plain.push_str(before);
        }
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('>') else {
            plain.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let tag = &after_open[..close];
        if let Some(t) = parse_lrc_timestamp(tag) {
            current_time = Some(t);
            rest = &after_open[close + 1..];
        } else {
            plain.push_str(&rest[open..open + 1 + close + 1]);
            rest = &after_open[close + 1..];
        }
    }
    if !rest.is_empty() {
        if let Some(t) = current_time {
            if words.len() < MAX_WORDS_PER_LINE {
                words.push(LyricWord {
                    time_secs: t,
                    duration_secs: 0.0,
                    text: rest.to_string(),
                });
            }
        }
        plain.push_str(rest);
    }

    if words.is_empty() {
        return (plain.trim().to_string(), Vec::new());
    }
    for i in 0..words.len() {
        let dur = if i + 1 < words.len() {
            let diff = words[i + 1].time_secs - words[i].time_secs;
            if diff.is_finite() {
                diff.clamp(0.06, 6.0)
            } else {
                0.45
            }
        } else {
            0.45
        };
        words[i].duration_secs = dur;
    }
    (plain.trim().to_string(), words)
}

fn parse_lrc_voice_tag(tag: &str) -> Option<u8> {
    let bytes = tag.as_bytes();
    if bytes.len() < 2 || bytes.len() > 5 {
        return None;
    }
    if !matches!(bytes[0], b'v' | b'V') {
        return None;
    }
    if !bytes[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    super::lyricsplus::parse_singer_tag(tag)
}

fn is_outer_bracket_wrapped(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'[' || bytes[bytes.len() - 1] != b']' {
        return false;
    }
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'[' {
            depth += 1;
        } else if b == b']' {
            depth = depth.saturating_sub(1);
            if depth == 0 && i + 1 < bytes.len() {
                return false;
            }
        }
    }
    depth == 0
}

fn parse_lrc_voice_and_bg_tags(raw: &str) -> (&str, Option<u8>, bool) {
    let mut rest = raw.trim();
    let mut singer: Option<u8> = None;
    let mut is_background = false;

    for _ in 0..2 {
        let mut peeled = false;

        if singer.is_none() {
            if let Some(after_open) = rest.strip_prefix('[') {
                if let Some(close) = after_open.find(']') {
                    let tag = &after_open[..close];
                    if let Some(slot) = parse_lrc_voice_tag(tag) {
                        singer = Some(slot);
                        rest = after_open[close + 1..].trim_start();
                        peeled = true;
                    }
                }
            } else if let Some(colon) = rest.find(':') {
                if colon <= 5 {
                    let tag = &rest[..colon];
                    if let Some(slot) = parse_lrc_voice_tag(tag) {
                        singer = Some(slot);
                        rest = rest[colon + 1..].trim_start();
                        peeled = true;
                    }
                }
            }
        }

        if peeled {
            continue;
        }

        if !is_background {
            if rest.len() >= 5
                && rest.is_char_boundary(4)
                && rest[..4].eq_ignore_ascii_case("[bg:")
                && is_outer_bracket_wrapped(rest)
            {
                is_background = true;
                rest = rest[4..rest.len() - 1].trim();
                peeled = true;
            } else if rest.len() >= 4
                && rest.is_char_boundary(3)
                && rest[..3].eq_ignore_ascii_case("bg:")
            {
                let after_bg = &rest[3..];
                if after_bg.starts_with(char::is_whitespace) || after_bg.starts_with('<') {
                    is_background = true;
                    rest = after_bg.trim_start();
                    peeled = true;
                }
            }
        }

        if !peeled {
            break;
        }
    }

    (rest, singer, is_background)
}

/// Upper bound on total expanded lyric bytes (`text` + word spans) produced by a single
/// `parse_lrc` call so crafted multi-timestamp lines cannot amplify a 512 KiB file into
/// hundreds of megabytes of cloned strings.
const MAX_EXPANDED_LRC_BYTES: usize = 2 * 1024 * 1024;

/// Parses `[mm:ss.xx]` (including multi-tag lines `[00:12.00][01:24.00]Text`, Enhanced LRC
/// word-timed `<mm:ss.xx>word` lines, explicit duet/backing tags `v1:`/`[v2]`/`[bg:...]`,
/// and standard `[offset:+/-ms]` shift tags) into sorted `LyricLine`s.
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    let mut total_copied_bytes: usize = 0;
    let mut offset_ms = 0.0_f64;
    for line in lrc.lines() {
        if out.len() >= MAX_PARSED_LYRIC_LINES || total_copied_bytes >= MAX_EXPANDED_LRC_BYTES {
            break;
        }
        let mut rest = line.trim();
        let mut timestamps = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..end];
            if let Some(t) = parse_lrc_timestamp(tag) {
                timestamps.push(t);
                rest = rest[end + 1..].trim_start();
            } else if timestamps.is_empty() {
                if let Some((k, v)) = tag.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("offset") {
                        if let Ok(ms) = v.trim().parse::<f64>() {
                            if ms.is_finite() {
                                offset_ms = ms.clamp(-60_000.0, 60_000.0);
                            }
                        }
                    }
                }
                rest = rest[end + 1..].trim_start();
            } else {
                break;
            }
        }
        let (body, singer, is_background) = parse_lrc_voice_and_bg_tags(rest);
        let (text, words) = parse_enhanced_lrc_words(body);
        if !timestamps.is_empty() && !text.is_empty() {
            let per_entry_bytes = text
                .len()
                .saturating_add(words.iter().map(|w| w.text.len()).sum::<usize>());
            for t in timestamps {
                if out.len() >= MAX_PARSED_LYRIC_LINES {
                    break;
                }
                if total_copied_bytes.saturating_add(per_entry_bytes) > MAX_EXPANDED_LRC_BYTES {
                    total_copied_bytes = MAX_EXPANDED_LRC_BYTES;
                    break;
                }
                total_copied_bytes = total_copied_bytes.saturating_add(per_entry_bytes);
                out.push(LyricLine {
                    time_secs: t,
                    end_secs: None,
                    text: text.clone(),
                    words: words.clone(),
                    is_background,
                    singer,
                });
            }
        }
    }
    if offset_ms.abs() > 0.1 {
        let shift_secs = offset_ms / 1000.0;
        for line in &mut out {
            line.time_secs = (line.time_secs - shift_secs).max(0.0);
            for w in &mut line.words {
                w.time_secs = (w.time_secs - shift_secs).max(0.0);
            }
        }
    }
    out.sort_by(|a, b| {
        a.time_secs
            .total_cmp(&b.time_secs)
            .then_with(|| a.is_background.cmp(&b.is_background))
    });
    out
}

/// Parses NetEase Cloud Music word-by-word YRC format:
/// `[line_start_ms,line_dur_ms](word_start_ms,word_dur_ms,0)word...`
pub fn parse_netease_yrc(yrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in yrc.lines() {
        if out.len() >= MAX_PARSED_LYRIC_LINES {
            break;
        }
        let line = raw_line.trim();
        if !line.starts_with('[') {
            continue;
        }
        let Some(end_bracket) = line.find(']') else {
            continue;
        };
        let header = &line[1..end_bracket];
        let Some((start_str, dur_str)) = header.split_once(',') else {
            continue;
        };
        let Ok(line_start_ms) = start_str.trim().parse::<u64>() else {
            continue;
        };
        let line_dur_ms = dur_str.trim().parse::<u64>().ok().filter(|&d| d > 0);
        let mut rest = &line[end_bracket + 1..];
        let mut words = Vec::new();
        let mut full_text = String::new();

        while let Some(open) = rest.find('(') {
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find(')') else {
                break;
            };
            let meta = &after_open[..close];
            let mut parts = meta.split(',');
            let w_start = parts.next().and_then(|v| v.trim().parse::<u64>().ok());
            let w_dur = parts.next().and_then(|v| v.trim().parse::<u64>().ok());
            let after_close = &after_open[close + 1..];
            let next_open = after_close.find('(').unwrap_or(after_close.len());
            let chunk = &after_close[..next_open];
            if let (Some(ws), Some(wd)) = (w_start, w_dur) {
                if !chunk.is_empty() && words.len() < MAX_WORDS_PER_LINE {
                    full_text.push_str(chunk);
                    words.push(LyricWord {
                        time_secs: ws as f64 / 1000.0,
                        duration_secs: (wd as f64 / 1000.0).clamp(0.05, MAX_WORD_DURATION_SECS),
                        text: chunk.to_string(),
                    });
                }
            }
            rest = &after_close[next_open..];
        }

        let trimmed = full_text.trim().to_string();
        if !trimmed.is_empty() {
            let time_secs = line_start_ms as f64 / 1000.0;
            let max_word_end = words
                .iter()
                .map(|w| w.time_secs + w.duration_secs)
                .filter(|&e| e.is_finite() && e > time_secs + 0.05)
                .reduce(f64::max);
            let cap = max_word_end.map_or(time_secs + MAX_LINE_DURATION_SECS, |mw| {
                mw.max(time_secs + MAX_LINE_DURATION_SECS)
            });
            let end_secs = line_dur_ms
                .map(|d| (line_start_ms.saturating_add(d) as f64 / 1000.0).min(cap))
                .or(max_word_end);
            out.push(LyricLine {
                time_secs,
                end_secs,
                text: trimmed,
                words,
                is_background: false,
                singer: None,
            });
        }
    }
    out.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    out
}

/// Result of filtering NetEase Cloud Music metadata credit lines (`作词`/`作曲`/`编曲`...)
/// and pure-instrumental placeholders (`纯音乐，请欣赏`) from parsed LRC/YRC lines.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NetEaseCleanOutcome {
    Lines(Vec<LyricLine>),
    Instrumental,
    Empty,
}

fn normalize_netease_placeholder_text(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn is_netease_instrumental_placeholder(text: &str) -> bool {
    let norm = normalize_netease_placeholder_text(text);
    matches!(
        norm.as_str(),
        "纯音乐"
            | "純音樂"
            | "纯音乐请欣赏"
            | "纯音乐请您欣赏"
            | "純音樂請欣賞"
            | "純音樂請您欣賞"
            | "此歌曲为没有填词的纯音乐请欣赏"
            | "此歌曲为没有填词的纯音乐请您欣赏"
            | "此歌曲為沒有填詞的純音樂請欣賞"
            | "此歌曲為沒有填詞的純音樂請您欣賞"
            | "纯音乐无歌词"
            | "純音樂無歌詞"
    )
}

pub(crate) fn is_netease_empty_placeholder(text: &str) -> bool {
    let norm = normalize_netease_placeholder_text(text);
    matches!(
        norm.as_str(),
        "暂无歌词" | "暫無歌詞" | "该歌曲暂无歌词" | "該歌曲暫無歌詞"
    )
}

/// Returns true if `raw_label` (without trailing colon) is a known studio/production credit role.
pub(crate) fn is_metadata_credit_label(raw_label: &str) -> bool {
    let label = raw_label.trim();
    if label.is_empty() || label.chars().count() > 32 {
        return false;
    }
    let lower = label.to_ascii_lowercase();
    matches!(
        label,
        "作词"
            | "作詞"
            | "作曲"
            | "编曲"
            | "編曲"
            | "制作人"
            | "製作人"
            | "混音"
            | "母带"
            | "母帶"
            | "和声"
            | "和聲"
            | "录音"
            | "錄音"
            | "监制"
            | "監製"
            | "出品"
            | "发行"
            | "發行"
            | "统筹"
            | "統籌"
            | "文案"
            | "吉他"
            | "贝斯"
            | "貝斯"
            | "弦乐"
            | "弦樂"
            | "键盘"
            | "鍵盤"
            | "演唱"
            | "词"
            | "詞"
            | "曲"
    ) || matches!(
        lower.as_str(),
        "lyricist"
            | "lyrics"
            | "lyrics by"
            | "composer"
            | "composed by"
            | "arranger"
            | "arranged by"
            | "producer"
            | "produced by"
            | "co-producer"
            | "executive producer"
            | "vocal producer"
            | "mixed by"
            | "mastered by"
            | "mixing"
            | "mastering"
            | "mixing engineer"
            | "mastering engineer"
            | "mix engineer"
            | "recording engineer"
            | "engineer"
            | "engineered by"
            | "assistant engineer"
            | "assistant engineered by"
            | "recorded by"
            | "recorded at"
            | "written by"
            | "music by"
            | "background vocals"
            | "backing vocals"
            | "vocals"
            | "photography and design by"
            | "photography by"
            | "art direction"
            | "art direction by"
            | "design by"
    )
}

pub(crate) fn is_metadata_credit_line(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || is_netease_empty_placeholder(trimmed) {
        return true;
    }
    // Credit lines follow `<Role> : <Name>` / `<Role>：<Name>` in NetEase/QQ/KPOE payloads.
    // Match the earliest ASCII `:` or full-width `：` so a later ASCII `:` in the value
    // (e.g. `作词：张三 (ig:abc)`) never shifts the label slice.
    let Some(idx) = trimmed.find([':', '\u{FF1A}']) else {
        return false;
    };
    let label = trimmed[..idx].trim();
    if !is_metadata_credit_label(label) {
        return false;
    }
    let sep_len = if trimmed[idx..].starts_with('\u{FF1A}') {
        '\u{FF1A}'.len_utf8()
    } else {
        1
    };
    let rhs = trimmed[idx + sep_len..].trim();
    if rhs.is_empty()
        || rhs.chars().count() > 96
        || rhs.ends_with(['!', '?', '\u{FF01}', '\u{FF1F}'])
    {
        return false;
    }
    let has_cjk_or_spaced_colon =
        trimmed[idx..].starts_with('\u{FF1A}') || trimmed[..idx].ends_with(char::is_whitespace);
    let bare_ambiguous = matches!(
        label.to_ascii_lowercase().as_str(),
        "lyrics" | "vocals" | "art direction"
    );
    !(bare_ambiguous && !has_cjk_or_spaced_colon && rhs.split_whitespace().count() > 4)
}

/// Stricter variant of `is_metadata_credit_label` for `metadata.agents.<id>.name`:
/// excludes generic vocal track names (`"vocals"`, `"background vocals"`, `"backing vocals"`,
/// `"lyrics"`) so an Apple/TTML track naming its singer agent `"Vocals"` is never mistaken
/// for a split-colon studio credit role.
pub(crate) fn is_agent_credit_role(raw_label: &str) -> bool {
    let trimmed = raw_label.trim();
    !matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "vocals" | "background vocals" | "backing vocals" | "lyrics"
    ) && is_metadata_credit_label(trimmed)
}

/// Strips contiguous leading/trailing production credit items and empty/placeholder rows.
pub(crate) fn strip_boundary_credits_by<T>(items: Vec<T>, text_of: impl Fn(&T) -> &str) -> Vec<T> {
    const MAX_LEADING_CREDITS: usize = 18;
    const MAX_TRAILING_CREDITS: usize = 8;

    let mut start = 0usize;
    while start < items.len()
        && start < MAX_LEADING_CREDITS
        && is_metadata_credit_line(text_of(&items[start]))
    {
        start += 1;
    }
    let mut end = items.len();
    let mut stripped_tail = 0usize;
    while end > start
        && stripped_tail < MAX_TRAILING_CREDITS
        && is_metadata_credit_line(text_of(&items[end - 1]))
    {
        end -= 1;
        stripped_tail += 1;
    }

    items
        .into_iter()
        .skip(start)
        .take(end - start)
        .filter(|item| {
            let txt = text_of(item);
            !txt.trim().is_empty() && !is_netease_empty_placeholder(txt)
        })
        .collect()
}

/// Strips contiguous leading/trailing production credit lines (e.g. `作词 : ...`,
/// `Mixed by : ...`) and removes empty/no-lyrics placeholder rows.
pub(crate) fn strip_boundary_credits(lines: Vec<LyricLine>) -> Vec<LyricLine> {
    strip_boundary_credits_by(lines, |l| l.text.as_str())
}

/// Strips contiguous leading and trailing NetEase production credit lines (e.g. `作词 : ...`,
/// `作曲 : ...`, `编曲 : ...`) and detects pure-instrumental placeholder tracks.
pub(crate) fn clean_netease_lines(lines: Vec<LyricLine>) -> NetEaseCleanOutcome {
    let meaningful = strip_boundary_credits(lines);
    if meaningful.is_empty() {
        return NetEaseCleanOutcome::Empty;
    }
    if meaningful
        .iter()
        .all(|l| is_netease_instrumental_placeholder(&l.text))
    {
        return NetEaseCleanOutcome::Instrumental;
    }
    let filtered: Vec<LyricLine> = meaningful
        .into_iter()
        .filter(|l| !is_netease_instrumental_placeholder(&l.text))
        .collect();
    if filtered.is_empty() {
        NetEaseCleanOutcome::Empty
    } else {
        NetEaseCleanOutcome::Lines(filtered)
    }
}

/// Decodes a YAML scalar value (double-quoted with standard escapes including `\uXXXX` /
/// `\UXXXXXXXX`, single-quoted with `''` escaping, or unquoted plain scalar).
/// Operates strictly on Unicode `char` iterators so multibyte UTF-8 (Vietnamese, CJK, emoji)
/// is never split across byte boundaries.
fn decode_yaml_scalar(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty() || s == "~" || s.eq_ignore_ascii_case("null") {
        return Ok(String::new());
    }
    if let Some(after_open) = s.strip_prefix('"') {
        let mut out = String::with_capacity(after_open.len());
        let mut chars = after_open.chars();
        let mut closed = false;
        while let Some(c) = chars.next() {
            if c == '"' {
                closed = true;
                break;
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let Some(esc) = chars.next() else {
                return Err("Unterminated escape in YAML double-quoted string".to_string());
            };
            match esc {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '0' => out.push('\0'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000C}'),
                ' ' => out.push(' '),
                'x' | 'u' | 'U' => {
                    let count = match esc {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut hex = String::with_capacity(count);
                    for _ in 0..count {
                        let Some(h) = chars.next() else {
                            return Err("Truncated Unicode escape in YAML string".to_string());
                        };
                        hex.push(h);
                    }
                    let cp = u32::from_str_radix(&hex, 16)
                        .map_err(|_| "Invalid hex escape in YAML string".to_string())?;
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                    } else {
                        out.push('\u{FFFD}');
                    }
                }
                other => out.push(other),
            }
        }
        if !closed {
            return Err("Unterminated YAML double-quoted string".to_string());
        }
        return Ok(out);
    }

    if let Some(after_open) = s.strip_prefix('\'') {
        let mut out = String::with_capacity(after_open.len());
        let mut chars = after_open.chars().peekable();
        let mut closed = false;
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    closed = true;
                    break;
                }
            } else {
                out.push(c);
            }
        }
        if !closed {
            return Err("Unterminated YAML single-quoted string".to_string());
        }
        return Ok(out);
    }

    // Plain unquoted scalar: strip `# comment` at start of value or when preceded by whitespace.
    let mut prev_ws = true;
    let mut end_idx = s.len();
    for (idx, ch) in s.char_indices() {
        if ch == '#' && prev_ws {
            end_idx = idx;
            break;
        }
        prev_ws = ch.is_whitespace();
    }
    Ok(s[..end_idx].trim_end().to_string())
}

fn split_yaml_kv(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b':' {
            let next = bytes.get(i + 1).copied();
            if next.is_none() || next.is_some_and(|c| c == b' ' || c == b'\t') {
                let key = text[..i].trim();
                let val = text[i + 1..].trim_start();
                return Some((key, val));
            }
        }
    }
    None
}

fn parse_yaml_u64(raw: &str) -> Option<u64> {
    let cleaned = decode_yaml_scalar(raw).ok()?;
    let trimmed = cleaned.trim();
    if let Ok(v) = trimmed.parse::<u64>() {
        return Some(v);
    }
    let f = trimmed.parse::<f64>().ok()?;
    if f.is_finite() && f >= 0.0 && f <= (u64::MAX as f64) {
        Some(f.round() as u64)
    } else {
        None
    }
}

fn parse_yaml_bool(raw: &str) -> Option<bool> {
    let cleaned = decode_yaml_scalar(raw).ok()?;
    match cleaned.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[derive(Default)]
struct RawLfWord {
    text: String,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
}

#[derive(Default)]
struct RawLfLine {
    text: Option<String>,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    words: Vec<RawLfWord>,
}

fn finalize_lf_line(raw: RawLfLine) -> Option<LyricLine> {
    let mut words: Vec<LyricWord> = Vec::with_capacity(raw.words.len());
    let mut raw_starts: Vec<(usize, u64, Option<u64>)> = Vec::with_capacity(raw.words.len());

    for w in raw.words {
        if w.text.is_empty() {
            continue;
        }
        if let Some(ws) = w.start_ms {
            let idx = words.len();
            raw_starts.push((idx, ws, w.end_ms));
            words.push(LyricWord {
                time_secs: ws as f64 / 1000.0,
                duration_secs: 0.35,
                text: w.text,
            });
        }
    }

    for pos in 0..raw_starts.len() {
        let (idx, ws, we) = raw_starts[pos];
        let next_start = raw_starts.get(pos + 1).map(|&(_, ns, _)| ns);
        let dur_ms = we
            .filter(|&e| e > ws)
            .map(|e| e - ws)
            .or_else(|| next_start.filter(|&ns| ns > ws).map(|ns| ns - ws))
            .unwrap_or(350);
        words[idx].duration_secs = (dur_ms as f64 / 1000.0).clamp(0.04, MAX_WORD_DURATION_SECS);
    }

    // Trim leading/trailing empty space on boundary words safely (never splits UTF-8).
    while let Some(first) = words.first_mut() {
        let trimmed = first.text.trim_start();
        if trimmed.is_empty() {
            words.remove(0);
        } else {
            if trimmed.len() != first.text.len() {
                first.text = trimmed.to_string();
            }
            break;
        }
    }
    while let Some(last) = words.last_mut() {
        let trimmed = last.text.trim_end();
        if trimmed.is_empty() {
            words.pop();
        } else {
            if trimmed.len() != last.text.len() {
                last.text = trimmed.to_string();
            }
            break;
        }
    }

    let reconstructed: String = words.iter().map(|w| w.text.as_str()).collect();
    let text = raw
        .text
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| reconstructed.trim().to_string());
    if text.is_empty() {
        return None;
    }

    let start_ms = raw
        .start_ms
        .or_else(|| raw_starts.first().map(|&(_, ws, _)| ws))?;
    let time_secs = start_ms as f64 / 1000.0;
    let max_word_end = words
        .iter()
        .map(|w| w.time_secs + w.duration_secs)
        .filter(|&e| e.is_finite() && e > time_secs + 0.05)
        .reduce(f64::max);
    let end_secs = raw
        .end_ms
        .filter(|&e| e > start_ms)
        .map(|e| {
            let cap = max_word_end.map_or(time_secs + MAX_LINE_DURATION_SECS, |mw| {
                mw.max(time_secs + MAX_LINE_DURATION_SECS)
            });
            (e as f64 / 1000.0).min(cap)
        })
        .or(max_word_end);

    Some(LyricLine {
        time_secs,
        end_secs,
        text,
        words,
        is_background: false,
        singer: None,
    })
}

/// Detects whether timed word segments represent sub-word syllable splitting (e.g. `"every"` + `"thing "`)
/// or standard word-level sync.
pub(crate) fn detect_word_precision(lines: &[LyricLine]) -> SyncPrecision {
    let mut has_words = false;
    let mut syllable_joins = 0usize;
    for line in lines {
        if line.words.is_empty() {
            continue;
        }
        has_words = true;
        for pair in line.words.windows(2) {
            let a = pair[0].text.as_str();
            let b = pair[1].text.as_str();
            let a_end = a.chars().last();
            let b_start = b.chars().next();
            if let (Some(ac), Some(bc)) = (a_end, b_start) {
                if ac.is_alphabetic() && bc.is_alphabetic() && ac.is_ascii() && bc.is_ascii() {
                    syllable_joins += 1;
                }
            }
        }
    }
    if !has_words {
        SyncPrecision::Line
    } else if syllable_joins >= 2 {
        SyncPrecision::Syllable
    } else {
        SyncPrecision::Word
    }
}

/// Parses LRCLIB's YAML-based `lyricsfile` format without any external YAML crate.
///
/// Enforces hard memory/CPU bounds:
/// - Input size `<= 512 KiB` (`MAX_LYRICS_BYTES`)
/// - Line count `<= 5,000` (`MAX_LYRICSFILE_LINES`)
/// - Safe scalar unquoting/escaping for UTF-8 (Vietnamese diacritics, CJK, emoji)
pub fn parse_lyricsfile(input: &str) -> Result<ParsedLyricsFile, String> {
    if input.len() > MAX_LYRICS_BYTES {
        return Err("Lyricsfile exceeded maximum allowed size (512 KiB)".to_string());
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Root,
        Metadata,
        Lines,
    }

    let mut section = Section::Root;
    let mut instrumental = false;
    let mut lines_out: Vec<LyricLine> = Vec::new();
    let mut cur_line: Option<RawLfLine> = None;
    let mut cur_word: Option<RawLfWord> = None;
    let mut line_item_indent: Option<usize> = None;
    let mut word_item_indent: Option<usize> = None;
    let mut in_words = false;
    let mut saw_lines_key = false;

    let flush_word = |cur_word: &mut Option<RawLfWord>, cur_line: &mut Option<RawLfLine>| {
        if let (Some(w), Some(l)) = (cur_word.take(), cur_line.as_mut()) {
            if l.words.len() < MAX_WORDS_PER_LINE {
                l.words.push(w);
            }
        }
    };
    let flush_line = |cur_word: &mut Option<RawLfWord>,
                      cur_line: &mut Option<RawLfLine>,
                      out: &mut Vec<LyricLine>| {
        flush_word(cur_word, cur_line);
        if let Some(raw) = cur_line.take() {
            if out.len() < MAX_PARSED_LYRIC_LINES {
                if let Some(built) = finalize_lf_line(raw) {
                    out.push(built);
                }
            }
        }
    };

    for (line_idx, raw_line) in input.lines().enumerate() {
        if line_idx >= MAX_LYRICSFILE_LINES {
            return Err("Lyricsfile exceeded maximum allowed line count (5,000)".to_string());
        }
        let no_cr = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = no_cr.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..." {
            continue;
        }
        let indent = no_cr.bytes().take_while(|&b| b == b' ').count();

        // Top-level mapping keys at indent 0 (non-list items).
        if indent == 0 && !trimmed.starts_with("- ") && trimmed != "-" {
            flush_line(&mut cur_word, &mut cur_line, &mut lines_out);
            in_words = false;
            line_item_indent = None;
            word_item_indent = None;
            if let Some((k, v)) = split_yaml_kv(trimmed) {
                match k {
                    "metadata" => section = Section::Metadata,
                    "lines" => {
                        section = Section::Lines;
                        saw_lines_key = true;
                        if v.trim() == "[]" {
                            section = Section::Root;
                        }
                    }
                    _ => section = Section::Root,
                }
                continue;
            }
            return Err("Malformed top-level line in lyricsfile".to_string());
        }

        match section {
            Section::Root => {}
            Section::Metadata => {
                if let Some((k, v)) = split_yaml_kv(trimmed) {
                    if k == "instrumental" {
                        if let Some(flag) = parse_yaml_bool(v) {
                            instrumental = flag;
                        }
                    }
                }
            }
            Section::Lines => {
                let is_seq_item = trimmed.starts_with("- ") || trimmed == "-";
                if is_seq_item {
                    let after_dash = trimmed.strip_prefix("- ").unwrap_or("").trim();
                    let is_line_dash = match (line_item_indent, in_words, word_item_indent) {
                        (None, _, _) => true,
                        (Some(li), _, _) if indent <= li => true,
                        (Some(_), true, None) => false,
                        (Some(_), true, Some(wi)) if indent >= wi => false,
                        _ => false,
                    };

                    if is_line_dash {
                        flush_line(&mut cur_word, &mut cur_line, &mut lines_out);
                        line_item_indent = Some(indent);
                        in_words = false;
                        word_item_indent = None;
                        let mut new_line = RawLfLine::default();
                        if let Some((k, v)) = split_yaml_kv(after_dash) {
                            apply_lf_line_kv(&mut new_line, k, v, &mut in_words)?;
                        }
                        cur_line = Some(new_line);
                    } else if in_words {
                        flush_word(&mut cur_word, &mut cur_line);
                        word_item_indent = Some(indent);
                        let mut new_word = RawLfWord::default();
                        if let Some((k, v)) = split_yaml_kv(after_dash) {
                            apply_lf_word_kv(&mut new_word, k, v)?;
                        }
                        cur_word = Some(new_word);
                    }
                    continue;
                }

                // Non-dash key/value inside either the active word or active line.
                let Some((k, v)) = split_yaml_kv(trimmed) else {
                    continue;
                };
                let belongs_to_word = in_words
                    && cur_word.is_some()
                    && word_item_indent.is_some_and(|wi| indent > wi);
                if belongs_to_word {
                    if let Some(ref mut w) = cur_word {
                        apply_lf_word_kv(w, k, v)?;
                    }
                } else {
                    flush_word(&mut cur_word, &mut cur_line);
                    if k != "words" {
                        in_words = false;
                        word_item_indent = None;
                    }
                    if let Some(ref mut l) = cur_line {
                        apply_lf_line_kv(l, k, v, &mut in_words)?;
                    }
                }
            }
        }
    }

    flush_line(&mut cur_word, &mut cur_line, &mut lines_out);
    if !saw_lines_key && !instrumental {
        return Err("Lyricsfile missing lines section".to_string());
    }

    lines_out.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    let precision = detect_word_precision(&lines_out);
    Ok(ParsedLyricsFile {
        lines: lines_out,
        instrumental,
        precision,
    })
}

fn apply_lf_line_kv(
    line: &mut RawLfLine,
    key: &str,
    val: &str,
    in_words: &mut bool,
) -> Result<(), String> {
    match key {
        "text" => {
            line.text = Some(decode_yaml_scalar(val)?);
        }
        "start_ms" => {
            line.start_ms = parse_yaml_u64(val);
        }
        "end_ms" => {
            line.end_ms = parse_yaml_u64(val);
        }
        "words" => {
            *in_words = val.trim() != "[]";
        }
        _ => {}
    }
    Ok(())
}

fn apply_lf_word_kv(word: &mut RawLfWord, key: &str, val: &str) -> Result<(), String> {
    match key {
        "text" => {
            word.text = decode_yaml_scalar(val)?;
        }
        "start_ms" => {
            word.start_ms = parse_yaml_u64(val);
        }
        "end_ms" => {
            word.end_ms = parse_yaml_u64(val);
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_lrc_supports_multiple_timestamps_and_ignores_metadata() {
        let sample = "[ar:Artist]\n[00:10.50]First line\n[ti:Title][00:25.00][01:05.25]Chorus\n[01:02:03.50]Long track\n";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 4);
        assert!((lines[0].time_secs - 10.5).abs() < 0.01);
        assert_eq!(lines[0].text, "First line");
        assert!((lines[1].time_secs - 25.0).abs() < 0.01);
        assert_eq!(lines[2].text, "Chorus");
        assert!((lines[2].time_secs - 65.25).abs() < 0.01);
        assert!((lines[3].time_secs - 3723.5).abs() < 0.01);
    }

    #[test]
    fn parse_lrc_supports_enhanced_word_timed_karaoke_and_offset() {
        let sample = "[offset:+500]\n[00:10.00]<00:10.00>Hi <00:10.50>there\n";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 1);
        assert!((lines[0].time_secs - 9.5).abs() < 0.01);
        assert_eq!(lines[0].words.len(), 2);
        assert!((lines[0].words[0].time_secs - 9.5).abs() < 0.01);
        assert!((lines[0].words[1].time_secs - 10.0).abs() < 0.01);

        // Hostile huge timestamps must never overflow to INFINITY or produce NaN durations.
        let hostile = "[00:10.00]<1e306:00:00>Boom <1e306:00:01>test\n[1e306:00:00]Ignored\n";
        let safe = parse_lrc(hostile);
        assert_eq!(safe.len(), 1);
        assert!(safe[0].time_secs.is_finite());
        assert!(safe[0].words.is_empty());
    }

    #[test]
    fn parse_netease_yrc_extracts_word_by_word_timing_and_end_secs() {
        let sample = "[12000,3200](12000,500,0)Hello (12500,700,0)world\n";
        let lines = parse_netease_yrc(sample);
        assert_eq!(lines.len(), 1);
        assert!((lines[0].time_secs - 12.0).abs() < 0.01);
        assert!((lines[0].end_secs.unwrap() - 15.2).abs() < 0.01);
        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(lines[0].words.len(), 2);
    }

    #[test]
    fn parse_lyricsfile_handles_yaml_escapes_vietnamese_cjk_emoji_and_syllables() {
        let yaml = r#"version: "1.0"
metadata:
  title: "Lạc Trôi"
  artist: "Sơn Tùng M-TP"
  duration_ms: 233000
  instrumental: false
lines:
- text: "Người theo \"hương hoa\" mây mù giăng lối 🌸"
  start_ms: 6047
  end_ms: 10344
  words:
  - text: "Người "
    start_ms: 6047
    end_ms: 7000
  - text: 'theo ''hương'' '
    start_ms: 7000
    end_ms: 8200
  - text: "\u591c\u306b\u99c6\u3051\u308b 🌸"
    start_ms: 8200
    end_ms: 10344
- text: "To go over everything"
  start_ms: 17781
  end_ms: 22595
  words:
  - text: "To "
    start_ms: 17781
    end_ms: 18060
  - text: every
    start_ms: 20868
    end_ms: 21412
  - text: "thing "
    start_ms: 21412
    end_ms: 22595
- text: "Again"
  start_ms: 23000
  end_ms: 24000
  words:
  - text: a
    start_ms: 23000
    end_ms: 23400
  - text: gain
    start_ms: 23400
    end_ms: 24000
"#;
        let parsed = parse_lyricsfile(yaml).expect("parse valid lyricsfile");
        assert!(!parsed.instrumental);
        assert_eq!(parsed.precision, SyncPrecision::Syllable);
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(
            parsed.lines[0].text,
            "Người theo \"hương hoa\" mây mù giăng lối 🌸"
        );
        assert_eq!(parsed.lines[0].words.len(), 3);
        assert_eq!(parsed.lines[0].words[1].text, "theo 'hương' ");
        assert_eq!(parsed.lines[0].words[2].text, "夜に駆ける 🌸");
        assert!((parsed.lines[0].end_secs.unwrap() - 10.344).abs() < 0.001);
        assert_eq!(parsed.lines[1].words[1].text, "every");
        assert_eq!(parsed.lines[1].words[2].text, "thing");
    }

    #[test]
    fn parse_lyricsfile_enforces_size_and_line_limits() {
        let too_big = "a".repeat(MAX_LYRICS_BYTES + 1);
        assert!(parse_lyricsfile(&too_big).is_err());

        let mut too_many_lines = String::from("version: \"1.0\"\nlines:\n");
        for _ in 0..MAX_LYRICSFILE_LINES {
            too_many_lines.push_str("# pad\n");
        }
        assert!(parse_lyricsfile(&too_many_lines).is_err());
    }

    #[test]
    fn parse_lrc_parses_duet_voice_and_background_tags() {
        let sample = "\
[offset:+500]
[00:10.00]v1: First singer
[00:11.00]v2: Second singer
[00:12.00]v1000: Both together
[00:13.00][v1] Bracket primary
[00:14.00][v2] Bracket opposite
[00:15.00][v1000] Bracket both
[00:16.00][bg:Ooh yeah]
[00:17.00]bg: Soft echo
[00:18.00]v2:[bg:Layered duet bg]
[00:19.00][bg:v2: Wrapped duet bg]
[00:20.00][v2] [bg:Bracket duet bg]
[00:21.00][bg:<00:21.00>Ooh <00:21.50>yeah]
[00:22.00]bg:<00:22.00>Ah <00:22.40>ha
";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 13);

        assert_eq!(lines[0].text, "First singer");
        assert_eq!(lines[0].singer, Some(1));
        assert!(!lines[0].is_background);
        assert!((lines[0].time_secs - 9.5).abs() < 1e-6);

        assert_eq!(lines[1].text, "Second singer");
        assert_eq!(lines[1].singer, Some(2));
        assert!(!lines[1].is_background);

        assert_eq!(lines[2].text, "Both together");
        assert_eq!(lines[2].singer, Some(3));

        assert_eq!(lines[3].text, "Bracket primary");
        assert_eq!(lines[3].singer, Some(1));

        assert_eq!(lines[4].text, "Bracket opposite");
        assert_eq!(lines[4].singer, Some(2));

        assert_eq!(lines[5].text, "Bracket both");
        assert_eq!(lines[5].singer, Some(3));

        assert_eq!(lines[6].text, "Ooh yeah");
        assert!(lines[6].is_background);
        assert_eq!(lines[6].singer, None);

        assert_eq!(lines[7].text, "Soft echo");
        assert!(lines[7].is_background);

        assert_eq!(lines[8].text, "Layered duet bg");
        assert_eq!(lines[8].singer, Some(2));
        assert!(lines[8].is_background);

        assert_eq!(lines[9].text, "Wrapped duet bg");
        assert_eq!(lines[9].singer, Some(2));
        assert!(lines[9].is_background);

        assert_eq!(lines[10].text, "Bracket duet bg");
        assert_eq!(lines[10].singer, Some(2));
        assert!(lines[10].is_background);

        assert_eq!(lines[11].text, "Ooh yeah");
        assert!(lines[11].is_background);
        assert_eq!(lines[11].words.len(), 2);
        assert!((lines[11].words[0].time_secs - 20.5).abs() < 1e-6);
        assert!((lines[11].words[1].time_secs - 21.0).abs() < 1e-6);

        assert_eq!(lines[12].text, "Ah ha");
        assert!(lines[12].is_background);
        assert_eq!(lines[12].words.len(), 2);
        assert!((lines[12].words[0].time_secs - 21.5).abs() < 1e-6);
    }

    #[test]
    fn parse_lrc_rejects_false_positive_voice_and_bg_tags() {
        let sample = "\
[00:10.00]Me: hello
[00:11.00]12:00 midnight
[00:12.00]v12345: nope
[00:13.00](regular parens)
[00:14.00]bg:nospace
[00:15.00][bg:first] and [bg:second]
";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 6);
        let expected = [
            "Me: hello",
            "12:00 midnight",
            "v12345: nope",
            "(regular parens)",
            "bg:nospace",
            "[bg:first] and [bg:second]",
        ];
        for (line, want) in lines.iter().zip(expected) {
            assert_eq!(line.text, want);
            assert_eq!(line.singer, None);
            assert!(!line.is_background);
        }
    }

    #[test]
    fn parse_lrc_sorts_lead_before_background_at_equal_timestamp() {
        let sample = "\
[00:10.00][bg:Echo]
[00:10.00]Lead line
";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Lead line");
        assert!(!lines[0].is_background);
        assert_eq!(lines[1].text, "Echo");
        assert!(lines[1].is_background);
    }

    #[test]
    fn clean_netease_lines_strips_leading_and_trailing_credits_and_detects_instrumental() {
        let lrc = "\
[00:00.00] 作词 : Nguyen Thanh Tung
[00:01.00] 作曲 : Nguyen Thanh Tung
[00:01.50] 編曲 : Triple D
[00:27.45]Người theo hương hoa mây mù giăng lối
[00:30.85]Làn sương khói phôi phai đưa bước ai xa rồi
[03:45.00] 混音 : Studio Engineer
";
        let parsed = parse_lrc(lrc);
        match clean_netease_lines(parsed) {
            NetEaseCleanOutcome::Lines(lines) => {
                assert_eq!(lines.len(), 2);
                assert_eq!(lines[0].text, "Người theo hương hoa mây mù giăng lối");
                assert_eq!(lines[1].text, "Làn sương khói phôi phai đưa bước ai xa rồi");
            }
            other => panic!("expected cleaned lines, got {other:?}"),
        }

        let inst = parse_lrc("[99:00.00]此歌曲为没有填词的纯音乐，请您欣赏\n");
        assert_eq!(clean_netease_lines(inst), NetEaseCleanOutcome::Instrumental);

        let fullwidth_with_ascii =
            parse_lrc("[00:00.00]作词：张三 (ig:abc)\n[00:15.00]Real lyric line\n");
        match clean_netease_lines(fullwidth_with_ascii) {
            NetEaseCleanOutcome::Lines(lines) => {
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].text, "Real lyric line");
            }
            other => panic!("expected cleaned line, got {other:?}"),
        }

        let no_lyrics = parse_lrc("[00:00.00]暂无歌词\n");
        assert_eq!(clean_netease_lines(no_lyrics), NetEaseCleanOutcome::Empty);

        // Sung lines that merely contain placeholder wording must NOT be deleted.
        let sung_with_phrase =
            parse_lrc("[00:10.00]我们的故事没有填词\n[00:15.00]下一句歌词\n[00:20.00]最后一句\n");
        match clean_netease_lines(sung_with_phrase) {
            NetEaseCleanOutcome::Lines(lines) => {
                assert_eq!(lines.len(), 3);
                assert_eq!(lines[0].text, "我们的故事没有填词");
            }
            other => panic!("expected sung lines preserved, got {other:?}"),
        }

        let credits_only = parse_lrc("[00:00.00] 作词 : A\n[00:01.00] 作曲 : B\n");
        assert_eq!(
            clean_netease_lines(credits_only),
            NetEaseCleanOutcome::Empty
        );

        // Sung boundary lines starting with an ambiguous role label stay intact.
        let sung_role_prefix = parse_lrc(
            "[00:10.00]Art direction: moving through the neon shadows tonight\n[00:15.00]Next sung line\n",
        );
        match clean_netease_lines(sung_role_prefix) {
            NetEaseCleanOutcome::Lines(lines) => {
                assert_eq!(lines.len(), 2);
                assert_eq!(
                    lines[0].text,
                    "Art direction: moving through the neon shadows tonight"
                );
            }
            other => panic!("expected sung role-prefixed lines preserved, got {other:?}"),
        }
    }

    #[test]
    fn parsers_clamp_malformed_excessive_word_and_line_durations() {
        let yrc = "[10000,90000](10000,60000,0)Held (25000,500,0)note\n";
        let yrc_lines = parse_netease_yrc(yrc);
        assert_eq!(yrc_lines.len(), 1);
        assert!((yrc_lines[0].words[0].duration_secs - MAX_WORD_DURATION_SECS).abs() < 1e-6);
        assert!(
            (yrc_lines[0].end_secs.unwrap() - (10.0 + MAX_LINE_DURATION_SECS)).abs() < 1e-6,
            "absurd 90s YRC line duration must be clamped to MAX_LINE_DURATION_SECS"
        );

        // Valid long YRC line with 3 × 10s words spanning 10..40s retains full 40s word extent
        let long_yrc = "[10000,30000](10000,10000,0)One (20000,10000,0)Two (30000,10000,0)Three\n";
        let long_yrc_lines = parse_netease_yrc(long_yrc);
        assert!((long_yrc_lines[0].end_secs.unwrap() - 40.0).abs() < 1e-6);

        let lf = "\
lines:
- text: \"Held line\"
  start_ms: 10000
  end_ms: 100000
  words:
  - text: \"Held\"
    start_ms: 10000
    end_ms: 50000
";
        let parsed = parse_lyricsfile(lf).expect("lyricsfile parses");
        assert_eq!(parsed.lines.len(), 1);
        assert!((parsed.lines[0].words[0].duration_secs - MAX_WORD_DURATION_SECS).abs() < 1e-6);
        assert!((parsed.lines[0].end_secs.unwrap() - (10.0 + MAX_LINE_DURATION_SECS)).abs() < 1e-6);

        // Overlapping lyricsfile words where an earlier word extends past the last word preserve max word end
        let overlap_lf = "\
lines:
- text: \"One Two Three\"
  start_ms: 10000
  end_ms: 60000
  words:
  - text: \"One \"
    start_ms: 10000
    end_ms: 11000
  - text: \"Two \"
    start_ms: 34000
    end_ms: 46000
  - text: \"Three\"
    start_ms: 35000
    end_ms: 36000
";
        let overlap = parse_lyricsfile(overlap_lf).expect("overlapping lyricsfile parses");
        assert!((overlap.lines[0].end_secs.unwrap() - 46.0).abs() < 1e-6);
    }
}
