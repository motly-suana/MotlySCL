// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Unicode NFC/NFD diacritic folding, script-aware CJK/Latin similarity, compact multi-artist
//! matching, tiered title-specificity identity gating, continuous duration scoring, and synced
//! timestamp sanity checks.

use unicode_normalization::UnicodeNormalization;

use crate::artist_names::normalize_artist_compact;

use super::query::{split_title_dash, LyricsQueryPlan};
use super::sanitize::{
    clean_artist_channel, detect_version_flags, is_tempo_version_mismatch, split_artist_credits,
    strip_soundcloud_noise, VER_COVER,
};
use super::{LyricLine, SyncPrecision};

/// Default hard duration drift limit (seconds) for accepting synced timestamps.
pub(crate) const MAX_SYNCED_DURATION_DRIFT_SECS: f64 = 12.0;
/// Relaxed drift limit ONLY when artist, title, and edition flags all match tightly (e.g.
/// studio track with a slightly longer fade-out/outro).
const MAX_SYNCED_DURATION_DRIFT_HIGH_CONF_SECS: f64 = 15.0;

const TITLE_WEIGHT: f64 = 85.0;
const ARTIST_WEIGHT: f64 = 75.0;

const GENERIC_SHORT_PHRASES: &[&str] = &[
    "i love you",
    "love you",
    "my love",
    "miss you",
    "with you",
    "without you",
    "for you",
    "only you",
    "hold on",
    "let it go",
    "stay with me",
    "thank you",
    "good night",
    "good morning",
    "happy birthday",
    "wake me up",
    "all of me",
    "come back",
    "never let go",
    "fall in love",
    "broken heart",
    "em yeu anh",
    "anh yeu em",
    "yeu em",
    "yeu anh",
    "nho em",
    "nho anh",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TitleSpecificity {
    /// Ambiguous single-word, ultra-short, or hyper-common phrase (e.g. `"Breakfast"`, `"Stay"`,
    /// `"Yêu"`, `"I Love You"`). Requires a genuine artist match — NEVER accepts `artist_sim == 0`.
    Generic,
    /// Two-word non-generic title (e.g. `"Lạc Trôi"`, `"Bad Guy"`) or 3-char CJK title.
    Moderate,
    /// Multi-word distinctive title (`>= 3` tokens or `>= 13` folded chars) or `>= 4`-char CJK title.
    Distinctive,
}

#[derive(Debug, Clone, Copy)]
pub struct CandidateScore {
    pub total: f64,
    pub text_score: f64,
    pub title_sim: f64,
    pub artist_sim: f64,
    pub dur_diff: Option<f64>,
    pub cand_ver_flags: u16,
    pub(crate) matched_specificity: TitleSpecificity,
    pub(crate) best_artist_against_hints: f64,
}

fn is_cjk_kana_hangul(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{309F}' // Hiragana
            | '\u{30A0}'..='\u{30FF}' // Katakana
            | '\u{3400}'..='\u{4DBF}' // CJK Ext A
            | '\u{4E00}'..='\u{9FFF}' // CJK Unified
            | '\u{AC00}'..='\u{D7AF}' // Hangul Syllables
            | '\u{F900}'..='\u{FAFF}' // CJK Compatibility
    )
}

fn count_cjk_chars(s: &str) -> usize {
    s.chars().filter(|&c| is_cjk_kana_hangul(c)).count()
}

fn normalized_tokens(raw: &str) -> Vec<String> {
    let nfc: String = raw.nfc().collect();
    let mut toks: Vec<String> = nfc
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    toks.sort();
    toks.dedup();
    toks
}

/// Diacritic-folded tokens (NFD combining marks stripped + Vietnamese `đ`/`Đ` -> `d`) so
/// unaccented SoundCloud uploads (`"Trang Hoa May Mua"`) still match accented catalogs
/// (`"Trăng Hoa Mây Mưa"`).
fn folded_tokens(raw: &str) -> Vec<String> {
    let mut toks: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ch in raw.nfd() {
        if ch == 'đ' || ch == 'Đ' {
            cur.push('d');
        } else if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                cur.push(lc);
            }
        } else if !unicode_normalization::char::is_combining_mark(ch) && !cur.is_empty() {
            toks.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks.sort();
    toks.dedup();
    toks
}

fn folded_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.nfd() {
        if ch == 'đ' || ch == 'Đ' {
            out.push('d');
            prev_space = false;
        } else if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !unicode_normalization::char::is_combining_mark(ch) && !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// Script-aware title specificity classifier so single-token CJK titles like `"夜に駆ける"`
/// (5 CJK chars) are recognized as distinctive, while generic single-word Latin titles
/// (`"Breakfast"`, `"Stay"`) and ultra-common phrases (`"I Love You"`) are classified as `Generic`.
pub(crate) fn title_specificity(title: &str) -> TitleSpecificity {
    let cjk = count_cjk_chars(title);
    if cjk >= 4 {
        return TitleSpecificity::Distinctive;
    }
    if cjk == 3 {
        return TitleSpecificity::Moderate;
    }
    if cjk > 0 {
        return TitleSpecificity::Generic;
    }

    let phrase = folded_phrase(title);
    if phrase.is_empty() || GENERIC_SHORT_PHRASES.contains(&phrase.as_str()) {
        return TitleSpecificity::Generic;
    }
    let words: Vec<&str> = phrase.split_whitespace().collect();
    let alpha_chars: usize = words.iter().map(|w| w.chars().count()).sum();
    if words.len() <= 1 || alpha_chars < 6 {
        return TitleSpecificity::Generic;
    }
    let non_stop_words = words
        .iter()
        .filter(|&&w| {
            !matches!(
                w,
                "a" | "an" | "the" | "i" | "my" | "me" | "you" | "to" | "of" | "in" | "on" | "it"
            )
        })
        .count();
    if non_stop_words <= 1 && words.len() <= 2 {
        return TitleSpecificity::Generic;
    }
    if words.len() >= 3 || alpha_chars >= 13 {
        TitleSpecificity::Distinctive
    } else {
        TitleSpecificity::Moderate
    }
}

fn token_jaccard_vecs(ta: &[String], tb: &[String]) -> f64 {
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.iter().filter(|w| tb.binary_search(w).is_ok()).count();
    let union = ta.len() + tb.len() - inter;
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

fn token_similarity_vecs(ta: &[String], tb: &[String], allow_containment: bool) -> f64 {
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.iter().filter(|w| tb.binary_search(w).is_ok()).count();
    let union = ta.len() + tb.len() - inter;
    let jaccard = if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    };
    if !allow_containment {
        return jaccard;
    }
    let min_len = ta.len().min(tb.len());
    let max_len = ta.len().max(tb.len());
    // When every token of a multi-word title (>= 2 tokens) is contained in the longer side
    // (e.g. "Trăng Hoa Mây Mưa" vs "Trăng Hoa Mây Mưa Remix"), reward full containment without
    // letting single generic words ("em", "love") trigger false positives.
    if min_len >= 2 && inter == min_len && max_len > 0 {
        let contain = (min_len as f64 / max_len as f64).sqrt() * 0.85;
        jaccard.max(contain)
    } else {
        jaccard
    }
}

/// Character-bigram Dice similarity used strictly when both titles contain CJK/Kana/Hangul
/// characters (since unspaced CJK phrases tokenize as a single token).
fn cjk_bigram_dice(a: &str, b: &str) -> f64 {
    let ca: Vec<char> = a.nfc().filter(|c| c.is_alphanumeric()).collect();
    let cb: Vec<char> = b.nfc().filter(|c| c.is_alphanumeric()).collect();
    if ca.len() < 2 || cb.len() < 2 {
        return 0.0;
    }
    let mut ba: Vec<(char, char)> = ca.windows(2).map(|w| (w[0], w[1])).collect();
    let mut bb: Vec<(char, char)> = cb.windows(2).map(|w| (w[0], w[1])).collect();
    ba.sort_unstable();
    ba.dedup();
    bb.sort_unstable();
    bb.dedup();
    let inter = ba.iter().filter(|bg| bb.binary_search(bg).is_ok()).count();
    let denom = ba.len() + bb.len();
    if denom == 0 {
        0.0
    } else {
        (2.0 * inter as f64) / denom as f64
    }
}

#[cfg(test)]
fn token_jaccard(a: &str, b: &str) -> f64 {
    token_jaccard_vecs(&normalized_tokens(a), &normalized_tokens(b))
}

fn single_artist_similarity(a: &str, b: &str) -> f64 {
    let exact = token_jaccard_vecs(&normalized_tokens(a), &normalized_tokens(b));
    let folded = token_jaccard_vecs(&folded_tokens(a), &folded_tokens(b)) * 0.94;
    let mut best = exact.max(folded);

    let ca = normalize_artist_compact(a);
    let cb = normalize_artist_compact(b);
    let ca_len = ca.chars().count();
    if ca_len >= 4 && ca == cb {
        // Stylized/hyphenated/spaced spellings ("G-Ducky" == "GDucky", "G Ducky" == "GDucky").
        best = best.max(0.95);
    } else if ca_len >= 2 && ca == cb && !a.contains(' ') && !b.contains(' ') {
        // Short exact single-token names ("Vũ" == "Vu", "IU" == "IU").
        best = best.max(0.94);
    }
    best
}

/// Multi-artist & compact-spelling aware artist similarity (`0.0..=1.0`).
///
/// Compares the full normalized strings first, then matches individual co-artist segments
/// (requiring `compact_len >= 4` on cross-segment matches in multi-artist lists so generic
/// 2-3 char initials like `"DJ"` or `"An"` cannot hijack unrelated compilations).
pub(crate) fn artist_similarity(q_artist: &str, cand_artist: &str) -> f64 {
    let qa = q_artist.trim();
    let ca = cand_artist.trim();
    if qa.is_empty() || ca.is_empty() {
        return 0.0;
    }

    let mut best = single_artist_similarity(qa, ca);
    if best >= 0.94 {
        return best;
    }

    let q_segs = split_artist_credits(qa);
    let c_segs = split_artist_credits(ca);
    if q_segs.len() <= 1 && c_segs.len() <= 1 {
        return best;
    }

    let multi_side = q_segs.len() > 1 || c_segs.len() > 1;
    let one_side_single = q_segs.len() == 1 || c_segs.len() == 1;
    for (qi, qs) in q_segs.iter().enumerate() {
        let qc = normalize_artist_compact(qs);
        let q_compact_len = qc.chars().count();
        for (ci, cs) in c_segs.iter().enumerate() {
            let cc = normalize_artist_compact(cs);
            let c_compact_len = cc.chars().count();
            if multi_side && q_compact_len.min(c_compact_len) < 4 {
                // Allow exact short single-artist credits (e.g. `"IU"` in `"IU, RM, V"`,
                // `"Đen"` in `"Đen, Linh Cáo"`, `"Vũ"` in `"Vũ, Hà Anh Tuấn"`) when one side
                // explicitly names a single artist, while still blocking generic 2-3 char
                // tags (`"DJ"`, `"MC"`, `"VN"`) and cross-compilation collisions.
                let exact_short_match = one_side_single
                    && q_compact_len >= 2
                    && qc == cc
                    && !matches!(qc.as_str(), "dj" | "mc" | "vn" | "ost" | "mv" | "hq");
                if !exact_short_match {
                    continue;
                }
            }
            let seg_sim = single_artist_similarity(qs, cs);
            if seg_sim > 0.0 {
                // Slightly prefer primary-position matches while still letting SoundCloud
                // co-artist lists ("DH,G,Ducky,Minh" vs "GDucky") pass cleanly (~0.81..0.88).
                let weight = if qi == 0 && ci == 0 {
                    0.92
                } else if qi == 0 || ci == 0 {
                    0.88
                } else {
                    0.82
                };
                best = best.max(seg_sim * weight);
            }
        }
    }
    best
}

pub(crate) fn title_similarity(a: &str, b: &str) -> f64 {
    let exact = token_similarity_vecs(&normalized_tokens(a), &normalized_tokens(b), true);
    let folded = token_similarity_vecs(&folded_tokens(a), &folded_tokens(b), true) * 0.94;
    let mut best = exact.max(folded);

    if count_cjk_chars(a) >= 2 && count_cjk_chars(b) >= 2 {
        best = best.max(cjk_bigram_dice(a, b) * 0.92);
    }
    best
}

/// Strips a trailing dashed edition tag (e.g. `"Bật Chế Độ Bay Lên - Huy Lee Remix"` ->
/// `"Bật Chế Độ Bay Lên"`) so two different songs sharing the same remixer name never match
/// via their shared remixer tokens (edition affinity is scored separately via `detect_version_flags`).
fn strip_trailing_edition_dash(s: &str) -> &str {
    for sep in [" - ", " \u{2013} ", " \u{2014} "] {
        if let Some(idx) = s.rfind(sep) {
            let left = s[..idx].trim();
            let right = s[idx + sep.len()..].trim();
            if !left.is_empty() && !right.is_empty() && detect_version_flags(right) != 0 {
                return left;
            }
        }
    }
    s
}

/// Strips a redundant embedded artist prefix/suffix and trailing remix/edition dash suffix
/// from a title (e.g. `artist = "Bình Gold"`, `title = "BÌNH GOLD - BCDBL | OFFICIAL MUSIC VIDEO"`
/// -> `"BCDBL"`, and `"Bật Chế Độ Bay Lên - Huy Lee Remix"` -> `"Bật Chế Độ Bay Lên"`).
pub fn strip_embedded_artist_from_title(cand_title: &str, cand_artist: &str) -> String {
    let cleaned = strip_soundcloud_noise(cand_title);
    let artist_clean = clean_artist_channel(cand_artist);
    let without_artist = if !artist_clean.is_empty() {
        if let Some((left, right)) = split_title_dash(&cleaned) {
            if artist_similarity(left, &artist_clean) >= 0.70 {
                right.to_string()
            } else if artist_similarity(right, &artist_clean) >= 0.70 {
                left.to_string()
            } else {
                cleaned
            }
        } else {
            cleaned
        }
    } else {
        cleaned
    };
    strip_trailing_edition_dash(&without_artist).to_string()
}

/// Evaluates whether a single `(q_artist, q_title)` pair passes the tiered title-specificity
/// identity gate against a candidate.
fn pair_passes_gate(
    spec: TitleSpecificity,
    title_sim: f64,
    artist_sim: f64,
    dur_diff: Option<f64>,
    embedded_artist_contradicts: bool,
) -> bool {
    match spec {
        TitleSpecificity::Generic => {
            // Single-word / short / generic titles ("Breakfast", "Stay", "I Love You") MUST
            // verify the artist — never accept an unrelated artist just because durations match!
            artist_sim >= 0.45 && title_sim >= 0.70
        }
        TitleSpecificity::Moderate => {
            if artist_sim >= 0.40 {
                title_sim >= 0.50
            } else {
                !embedded_artist_contradicts
                    && title_sim >= 0.90
                    && dur_diff.is_some_and(|d| d <= 3.5)
            }
        }
        TitleSpecificity::Distinctive => {
            if artist_sim >= 0.35 {
                title_sim >= 0.45
            } else {
                !embedded_artist_contradicts
                    && title_sim >= 0.75
                    && dur_diff.is_some_and(|d| d <= 4.0)
            }
        }
    }
}

/// Strict tiered identity gate:
/// - Generic/short titles (`"Breakfast"`, `"Stay"`, `"I Love You"`) require a genuine artist match.
/// - Moderate/distinctive titles without an artist match (e.g. SoundCloud reupload channels)
///   require tight title + duration fit AND must not contradict an explicitly embedded performer
///   in the raw title (except on covers, where lyrics belong to the original artist).
pub fn candidate_passes_identity_gate(scored: &CandidateScore, plan: &LyricsQueryPlan) -> bool {
    let is_cover = (plan.target_ver_flags & VER_COVER) != 0;
    let embedded_contradicts =
        plan.has_explicit_embedded_artist && !is_cover && scored.best_artist_against_hints < 0.35;
    pair_passes_gate(
        scored.matched_specificity,
        scored.title_sim,
        scored.artist_sim,
        scored.dur_diff,
        embedded_contradicts,
    )
}

/// Continuous piecewise duration score (zero cliffs at zone boundaries), scaled so verified
/// artist identity (`+75`) is NEVER overpowered by a lucky duration coincidence from another song.
fn continuous_duration_score(dur_diff: Option<f64>, artist_sim: f64) -> f64 {
    match dur_diff {
        Some(diff) if diff <= 2.0 => 75.0 - diff * 5.0,
        Some(diff) if diff <= 5.0 => 65.0 - (diff - 2.0) * 10.0,
        Some(diff) if diff <= 10.0 => 35.0 - (diff - 5.0) * 9.0,
        Some(diff) if diff <= 15.0 => -10.0 - (diff - 10.0) * 8.0,
        Some(diff) => (-50.0 - (diff - 15.0) * 6.0).max(-160.0),
        // Missing catalog duration (e.g. LyricsPlus Apple Music): conservative bonus ONLY when
        // artist identity is genuinely verified so untimed hits never outrank tight timed matches.
        None => {
            if artist_sim >= 0.50 {
                22.0
            } else {
                0.0
            }
        }
    }
}

/// Returns the maximum allowed duration drift (seconds) for accepting synced timestamps on a
/// scored candidate, or `0.0` when speed-altered version flags mismatch (`Sped Up` / `Slowed`).
pub(crate) fn synced_drift_limit_secs(scored: &CandidateScore, target_ver_flags: u16) -> f64 {
    if is_tempo_version_mismatch(target_ver_flags, scored.cand_ver_flags) {
        return 0.0;
    }
    if scored.artist_sim >= 0.70
        && scored.title_sim >= 0.85
        && scored.cand_ver_flags == target_ver_flags
    {
        MAX_SYNCED_DURATION_DRIFT_HIGH_CONF_SECS
    } else {
        MAX_SYNCED_DURATION_DRIFT_SECS
    }
}

/// Validates that parsed synced lines are plausible for a track of length `target_dur_secs`:
/// - Rejects any non-finite or negative timestamp.
/// - Rejects synced timelines whose final timestamp exceeds `target_dur_secs + drift_limit_secs`
///   (catches wrong-length tracks when a provider omits `duration`, e.g. LyricsPlus).
/// - Rejects grossly incomplete LRCs (`< 4` non-empty lines on tracks `>= 90s`).
pub(crate) fn synced_lines_fit_track_duration(
    lines: &[LyricLine],
    target_dur_secs: f64,
    drift_limit_secs: f64,
) -> bool {
    if !drift_limit_secs.is_finite() || drift_limit_secs <= 0.0 {
        return false;
    }
    let mut non_empty_count = 0usize;
    let mut last_ts = 0.0_f64;
    for l in lines {
        if !l.time_secs.is_finite() || l.time_secs < 0.0 {
            return false;
        }
        if let Some(end) = l.end_secs {
            if !end.is_finite() || end < 0.0 {
                return false;
            }
        }
        for w in &l.words {
            if !w.time_secs.is_finite()
                || w.time_secs < 0.0
                || !w.duration_secs.is_finite()
                || w.duration_secs < 0.0
            {
                return false;
            }
        }
        if !l.text.trim().is_empty() {
            non_empty_count += 1;
            let end_ts = l.end_secs.map_or(l.time_secs, |e| e.max(l.time_secs));
            if end_ts > last_ts {
                last_ts = end_ts;
            }
        }
    }
    if non_empty_count == 0 {
        return false;
    }
    if !target_dur_secs.is_finite() || target_dur_secs <= 15.0 {
        return true;
    }
    if target_dur_secs >= 90.0 && non_empty_count < 4 {
        return false;
    }
    last_ts <= target_dur_secs + drift_limit_secs
}

/// Scores a lyrics search candidate against the playing track by normalized title/artist overlap,
/// continuous duration closeness, version-keyword affinity, and sync precision.
pub fn score_lyrics_candidate(
    plan: &LyricsQueryPlan,
    target_dur_secs: f64,
    cand_title: &str,
    cand_artist: &str,
    cand_dur_secs: Option<f64>,
    precision: SyncPrecision,
) -> CandidateScore {
    let dur_diff = cand_dur_secs
        .filter(|&d| {
            d.is_finite() && d > 5.0 && target_dur_secs.is_finite() && target_dur_secs > 5.0
        })
        .map(|d| (d - target_dur_secs).abs());

    let cand_title_clean = strip_embedded_artist_from_title(cand_title, cand_artist);
    let cand_artist_clean = clean_artist_channel(cand_artist);

    let best_artist_against_hints = if cand_artist_clean.is_empty() {
        0.0
    } else {
        plan.artist_hints
            .iter()
            .map(|h| artist_similarity(h, &cand_artist_clean))
            .fold(0.0_f64, f64::max)
    };

    let is_cover = (plan.target_ver_flags & VER_COVER) != 0;
    let embedded_contradicts =
        plan.has_explicit_embedded_artist && !is_cover && best_artist_against_hints < 0.35;

    let mut best_text_score = 0.0_f64;
    let mut best_title_sim = 0.0_f64;
    let mut best_artist_sim = 0.0_f64;
    let mut best_spec = TitleSpecificity::Generic;
    let mut best_passes_gate = false;

    for (q_artist, q_title) in &plan.pairs {
        let q_title_core = strip_trailing_edition_dash(q_title);
        let t_sim = title_similarity(q_title_core, &cand_title_clean);
        let a_sim = artist_similarity(q_artist, &cand_artist_clean);
        let spec = title_specificity(q_title_core);
        let s = t_sim * TITLE_WEIGHT + a_sim * ARTIST_WEIGHT;
        let passes = pair_passes_gate(spec, t_sim, a_sim, dur_diff, embedded_contradicts);
        let better = match (passes, best_passes_gate) {
            (true, false) => true,
            (false, true) => false,
            _ => s > best_text_score,
        };
        if better {
            best_text_score = s;
            best_title_sim = t_sim;
            best_artist_sim = a_sim;
            best_spec = spec;
            best_passes_gate = passes;
        }
    }

    let dur_score = continuous_duration_score(dur_diff, best_artist_sim);

    let cand_ver_flags = detect_version_flags(cand_title);
    let extra_ver = (cand_ver_flags & !plan.target_ver_flags).count_ones() as f64;
    let missing_ver = (plan.target_ver_flags & !cand_ver_flags).count_ones() as f64;
    let ver_penalty = extra_ver * 48.0 + missing_ver * 24.0;

    let precision_bonus = match precision {
        SyncPrecision::Syllable => 20.0,
        SyncPrecision::Word => 15.0,
        SyncPrecision::Line => 0.0,
        SyncPrecision::Plain => -20.0,
    };
    CandidateScore {
        total: best_text_score + dur_score - ver_penalty + precision_bonus,
        text_score: best_text_score,
        title_sim: best_title_sim,
        artist_sim: best_artist_sim,
        dur_diff,
        cand_ver_flags,
        matched_specificity: best_spec,
        best_artist_against_hints,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::lyrics::query::{build_lrclib_search_queries, extract_artist_title_pairs};

    fn dummy_line(time_secs: f64, text: &str) -> LyricLine {
        LyricLine {
            time_secs,
            end_secs: Some(time_secs + 3.0),
            text: text.to_string(),
            words: Vec::new(),
            is_background: false,
            singer: None,
        }
    }

    #[test]
    fn breakfast_gducky_matches_gducky_and_rejects_fleur_east_across_all_upload_styles() {
        let upload_variants = [
            ("Breakfast - GDucky", "GDucky"),
            ("Breakfast - GDucky", "Chill Music VN"),
            ("GDucky - Breakfast", "Chill Music VN"),
            ("Breakfast (GDucky)", "Chill Music VN"),
            ("Breakfast [Gducky]", "Chill Music VN"),
            ("Breakfast ft. Minh - GDucky", "Reupload VN"),
            ("Breakfast prod. 1517 - GDucky", "Reupload VN"),
            ("Breakfast - G-Ducky", "Reupload VN"),
            ("Breakfast - G Ducky", "Reupload VN"),
            ("Breakfast - DH,G,Ducky,Minh. ig :nam08.28", "nam08.28"),
            ("Breakfast by GDucky", "GDucky"),
            ("Breakfast-GDucky", "GDucky"),
        ];

        for (raw_title, raw_artist) in upload_variants {
            let plan = LyricsQueryPlan::from_track(raw_title, raw_artist);

            let gducky = score_lyrics_candidate(
                &plan,
                206.0,
                "Breakfast",
                "GDucky",
                Some(206.0),
                SyncPrecision::Line,
            );
            assert!(
                candidate_passes_identity_gate(&gducky, &plan),
                "GDucky must match for ({raw_title:?}, {raw_artist:?}), got {gducky:?}"
            );

            let fleur_east = score_lyrics_candidate(
                &plan,
                206.0,
                "Breakfast",
                "Fleur East",
                Some(204.64),
                SyncPrecision::Syllable,
            );
            assert!(
                !candidate_passes_identity_gate(&fleur_east, &plan),
                "Fleur East (204.64s) MUST be rejected for ({raw_title:?}, {raw_artist:?}), got {fleur_east:?}"
            );

            // Right artist from LyricsPlus with duration=None still passes and beats Fleur East.
            let gducky_lp = score_lyrics_candidate(
                &plan,
                206.0,
                "Breakfast",
                "GDucky",
                None,
                SyncPrecision::Syllable,
            );
            assert!(
                candidate_passes_identity_gate(&gducky_lp, &plan),
                "LyricsPlus GDucky (dur=None) must pass for ({raw_title:?}, {raw_artist:?})"
            );
            assert!(gducky_lp.total > fleur_east.total + 25.0);
        }
    }

    #[test]
    fn bare_generic_title_from_unrelated_channel_rejects_wrong_artist() {
        for generic_title in ["Breakfast", "Stay", "I Love You", "My Love", "Yêu"] {
            let plan = LyricsQueryPlan::from_track(generic_title, "Chill Music VN");
            let wrong = score_lyrics_candidate(
                &plan,
                205.0,
                generic_title,
                "Random Famous Artist",
                Some(205.0),
                SyncPrecision::Syllable,
            );
            assert!(
                !candidate_passes_identity_gate(&wrong, &plan),
                "bare generic title {generic_title:?} from unrelated channel must reject wrong artist: {wrong:?}"
            );
        }
    }

    #[test]
    fn distinctive_multi_word_and_cjk_reuploads_still_match_without_artist_in_title() {
        // Vietnamese distinctive 4-word reupload without artist name anywhere.
        let vn_plan = LyricsQueryPlan::from_track("Trăng Hoa Mây Mưa", "Chill Music VN");
        let vn_hit = score_lyrics_candidate(
            &vn_plan,
            194.0,
            "Trăng Hoa Mây Mưa",
            "Bình Gold",
            Some(194.5),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(&vn_hit, &vn_plan));

        // CJK single-token distinctive title (5 chars) without artist name anywhere.
        let jp_plan = LyricsQueryPlan::from_track("夜に駆ける", "Random JPop Reup");
        assert_eq!(
            title_specificity("夜に駆ける"),
            TitleSpecificity::Distinctive
        );
        let jp_hit = score_lyrics_candidate(
            &jp_plan,
            259.0,
            "夜に駆ける",
            "YOASOBI",
            Some(259.2),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(&jp_hit, &jp_plan));

        // Same distinctive reupload with wrong duration (12s off) must NOT guess without artist!
        let jp_wrong_dur = score_lyrics_candidate(
            &jp_plan,
            259.0,
            "夜に駆ける",
            "Unknown Cover",
            Some(271.0),
            SyncPrecision::Line,
        );
        assert!(!candidate_passes_identity_gate(&jp_wrong_dur, &jp_plan));
    }

    #[test]
    fn title_dash_artist_disambiguates_and_never_matches_wrong_song_by_same_artist() {
        for uploader in ["Bình Gold", "Chill Music VN"] {
            let raw_title = "Trăng Hoa Mây Mưa - Bình Gold";
            let plan = LyricsQueryPlan::from_track(raw_title, uploader);
            let pairs = extract_artist_title_pairs(raw_title, uploader);

            let queries = build_lrclib_search_queries(&pairs, raw_title, uploader);
            assert!(
                !queries.iter().any(|q| q.eq_ignore_ascii_case("Bình Gold")),
                "queries for uploader={uploader} leaked artist-only query: {queries:?}"
            );

            let right_song = score_lyrics_candidate(
                &plan,
                194.0,
                "Trăng Hoa Mây Mưa",
                "Bình Gold",
                Some(194.0),
                SyncPrecision::Line,
            );
            assert!(
                candidate_passes_identity_gate(&right_song, &plan),
                "expected right song to pass for uploader={uploader}, got {right_song:?}"
            );

            let wrong_bcdbl = score_lyrics_candidate(
                &plan,
                214.0,
                "BÌNH GOLD - BCDBL | OFFICIAL MUSIC VIDEO",
                "Bình Gold",
                Some(214.0),
                SyncPrecision::Line,
            );
            assert!(
                !candidate_passes_identity_gate(&wrong_bcdbl, &plan),
                "BCDBL must be rejected even at exact duration 214s (uploader={uploader}): {wrong_bcdbl:?}"
            );

            let wrong_bay_len = score_lyrics_candidate(
                &plan,
                226.0,
                "Bật Chế Độ Bay Lên - Huy Lee Remix",
                "Bình Gold",
                Some(226.0),
                SyncPrecision::Syllable,
            );
            assert!(
                !candidate_passes_identity_gate(&wrong_bay_len, &plan),
                "wrong song by same artist must NEVER pass: {wrong_bay_len:?}"
            );

            let wrong_intro = score_lyrics_candidate(
                &plan,
                194.0,
                "Hoa mây mưa intro",
                "Đoàn Thúy Trang",
                Some(168.0),
                SyncPrecision::Word,
            );
            assert!(
                !candidate_passes_identity_gate(&wrong_intro, &plan),
                "partial-title intro by different artist must be rejected: {wrong_intro:?}"
            );
        }

        // Unaccented Vietnamese SoundCloud upload still matches accented LRCLIB catalog.
        let unaccented_plan =
            LyricsQueryPlan::from_track("Trang Hoa May Mua - Binh Gold", "Reupload VN");
        let accented_match = score_lyrics_candidate(
            &unaccented_plan,
            194.0,
            "Trăng Hoa Mây Mưa",
            "Bình Gold",
            Some(194.0),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(
            &accented_match,
            &unaccented_plan
        ));
        assert!(accented_match.title_sim > 0.9);

        // Two distinct songs sharing the same artist AND remixer ("Huy Lee Remix") must NOT match.
        let remix_plan = LyricsQueryPlan::from_track("Trơn - Huy Lee Remix", "Bình Gold");
        let other_same_remixer = score_lyrics_candidate(
            &remix_plan,
            226.0,
            "Đớ - Huy Lee Remix",
            "Bình Gold",
            Some(226.0),
            SyncPrecision::Line,
        );
        assert!(
            !candidate_passes_identity_gate(&other_same_remixer, &remix_plan),
            "shared remixer suffix must never match two different songs: {other_same_remixer:?}"
        );

        // Artist-first remix by an unrelated reupload channel ("Bình Gold - Trơn Remix" by
        // "Chill Music VN") MUST still match "Trơn Remix" by "Bình Gold".
        let reup_remix_plan =
            LyricsQueryPlan::from_track("Bình Gold - Trơn Remix", "Chill Music VN");
        let reup_remix_match = score_lyrics_candidate(
            &reup_remix_plan,
            208.0,
            "Trơn Remix",
            "Bình Gold",
            Some(208.0),
            SyncPrecision::Line,
        );
        assert!(
            candidate_passes_identity_gate(&reup_remix_match, &reup_remix_plan),
            "artist-first remix from reupload channel must remain matchable: {reup_remix_match:?}"
        );

        // Pipe-separated Vietnamese SoundCloud uploads ("Bình Gold | Bốc Bát Họ | Official MV").
        let pipe_plan =
            LyricsQueryPlan::from_track("Bình Gold | Bốc Bát Họ | Official MV", "Bình Gold");
        assert_eq!(
            pipe_plan.pairs[0],
            ("Bình Gold".to_string(), "Bốc Bát Họ".to_string())
        );
        let pipe_match = score_lyrics_candidate(
            &pipe_plan,
            233.0,
            "Bốc Bát Họ",
            "Bình Gold",
            Some(233.0),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(&pipe_match, &pipe_plan));
    }

    #[test]
    fn nfc_normalization_matches_decomposed_vietnamese_diacritics() {
        let nfd = "La\u{0323}c Tro\u{0302}i";
        let nfc = "Lạc Trôi";
        assert!((token_jaccard(nfd, nfc) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn candidate_scoring_prefers_matching_duration_and_version_over_wrong_edit() {
        let plan = LyricsQueryPlan::from_track(
            "Sơn Tùng M-TP - Lạc Trôi (Official Audio) prod. Triple D | HQ",
            "Reupload Channel",
        );
        let studio = score_lyrics_candidate(
            &plan,
            233.0,
            "Lạc Trôi",
            "Sơn Tùng M-TP",
            Some(233.5),
            SyncPrecision::Line,
        );
        let wrong_live = score_lyrics_candidate(
            &plan,
            233.0,
            "Lạc Trôi (Live Concert)",
            "Sơn Tùng M-TP",
            Some(260.0),
            SyncPrecision::Word,
        );
        assert!(studio.total > wrong_live.total + 80.0);
        assert!(studio.text_score > 140.0);

        let unrelated = score_lyrics_candidate(
            &plan,
            233.0,
            "Completely Different Song",
            "Unknown Person",
            Some(233.0),
            SyncPrecision::Syllable,
        );
        assert!(unrelated.text_score < 1.0);
    }

    #[test]
    fn continuous_duration_score_has_no_cliffs_and_tempo_mismatch_forces_plain() {
        for boundary in [2.0_f64, 5.0, 10.0, 15.0] {
            let below = continuous_duration_score(Some(boundary - 0.001), 1.0);
            let above = continuous_duration_score(Some(boundary + 0.001), 1.0);
            assert!(
                (below - above).abs() < 0.05,
                "cliff detected at {boundary}s: {below} vs {above}"
            );
        }

        // Tempo mismatch (Sped Up vs Studio) forces drift limit = 0.0 (plain lyrics fallback).
        let sped_plan = LyricsQueryPlan::from_track("Breakfast (Sped Up) - GDucky", "GDucky");
        let studio_cand = score_lyrics_candidate(
            &sped_plan,
            175.0,
            "Breakfast",
            "GDucky",
            Some(176.0),
            SyncPrecision::Line,
        );
        assert_eq!(
            synced_drift_limit_secs(&studio_cand, sped_plan.target_ver_flags),
            0.0
        );

        // Tempo mismatch (Slowed + Reverb vs Studio) also forces plain lyrics fallback.
        let slowed_plan =
            LyricsQueryPlan::from_track("Breakfast (Slowed + Reverb) - GDucky", "GDucky");
        let slowed_vs_studio = score_lyrics_candidate(
            &slowed_plan,
            235.0,
            "Breakfast",
            "GDucky",
            Some(235.0),
            SyncPrecision::Line,
        );
        assert_eq!(
            synced_drift_limit_secs(&slowed_vs_studio, slowed_plan.target_ver_flags),
            0.0
        );

        // Cover tracks allow matching the original song's lyrics without embedded-artist rejection.
        let cover_plan = LyricsQueryPlan::from_track(
            "Trăng Hoa Mây Mưa (Acoustic Cover) - Random Singer",
            "Random Singer",
        );
        let original_lyrics = score_lyrics_candidate(
            &cover_plan,
            194.0,
            "Trăng Hoa Mây Mưa",
            "Bình Gold",
            Some(195.0),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(
            &original_lyrics,
            &cover_plan
        ));

        // High-confidence studio+artist match gets 15s drift tolerance; lower-confidence gets 12s.
        let exact_plan = LyricsQueryPlan::from_track("Trăng Hoa Mây Mưa - Bình Gold", "Bình Gold");
        let exact_cand = score_lyrics_candidate(
            &exact_plan,
            194.0,
            "Trăng Hoa Mây Mưa",
            "Bình Gold",
            Some(207.5),
            SyncPrecision::Line,
        );
        assert_eq!(
            synced_drift_limit_secs(&exact_cand, exact_plan.target_ver_flags),
            15.0
        );

        // Multi-artist "x", bullet "•", Vietnamese "và", and 3+ slash credits all match cleanly.
        let collab_plan = LyricsQueryPlan::from_track("Ghé Qua - Dick x PC x Tofu", "Tofu");
        assert!(
            collab_plan
                .lrclib_structured
                .contains(&("Tofu".to_string(), "Ghé Qua".to_string())),
            "expected Tofu/Ghé Qua in {:?}",
            collab_plan.lrclib_structured
        );
        for catalog_artist in [
            "TaynguyenSound feat. Dick, Tofu & PC",
            "PC/Dick/Tofu/TaynguyenSound",
            "TaynguyenSound • Tofu • PC",
            "PC, Dick và tofutns",
        ] {
            let cand = score_lyrics_candidate(
                &collab_plan,
                237.0,
                "Ghé Qua",
                catalog_artist,
                Some(237.0),
                SyncPrecision::Line,
            );
            assert!(
                candidate_passes_identity_gate(&cand, &collab_plan),
                "Ghé Qua should match catalog artist {catalog_artist:?}, got {cand:?}"
            );
        }

        // Short exact single-artist names ("IU", "Đen", "Vũ") match inside multi-artist catalogs,
        // while generic tags ("DJ") stay blocked; 6-letter two-word "Bad Guy" is Moderate.
        assert_eq!(title_specificity("Bad Guy"), TitleSpecificity::Moderate);
        let iu_plan = LyricsQueryPlan::from_track("Stay", "IU");
        let iu_hit = score_lyrics_candidate(
            &iu_plan,
            180.0,
            "Stay",
            "IU, RM, V",
            Some(180.0),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(&iu_hit, &iu_plan));
        assert!(artist_similarity("DJ", "DJ, Random Artist") < 0.45);

        // Slash dual-title ("Heaven / Hell" by "Nova") matches intact catalog title cleanly.
        let slash_plan = LyricsQueryPlan::from_track("Heaven / Hell", "Nova");
        let slash_hit = score_lyrics_candidate(
            &slash_plan,
            210.0,
            "Heaven / Hell",
            "Nova",
            Some(210.0),
            SyncPrecision::Line,
        );
        assert!(candidate_passes_identity_gate(&slash_hit, &slash_plan));

        // Timestamp span sanity catches oversized LyricsPlus responses when cand_dur is None,
        // respects high-confidence 15s drift tolerance, and rejects NaN timestamps.
        let normal_lines = vec![
            dummy_line(15.0, "Line 1"),
            dummy_line(45.0, "Line 2"),
            dummy_line(120.0, "Line 3"),
            dummy_line(190.0, "Line 4"),
        ];
        assert!(synced_lines_fit_track_duration(&normal_lines, 206.0, 12.0));
        assert!(!synced_lines_fit_track_duration(&normal_lines, 160.0, 12.0));
        assert!(synced_lines_fit_track_duration(&normal_lines, 180.0, 15.0));

        let mut nan_lines = normal_lines.clone();
        nan_lines[0].time_secs = f64::NAN;
        assert!(!synced_lines_fit_track_duration(&nan_lines, 206.0, 12.0));

        // Too few lines on a 3-minute song is rejected as incomplete/placeholder.
        let stub = vec![dummy_line(5.0, "Only one line"), dummy_line(10.0, "Two")];
        assert!(!synced_lines_fit_track_duration(&stub, 200.0, 12.0));
    }
}
