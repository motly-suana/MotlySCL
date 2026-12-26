// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! SoundCloud text sanitization, edition/version flag detection, bracket-aware credit
//! extraction, safe channel-suffix stripping, and stylized/multi-artist credit splitting.

use crate::artist_names::parse_artist_segments_for_matching;

pub(crate) const VER_REMIX: u16 = 1 << 0;
pub(crate) const VER_LIVE: u16 = 1 << 1;
pub(crate) const VER_ACOUSTIC: u16 = 1 << 2;
pub(crate) const VER_SPED_UP: u16 = 1 << 3;
pub(crate) const VER_SLOWED: u16 = 1 << 4;
pub(crate) const VER_INSTRUMENTAL: u16 = 1 << 5;
pub(crate) const VER_COVER: u16 = 1 << 6;

pub(crate) const PRIMARY_SEPARATORS: &[&str] = &[
    " - ",
    " \u{2013} ",
    " \u{2014} ",
    " // ",
    " / ",
    " \u{00B7} ",
    " \u{2022} ",
    " ~ ",
];

const FEAT_PREFIXES: &[&str] = &["featuring ", "feat. ", "feat ", "ft. ", "ft ", "with "];

const NOISE_PIPE_PHRASES: &[&str] = &[
    "official",
    "official audio",
    "official video",
    "official music video",
    "official mv",
    "official m/v",
    "official lyric",
    "official lyrics",
    "official lyric video",
    "official lyrics video",
    "official visualizer",
    "music video",
    "lyric video",
    "lyrics video",
    "lyrics",
    "lyric",
    "visualizer",
    "audio",
    "audio only",
    "full",
    "full audio",
    "full hd",
    "mv",
    "m/v",
    "hd",
    "hq",
    "4k",
    "vietsub",
];

const NOISE_PIPE_TOKENS: &[&str] = &[
    "official",
    "music",
    "video",
    "mv",
    "m/v",
    "audio",
    "lyric",
    "lyrics",
    "hd",
    "hq",
    "4k",
    "full",
    "vietsub",
    "visualizer",
];

const NON_ARTIST_BRACKET_PREFIXES: &[&str] = &[
    "prod.",
    "prod:",
    "prod ",
    "produced by",
    "beat ",
    "beat:",
    "dir.",
    "directed by",
    "mix ",
    "mixed by",
    "master ",
    "mastered by",
    "remaster",
    "official ",
    "deluxe ",
    "ig:",
    "ig :",
    "instagram:",
    "fb:",
    "tiktok:",
    "@",
    "http",
    "from ",
    "ost ",
    "part ",
    "pt.",
    "pt ",
    "ver.",
    "ver ",
    "version ",
    "vol.",
    "vol ",
    "ep.",
    "ep ",
    "episode ",
];

const NON_ARTIST_BRACKET_EXACT: &[&str] = &[
    "explicit",
    "clean",
    "radio edit",
    "edit",
    "original",
    "original mix",
    "extended",
    "extended mix",
    "extended version",
    "short ver",
    "short version",
    "full ver",
    "full version",
    "tv size",
    "movie ost",
    "anime ost",
    "op",
    "ed",
    "demo",
    "bonus track",
    "remaster",
    "remastered",
    "deluxe",
    "deluxe edition",
    "special edition",
    "anniversary edition",
    "intro",
    "outro",
    "interlude",
    "skit",
    "teaser",
    "snippet",
    "preview",
    "unreleased",
    "leaked",
    "bass boosted",
    "8d",
    "8d audio",
    "ost",
    "single",
    "album",
    "ep",
    "japanese ver",
    "japanese version",
    "english ver",
    "english version",
    "korean ver",
    "korean version",
    "vietnamese ver",
    "vietnamese version",
    "chinese ver",
    "chinese version",
    "sped up",
    "slowed",
    "reverb",
    "nightcore",
];

const SEGMENT_TRUNCATE_MARKERS: &[&str] = &[
    " ig :",
    " ig:",
    " instagram:",
    " instagram :",
    " fb:",
    " fb :",
    " tiktok:",
    " tiktok :",
    " prod.",
    " prod by ",
    " feat.",
    " feat ",
    " ft.",
    " ft ",
    " featuring ",
    " official audio",
    " official music video",
    " official video",
    " official mv",
    " official m/v",
    " official lyric",
    " lyrics video",
    " lyric video",
    " visualizer",
    " full hd",
    " full audio",
    " vietsub",
    " free dl",
    " free download",
];

const CHANNEL_SUFFIXES: &[&str] = &[
    " - topic",
    " \u{2013} topic",
    " official channel",
    " official music",
    " official audio",
    " official",
    " vevo",
];

pub(crate) struct BracketExtraction {
    pub stripped: String,
    pub bracket_artists: Vec<String>,
    pub feat_artists: Vec<String>,
}

/// Returns `true` when one side is speed-altered (`Sped Up` / `Slowed`) and the other is not,
/// which causes linear progressive karaoke drift regardless of total duration.
pub(crate) fn is_tempo_version_mismatch(target_ver: u16, cand_ver: u16) -> bool {
    ((target_ver ^ cand_ver) & (VER_SPED_UP | VER_SLOWED)) != 0
}

pub(crate) fn push_unique_str(vec: &mut Vec<String>, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() && !vec.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
        vec.push(trimmed.to_string());
    }
}

/// Matches `phrase` (already lowercase ASCII) strictly on alphanumeric word boundaries so
/// substrings like `"alive"`, `"discover"`, or `"backflip"` never false-trigger `"live"`,
/// `"cover"`, or `"flip"`.
fn contains_word_phrase(lower: &str, phrase: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find(phrase) {
        let idx = start + rel;
        let end = idx + phrase.len();
        let before_ok = lower[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = lower[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        let step = lower[idx..].chars().next().map_or(1, char::len_utf8);
        start = idx + step;
    }
    false
}

/// Detects musical edition/version markers from raw track titles BEFORE bracket stripping
/// so candidate scoring penalizes mismatches (e.g. Live/Remix/Sped-Up vs Studio) without
/// ever penalizing a user legitimately playing a Live or Remix track.
pub fn detect_version_flags(raw: &str) -> u16 {
    let lower = raw.to_lowercase();
    let mut flags = 0u16;
    if ["remix", "bootleg", "mashup", "vip mix", "club mix", "flip"]
        .iter()
        .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_REMIX;
    }
    if ["live", "concert", "unplugged", "tiny desk", "in session"]
        .iter()
        .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_LIVE;
    }
    if ["acoustic", "stripped", "piano ver", "piano version"]
        .iter()
        .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_ACOUSTIC;
    }
    if [
        "sped up",
        "speed up",
        "nightcore",
        "fast ver",
        "fast version",
    ]
    .iter()
    .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_SPED_UP;
    }
    if ["slowed", "reverb", "chopped", "screwed"]
        .iter()
        .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_SLOWED;
    }
    if ["instrumental", "karaoke", "off vocal"]
        .iter()
        .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_INSTRUMENTAL;
    }
    if ["cover", "tribute"]
        .iter()
        .any(|k| contains_word_phrase(&lower, k))
    {
        flags |= VER_COVER;
    }
    flags
}

fn decode_basic_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn find_ascii_marker_ci(s: &str, marker_lower: &str) -> Option<usize> {
    let m = marker_lower.as_bytes();
    for (idx, _) in s.char_indices() {
        let Some(slice) = s.as_bytes().get(idx..idx + m.len()) else {
            break;
        };
        if slice.eq_ignore_ascii_case(m) {
            return Some(idx);
        }
    }
    None
}

fn strip_prefix_ci<'a>(s: &'a str, prefix_lower: &str) -> Option<&'a str> {
    let p = prefix_lower.as_bytes();
    if s.len() >= p.len()
        && s.is_char_boundary(p.len())
        && s.as_bytes()[..p.len()].eq_ignore_ascii_case(p)
    {
        Some(&s[p.len()..])
    } else {
        None
    }
}

fn strip_suffix_ci<'a>(s: &'a str, suffix_lower: &str) -> Option<&'a str> {
    let p = suffix_lower.as_bytes();
    if s.len() > p.len() {
        let start = s.len() - p.len();
        if s.is_char_boundary(start) && s.as_bytes()[start..].eq_ignore_ascii_case(p) {
            return Some(&s[..start]);
        }
    }
    None
}

pub(crate) fn is_noise_pipe_segment(seg: &str) -> bool {
    let lower = seg.trim().to_ascii_lowercase();
    if lower.is_empty() || NOISE_PIPE_PHRASES.contains(&lower.as_str()) {
        return true;
    }
    lower
        .split_whitespace()
        .all(|tok| NOISE_PIPE_TOKENS.contains(&tok))
}

fn is_year_tag(s: &str) -> bool {
    let t = s.trim();
    t.len() == 4
        && t.bytes().all(|b| b.is_ascii_digit())
        && t.parse::<u16>().is_ok_and(|y| (1900..=2099).contains(&y))
}

fn is_non_artist_bracket_tag(inner: &str) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty()
        || is_year_tag(trimmed)
        || is_noise_pipe_segment(trimmed)
        || detect_version_flags(trimmed) != 0
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    let no_dot = lower.trim_end_matches('.');
    NON_ARTIST_BRACKET_PREFIXES
        .iter()
        .any(|p| lower.starts_with(p))
        || NON_ARTIST_BRACKET_EXACT.contains(&no_dot)
        || no_dot.ends_with(" ver")
        || no_dot.ends_with(" version")
        || no_dot.ends_with(" edition")
        || no_dot.ends_with(" remaster")
        || no_dot.ends_with(" remastered")
}

pub(crate) fn is_subtitle_or_edition_segment(seg: &str) -> bool {
    let trimmed = seg.trim();
    if trimmed.is_empty() || detect_version_flags(trimmed) != 0 || is_noise_pipe_segment(trimmed) {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "intro"
            | "outro"
            | "interlude"
            | "skit"
            | "demo"
            | "radio edit"
            | "extended"
            | "extended mix"
            | "original mix"
            | "bonus track"
            | "remaster"
            | "remastered"
    ) || lower.starts_with("part ")
        || lower.starts_with("pt.")
        || lower.starts_with("pt ")
        || lower.starts_with("ver.")
        || lower.starts_with("ver ")
        || lower.starts_with("version ")
}

/// Finds the matching closing bracket index (relative to `after_open`), tracking nested pairs
/// of `(open, close)` so `"Track (feat. Artist (Remix))"` never leaves a dangling `')'`.
fn find_balanced_close(after_open: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 1usize;
    for (idx, ch) in after_open.char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

/// Inspects balanced bracket groups (`()`, `[]`, `【】`, `「」`) before stripping them so
/// artist hints such as `"Breakfast (GDucky)"`, `"Breakfast [Gducky]"`, or
/// `"Breakfast (feat. Minh)"` are preserved instead of discarded.
pub(crate) fn extract_and_strip_brackets(raw: &str) -> BracketExtraction {
    extract_and_strip_brackets_depth(raw, 0)
}

fn extract_and_strip_brackets_depth(raw: &str, depth: u8) -> BracketExtraction {
    const MAX_BRACKET_RECURSION: u8 = 4;
    let mut s = decode_basic_entities(raw);
    let mut bracket_artists = Vec::new();
    let mut feat_artists = Vec::new();

    for (open, close) in [
        ('(', ')'),
        ('[', ']'),
        ('\u{3010}', '\u{3011}'),
        ('\u{300C}', '\u{300D}'),
    ] {
        while let Some(i) = s.find(open) {
            let after_open = i + open.len_utf8();
            let Some(rel_j) = find_balanced_close(&s[after_open..], open, close) else {
                break;
            };
            let j = after_open + rel_j;
            let raw_inner = s[after_open..j].trim().to_string();
            s.replace_range(i..(j + close.len_utf8()), " ");

            if raw_inner.is_empty() {
                continue;
            }
            // Strip any nested sub-brackets inside the extracted inner text (bounded recursion)
            // while preserving inner `feat.` artists (e.g. `[Official (feat. Guest)]`).
            let inner = if depth < MAX_BRACKET_RECURSION
                && raw_inner.contains(['(', '[', '\u{3010}', '\u{300C}'])
            {
                let nested = extract_and_strip_brackets_depth(&raw_inner, depth + 1);
                for fa in nested.feat_artists {
                    push_unique_str(&mut feat_artists, &fa);
                }
                nested.stripped
            } else {
                raw_inner
            };
            if inner.is_empty() {
                continue;
            }
            let mut matched_feat = false;
            for pfx in FEAT_PREFIXES {
                if let Some(rest) = strip_prefix_ci(&inner, pfx) {
                    let cleaned = clean_single_segment(rest);
                    for a in split_artist_credits(&cleaned) {
                        push_unique_str(&mut feat_artists, &a);
                    }
                    matched_feat = true;
                    break;
                }
            }
            if matched_feat || is_non_artist_bracket_tag(&inner) {
                continue;
            }
            let word_count = inner.split_whitespace().count();
            let char_count = inner.chars().count();
            if (1..=5).contains(&word_count)
                && (2..=36).contains(&char_count)
                && inner.chars().any(char::is_alphanumeric)
            {
                let cleaned = clean_single_segment(&inner);
                if !cleaned.is_empty() {
                    push_unique_str(&mut bracket_artists, &cleaned);
                }
            }
        }
    }

    BracketExtraction {
        stripped: s.split_whitespace().collect::<Vec<_>>().join(" "),
        bracket_artists,
        feat_artists,
    }
}

/// Strips trailing uploader/social/feat/prod noise from a single segment (already split on
/// primary title/artist separators) so `"Breakfast ft. Minh"` cleans to `"Breakfast"` without
/// ever erasing a trailing `"- GDucky"` in the full track title.
pub(crate) fn clean_single_segment(seg: &str) -> String {
    let mut s = seg.trim().to_string();
    for marker in SEGMENT_TRUNCATE_MARKERS {
        if let Some(idx) = find_ascii_marker_ci(&s, marker) {
            if idx > 1 {
                s.truncate(idx);
            }
        }
    }
    let cleaned = s
        .split_whitespace()
        .filter(|tok| {
            let tl = tok.to_ascii_lowercase();
            !tok.starts_with('@')
                && !matches!(
                    tl.as_str(),
                    "hq" | "hd" | "4k" | "mv" | "m/v" | "lyrics" | "lyric" | "audio"
                )
        })
        .collect::<Vec<_>>()
        .join(" ");
    let base = if cleaned.is_empty() {
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        cleaned
    };
    base.trim()
        .trim_matches([
            '-', '\u{2013}', '\u{2014}', '|', '\u{00B7}', '\u{2022}', '~', '.', ',',
        ])
        .trim()
        .to_string()
}

/// Extracts featured artist names after inline `feat.` / `ft.` / `featuring` within a segment.
pub(crate) fn extract_inline_feat_artists(seg: &str) -> Vec<String> {
    let mut out = Vec::new();
    for marker in [" featuring ", " feat. ", " feat ", " ft. ", " ft "] {
        if let Some(idx) = find_ascii_marker_ci(seg, marker) {
            let tail = &seg[idx + marker.len()..];
            let cleaned = clean_single_segment(tail);
            for a in split_artist_credits(&cleaned) {
                push_unique_str(&mut out, &a);
            }
            break;
        }
    }
    out
}

/// Splits a string on all occurrences of primary spaced separators (` - `, ` – `, ` — `,
/// ` // `, ` / `, ` · `, ` • `, ` ~ `).
pub(crate) fn split_all_primary_segments(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = s;
    loop {
        let mut best: Option<(usize, usize)> = None;
        for sep in PRIMARY_SEPARATORS {
            if let Some(idx) = rest.find(sep) {
                if best.is_none_or(|(b_idx, _)| idx < b_idx) {
                    best = Some((idx, sep.len()));
                }
            }
        }
        let Some((idx, sep_len)) = best else {
            parts.push(rest.trim());
            break;
        };
        parts.push(rest[..idx].trim());
        rest = &rest[idx + sep_len..];
    }
    parts
}

/// Strips trailing SoundCloud uploader noise (`prod. X`, `ft. Y`, `| Official Audio`, `@handle`,
/// `ig:...`, `free dl`, `hq/hd/4k`) while splitting primary separators BEFORE truncation so
/// `"Breakfast ft. Minh - GDucky"` preserves `"GDucky"` and `"Artist | Title | Official MV"`
/// preserves both artist and title.
pub fn strip_soundcloud_noise(raw: &str) -> String {
    let mut s = extract_and_strip_brackets(raw).stripped;
    if s.contains('|') {
        let kept: Vec<&str> = s
            .split('|')
            .map(str::trim)
            .filter(|seg| !is_noise_pipe_segment(seg))
            .collect();
        match kept.as_slice() {
            [only] => s = (*only).to_string(),
            [first, second, ..] => s = format!("{first} - {second}"),
            [] => {}
        }
    }

    let raw_segs = split_all_primary_segments(&s);
    if raw_segs.len() >= 2 {
        let mut cleaned_segs: Vec<String> = raw_segs
            .into_iter()
            .map(clean_single_segment)
            .filter(|seg| !seg.is_empty() && !is_noise_pipe_segment(seg) && !is_year_tag(seg))
            .collect();
        // If 3+ segments remain and the trailing segment is purely an edition tag (e.g.
        // "Artist - Title - Live"), drop the trailing tag so the core Artist - Title remains
        // cleanly splittable (edition flags were already captured from the raw title).
        while cleaned_segs.len() >= 3
            && cleaned_segs
                .last()
                .is_some_and(|tail| detect_version_flags(tail) != 0)
        {
            cleaned_segs.pop();
        }
        return cleaned_segs.join(" - ");
    }

    clean_single_segment(&s)
}

/// Cleans an artist/channel string by stripping safe trailing YouTube/SoundCloud channel
/// suffixes (`- Topic`, `Official`, `VEVO`) and `@handles` WITHOUT truncating `"feat."` /
/// `"ft."` collaborations or rewriting artist separators (`•`, `·`, `/`), and without touching
/// leading `"Official "` in real artist names such as `"Official HIGE DANdism"`.
pub(crate) fn clean_artist_channel(raw: &str) -> String {
    let mut s = decode_basic_entities(raw).trim().to_string();
    // Strip trailing social tags (`ig :...`, `fb:...`) if present on a SoundCloud credit.
    for marker in [
        " ig :",
        " ig:",
        " instagram:",
        " instagram :",
        " fb:",
        " fb :",
        " tiktok:",
        " tiktok :",
    ] {
        if let Some(idx) = find_ascii_marker_ci(&s, marker) {
            if idx > 1 {
                s.truncate(idx);
            }
        }
    }
    let no_handles = s
        .split_whitespace()
        .filter(|tok| !tok.starts_with('@'))
        .collect::<Vec<_>>()
        .join(" ");
    if !no_handles.is_empty() {
        s = no_handles;
    }
    s = s
        .trim()
        .trim_matches(['-', '\u{2013}', '\u{2014}', '|', '.', ','])
        .trim()
        .to_string();
    for suffix in CHANNEL_SUFFIXES {
        if let Some(prefix) = strip_suffix_ci(&s, suffix) {
            let trimmed = prefix.trim();
            if trimmed.chars().filter(|c| c.is_alphanumeric()).count() >= 2 {
                s = trimmed.to_string();
                break;
            }
        }
    }
    // Strip exact uppercase `VEVO` suffix (e.g. `"FleurEastVEVO"` -> `"FleurEast"`).
    if let Some(prefix) = s.strip_suffix("VEVO") {
        let trimmed = prefix.trim();
        if trimmed.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
            s = trimmed.to_string();
        }
    }
    s.trim().to_string()
}

/// Splits on Vietnamese `" và "` case-insensitively (`" và "`, `" Và "`, `" VÀ "`) on valid
/// UTF-8 char boundaries.
fn split_vietnamese_va(input: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < input.len() {
        let rest = &input[i..];
        let mut chars = rest.chars();
        if let (Some(' '), Some(c1), Some(c2), Some(' ')) =
            (chars.next(), chars.next(), chars.next(), chars.next())
        {
            if (c1 == 'v' || c1 == 'V') && (c2 == 'à' || c2 == 'À') {
                let seg = input[start..i].trim();
                if !seg.is_empty() {
                    out.push(seg);
                }
                let sep_len = 1 + c1.len_utf8() + c2.len_utf8() + 1;
                i += sep_len;
                start = i;
                continue;
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }
    let tail = input[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

/// Returns `true` when `raw` is a well-known single band/act name whose internal comma/ampersand
/// punctuation must never be split into separate artists.
fn is_protected_single_band(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "earth, wind & fire" | "crosby, stills & nash" | "crosby, stills, nash & young"
    )
}

/// Splits a multi-artist credit string into individual performer names, reusing
/// `crate::artist_names::parse_artist_segments_for_matching` for protected band names
/// (`"Earth, Wind & Fire"`, `"Tyler, The Creator"`, `"Above & Beyond"`, `"AC/DC"`) while also
/// handling `" x "`, `" • "`, `" · "`, Vietnamese `" và "`, multi-slash lists (`"A/B/C"`),
/// no-space SoundCloud comma lists, and stray single-letter initial splits
/// (e.g. `"DH,G,Ducky,Minh"` -> `["DH", "GDucky", "Minh"]`).
pub(crate) fn split_artist_credits(raw: &str) -> Vec<String> {
    let pre = decode_basic_entities(raw);
    let pre_trimmed = pre.trim();
    if pre_trimmed.is_empty() {
        return Vec::new();
    }
    let cleaned_whole = clean_artist_channel(pre_trimmed);
    if is_protected_single_band(&cleaned_whole) {
        return vec![cleaned_whole];
    }

    // First split bullet/middle-dot artist lists (`"TaynguyenSound • Tofu • PC"`) before
    // `clean_artist_channel` normalizes separators.
    let bullet_chunks: Vec<String> = pre_trimmed
        .split(['\u{2022}', '\u{00B7}'])
        .map(clean_artist_channel)
        .filter(|s| !s.is_empty())
        .collect();

    let mut parts: Vec<String> = Vec::new();
    for chunk in &bullet_chunks {
        if is_protected_single_band(chunk) {
            parts.push(chunk.clone());
            continue;
        }
        for seg in parse_artist_segments_for_matching(chunk) {
            let name = seg.name.trim();
            if name.is_empty() {
                continue;
            }
            for item in split_vietnamese_va(name) {
                if is_protected_single_band(item) {
                    parts.push(item.to_string());
                    continue;
                }
                // Handle no-space comma lists common in SoundCloud titles (`"DH,G,Ducky,Minh"`).
                if item.contains(',') {
                    let sub: Vec<&str> = item
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .collect();
                    let has_protected_tail = sub.iter().skip(1).any(|p| {
                        let l = p.to_ascii_lowercase();
                        l.starts_with("the ")
                            || matches!(
                                l.as_str(),
                                "jr" | "jr."
                                    | "sr"
                                    | "sr."
                                    | "inc"
                                    | "inc."
                                    | "llc"
                                    | "llc."
                                    | "ltd"
                                    | "ltd."
                            )
                    });
                    if sub.len() >= 2 && !has_protected_tail {
                        for p in sub {
                            parts.push(p.to_string());
                        }
                        continue;
                    }
                }
                // Handle 3+ no-space slash lists (`"PC/Dick/Tofu/TaynguyenSound"`), leaving
                // 2-part names like `"AC/DC"` and `"W/n"` completely untouched.
                if item.matches('/').count() >= 2 {
                    let sub: Vec<&str> = item
                        .split('/')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .collect();
                    if sub.len() >= 3 {
                        for p in sub {
                            parts.push(p.to_string());
                        }
                        continue;
                    }
                }
                parts.push(item.to_string());
            }
        }
    }

    // Merge stray single-letter ASCII initials followed by a word (e.g. `"G"`, `"Ducky"` -> `"GDucky"`).
    let mut merged: Vec<String> = Vec::with_capacity(parts.len());
    let mut i = 0usize;
    while i < parts.len() {
        if i + 1 < parts.len() {
            let cur = parts[i].as_str();
            let next = parts[i + 1].as_str();
            let cur_is_single_initial =
                cur.len() == 1 && cur.bytes().all(|b| b.is_ascii_alphabetic());
            let next_is_word = next.chars().count() >= 3
                && next.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
            if cur_is_single_initial && next_is_word {
                let combined = format!("{cur}{next}");
                push_unique_str(&mut merged, &combined);
                i += 2;
                continue;
            }
        }
        push_unique_str(&mut merged, &parts[i]);
        i += 1;
    }
    merged
}

/// Generates a compact de-hyphenated/de-spaced artist variant ONLY for stylized 2-part names
/// where LRCLIB/NetEase commonly index the joined spelling (`"G-Ducky"` -> `"GDucky"`,
/// `"G Ducky"` -> `"GDucky"`, `"Jay-Z"` -> `"JayZ"`, `"T-Pain"` -> `"TPain"`), without
/// mangling normal two-word names like `"Bình Gold"` or `"Fleur East"`.
pub(crate) fn compact_stylized_artist(artist: &str) -> Option<String> {
    let trimmed = artist.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains(' ') && trimmed.contains('-') {
        let parts: Vec<&str> = trimmed.split('-').filter(|p| !p.is_empty()).collect();
        if parts.len() == 2 {
            let compact = format!("{}{}", parts[0], parts[1]);
            let alpha_len = compact.chars().filter(|c| c.is_alphanumeric()).count();
            if (4..=16).contains(&alpha_len) {
                return Some(compact);
            }
        }
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() == 2
        && words[0].len() == 1
        && words[0].bytes().all(|b| b.is_ascii_alphabetic())
        && words[1].chars().count() >= 3
        && words[1].chars().all(|c| c.is_ascii_alphabetic())
    {
        return Some(format!("{}{}", words[0], words[1]));
    }
    None
}
