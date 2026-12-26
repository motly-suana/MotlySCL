// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Structured SoundCloud lyrics query planner: primary separator splitting, orientation
//! disambiguation, LRCLIB structured/fallback query generation, and grounded `Lyrics.ovh` pairs.

use crate::artist_names::normalize_artist_compact;

use super::normalize::{artist_similarity, title_specificity, TitleSpecificity};
use super::sanitize::{
    clean_artist_channel, clean_single_segment, compact_stylized_artist, detect_version_flags,
    extract_and_strip_brackets, extract_inline_feat_artists, is_subtitle_or_edition_segment,
    push_unique_str, split_all_primary_segments, split_artist_credits, strip_soundcloud_noise,
    PRIMARY_SEPARATORS,
};

/// Structured lookup plan computed once per SoundCloud track and shared across all providers.
#[derive(Debug, Clone)]
pub struct LyricsQueryPlan {
    /// Ordered `(artist, title)` lookup pairs for exact/structured APIs and candidate scoring.
    pub pairs: Vec<(String, String)>,
    /// All artist strings extracted from raw title (dash side, brackets, feat.) + raw artist.
    pub artist_hints: Vec<String>,
    /// True when the raw title explicitly embeds a performer name (e.g. `"Breakfast - GDucky"`
    /// or `"Trăng Hoa Mây Mưa - Bình Gold"`, NOT an edition/subtitle like `"- Huy Lee Remix"`).
    pub has_explicit_embedded_artist: bool,
    /// Deduplicated `(artist, title)` pairs for LRCLIB `/api/v2/search?track_name=...&artist_name=...`.
    pub lrclib_structured: Vec<(String, String)>,
    /// Deduplicated free-text `?q=` queries for LRCLIB fallback (never bare generic single words).
    pub lrclib_fallback_queries: Vec<String>,
    /// Grounded `(artist, title)` pairs safe for metadata-less plain providers (`Lyrics.ovh`).
    pub ovh_pairs: Vec<(String, String)>,
    /// Edition/version flags detected from the raw title before bracket stripping.
    pub target_ver_flags: u16,
}

fn push_unique_pair(pairs: &mut Vec<(String, String)>, artist: String, title: String) {
    let a = artist.trim();
    let t = title.trim();
    if t.is_empty() {
        return;
    }
    if !pairs
        .iter()
        .any(|(ea, et)| ea.eq_ignore_ascii_case(a) && et.eq_ignore_ascii_case(t))
    {
        pairs.push((a.to_string(), t.to_string()));
    }
}

pub(crate) fn split_title_dash(s: &str) -> Option<(&str, &str)> {
    let mut best: Option<(usize, usize)> = None;
    for sep in PRIMARY_SEPARATORS {
        if let Some(idx) = s.find(sep) {
            if best.is_none_or(|(b_idx, _)| idx < b_idx) {
                best = Some((idx, sep.len()));
            }
        }
    }
    let (idx, sep_len) = best?;
    let left = s[..idx].trim();
    let right = s[idx + sep_len..].trim();
    if left.is_empty() || right.is_empty() {
        None
    } else {
        Some((left, right))
    }
}

/// Splits a cleaned title using spaced primary separators first, then falls back to guarded
/// `" by "` or single no-space `'-'` ONLY when one side matches `artist_hint` (protecting
/// `"Stand by Me"`, `"Sơn Tùng M-TP"`, `"AC/DC"`, and `"G-Ducky"` from false splits).
fn split_title_smart<'a>(s: &'a str, artist_hint: &str) -> Option<(&'a str, &'a str)> {
    if let Some(pair) = split_title_dash(s) {
        return Some(pair);
    }
    if artist_hint.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(idx) = lower.rfind(" by ") {
        if s.is_char_boundary(idx) && s.is_char_boundary(idx + 4) {
            let left = s[..idx].trim();
            let right = s[idx + 4..].trim();
            if !left.is_empty()
                && !right.is_empty()
                && artist_similarity(right, artist_hint) >= 0.65
            {
                return Some((left, right));
            }
        }
    }
    if s.matches('-').count() == 1 {
        if let Some((l, r)) = s.split_once('-') {
            let left = l.trim();
            let right = r.trim();
            let left_ok = left.chars().filter(|c| c.is_alphanumeric()).count() >= 2;
            let right_ok = right.chars().filter(|c| c.is_alphanumeric()).count() >= 2;
            if left_ok
                && right_ok
                && (artist_similarity(left, artist_hint) >= 0.70
                    || artist_similarity(right, artist_hint) >= 0.70)
            {
                return Some((left, right));
            }
        }
    }
    None
}

/// Returns the most distinctive individual artist segment from a multi-artist credit string
/// (preferring segments with the longest compact key; e.g. `"DH,G,Ducky,Minh"` -> `"GDucky"`).
fn pick_most_distinctive_artist_credit(raw: &str) -> Option<String> {
    let credits = split_artist_credits(raw);
    if credits.len() <= 1 {
        return None;
    }
    credits
        .into_iter()
        .max_by_key(|c| normalize_artist_compact(c).chars().count())
}

fn push_artist_variants_for_title(pairs: &mut Vec<(String, String)>, artist: &str, title: &str) {
    let a = artist.trim();
    let t = title.trim();
    if t.is_empty() {
        return;
    }
    if !a.is_empty() {
        push_unique_pair(pairs, a.to_string(), t.to_string());
        if let Some(compact) = compact_stylized_artist(a) {
            push_unique_pair(pairs, compact, t.to_string());
        }
        if let Some(best_credit) = pick_most_distinctive_artist_credit(a) {
            push_unique_pair(pairs, best_credit.clone(), t.to_string());
            if let Some(compact) = compact_stylized_artist(&best_credit) {
                push_unique_pair(pairs, compact, t.to_string());
            }
        }
    } else {
        push_unique_pair(pairs, String::new(), t.to_string());
    }
}

struct BuiltQueries {
    structured: Vec<(String, String)>,
    fallback: Vec<String>,
    ovh: Vec<(String, String)>,
}

fn build_plan_queries(
    pairs: &[(String, String)],
    stripped: &str,
    q_artist: &str,
    primary_artist: &str,
    ambiguous_dash: bool,
    has_split_separator: bool,
) -> BuiltQueries {
    // 1. Structured LRCLIB pairs (`track_name` + `artist_name`).
    //    Promote distinctive individual artists extracted from dense multi-artist dumps (such as
    //    no-space comma lists `"DH,G,Ducky,Minh"` or 3+ artist collabs) so call #1 hits directly.
    let mut structured: Vec<(String, String)> = Vec::with_capacity(6);
    for (a, t) in pairs {
        if a.is_empty() || t.is_empty() {
            continue;
        }
        let is_dense_multi =
            split_artist_credits(a).len() >= 3 || (a.contains(',') && !a.contains(", "));
        if is_dense_multi {
            if let Some(best_credit) = pick_most_distinctive_artist_credit(a) {
                if best_credit.chars().count() >= 4 {
                    push_unique_pair(&mut structured, best_credit.clone(), t.clone());
                    if let Some(compact) = compact_stylized_artist(&best_credit) {
                        push_unique_pair(&mut structured, compact, t.clone());
                    }
                }
            }
        }
    }
    for (a, t) in pairs {
        if a.is_empty() || t.is_empty() {
            continue;
        }
        push_unique_pair(&mut structured, a.clone(), t.clone());
        if let Some(compact) = compact_stylized_artist(a) {
            push_unique_pair(&mut structured, compact, t.clone());
        }
        if let Some(best_credit) = pick_most_distinctive_artist_credit(a) {
            if best_credit.chars().count() >= 4 {
                push_unique_pair(&mut structured, best_credit.clone(), t.clone());
                if let Some(compact) = compact_stylized_artist(&best_credit) {
                    push_unique_pair(&mut structured, compact, t.clone());
                }
            }
        }
    }

    // 2. Fallback free-text LRCLIB `?q=` queries: NEVER emit an artist-only query for ambiguous
    //    dashed titles, and NEVER emit a bare generic/single-word title query (e.g. `?q=Breakfast`).
    let mut fallback: Vec<String> = Vec::with_capacity(4);
    let mut push_q = |cand: &str| {
        let trimmed = cand.trim();
        if !trimmed.is_empty() && !fallback.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
            fallback.push(trimmed.to_string());
        }
    };

    if ambiguous_dash {
        if let Some((left, right)) = split_title_dash(stripped) {
            if let Some(best_r) = pick_most_distinctive_artist_credit(right) {
                push_q(&format!("{best_r} {left}"));
            } else if let Some(compact_r) = compact_stylized_artist(right) {
                push_q(&format!("{compact_r} {left}"));
            } else if let Some(compact_l) = compact_stylized_artist(left) {
                push_q(&format!("{compact_l} {right}"));
            }
            push_q(&format!("{left} {right}"));
        }
        if !stripped.is_empty() {
            push_q(stripped);
        }
    } else {
        for (a, t) in pairs.iter().take(2) {
            if !a.is_empty() {
                if let Some(compact) = compact_stylized_artist(a) {
                    push_q(&format!("{compact} {t}"));
                }
                push_q(&format!("{a} {t}"));
            }
            if title_specificity(t) != TitleSpecificity::Generic {
                push_q(t);
            }
        }
        if !stripped.is_empty()
            && !q_artist.is_empty()
            && title_specificity(stripped) != TitleSpecificity::Generic
        {
            push_q(stripped);
        }
    }

    // 3. Grounded pairs for metadata-less Lyrics.ovh (skip ungrounded uploader pairs on
    //    ambiguous dashes, and skip inferred edition-only segments placed in the title slot
    //    when the track title was split on a separator, while preserving standalone titles
    //    such as `"Intro"`, `"Outro"`, or `"Demo"`).
    let mut ovh: Vec<(String, String)> = Vec::with_capacity(3);
    for (a, t) in structured.iter().take(4) {
        if a.is_empty()
            || t.is_empty()
            || (has_split_separator && is_subtitle_or_edition_segment(t))
        {
            continue;
        }
        let is_uploader = a.eq_ignore_ascii_case(q_artist)
            || (!primary_artist.is_empty() && a.eq_ignore_ascii_case(primary_artist));
        if ambiguous_dash && is_uploader {
            continue;
        }
        push_unique_pair(&mut ovh, a.clone(), t.clone());
    }

    BuiltQueries {
        structured,
        fallback,
        ovh,
    }
}

impl LyricsQueryPlan {
    /// Builds a complete SoundCloud lyrics lookup plan from raw SoundCloud track metadata.
    pub fn from_track(raw_title: &str, raw_artist: &str) -> Self {
        let target_ver_flags = detect_version_flags(raw_title);
        let bracket_info = extract_and_strip_brackets(raw_title);
        let stripped = strip_soundcloud_noise(raw_title);
        let q_artist = clean_artist_channel(raw_artist);

        let mut artist_hints: Vec<String> = Vec::new();
        if !q_artist.is_empty() {
            push_unique_str(&mut artist_hints, &q_artist);
            for c in split_artist_credits(&q_artist) {
                push_unique_str(&mut artist_hints, &c);
            }
        }
        for ba in &bracket_info.bracket_artists {
            push_unique_str(&mut artist_hints, ba);
            for c in split_artist_credits(ba) {
                push_unique_str(&mut artist_hints, &c);
            }
        }
        for fa in &bracket_info.feat_artists {
            push_unique_str(&mut artist_hints, fa);
        }
        for seg in split_all_primary_segments(&bracket_info.stripped) {
            for fa in extract_inline_feat_artists(seg) {
                push_unique_str(&mut artist_hints, &fa);
            }
        }

        let primary_artist = split_artist_credits(&q_artist)
            .into_iter()
            .next()
            .filter(|p| p.chars().count() >= 2)
            .unwrap_or_else(|| q_artist.clone());

        let mut pairs: Vec<(String, String)> = Vec::with_capacity(6);
        let mut has_explicit_embedded_artist = false;
        let mut ambiguous_dash = false;
        let mut has_split_separator = false;

        if let Some((left, right)) = split_title_smart(&stripped, &q_artist) {
            has_split_separator = true;
            let left_is_artist = !q_artist.is_empty() && artist_similarity(left, &q_artist) >= 0.5;
            let right_is_artist =
                !q_artist.is_empty() && artist_similarity(right, &q_artist) >= 0.5;

            if right_is_artist && !left_is_artist {
                has_explicit_embedded_artist = true;
                push_unique_str(&mut artist_hints, right);
                push_artist_variants_for_title(&mut pairs, right, left);
                push_artist_variants_for_title(&mut pairs, &q_artist, left);
                if !primary_artist.is_empty() {
                    push_unique_pair(&mut pairs, primary_artist.clone(), left.to_string());
                }
            } else if left_is_artist && !right_is_artist {
                has_explicit_embedded_artist = true;
                push_unique_str(&mut artist_hints, left);
                push_artist_variants_for_title(&mut pairs, left, right);
                push_artist_variants_for_title(&mut pairs, &q_artist, right);
                if !primary_artist.is_empty() {
                    push_unique_pair(&mut pairs, primary_artist.clone(), right.to_string());
                }
            } else if !left_is_artist && !right_is_artist && is_subtitle_or_edition_segment(right) {
                push_artist_variants_for_title(&mut pairs, &q_artist, left);
                push_artist_variants_for_title(&mut pairs, left, right);
                push_unique_pair(&mut pairs, q_artist.clone(), stripped.clone());
                if !primary_artist.is_empty() {
                    push_unique_pair(&mut pairs, primary_artist.clone(), left.to_string());
                }
            } else {
                ambiguous_dash = true;
                has_explicit_embedded_artist = true;
                push_unique_str(&mut artist_hints, left);
                push_unique_str(&mut artist_hints, right);
                for c in split_artist_credits(left) {
                    push_unique_str(&mut artist_hints, &c);
                }
                for c in split_artist_credits(right) {
                    push_unique_str(&mut artist_hints, &c);
                }

                // When the raw title used a non-dash separator (`" / "`, `" // "`, `" ~ "`, etc.)
                // and neither side matches `q_artist`, keep the intact whole-title interpretation
                // (`"Heaven / Hell"` by `"Nova"`) alongside the split interpretations.
                let used_alt_sep = bracket_info.stripped.contains(" / ")
                    || bracket_info.stripped.contains(" // ")
                    || bracket_info.stripped.contains(" ~ ");
                if used_alt_sep && !q_artist.is_empty() {
                    let intact = clean_single_segment(&bracket_info.stripped);
                    if !intact.is_empty() {
                        push_unique_pair(&mut pairs, q_artist.clone(), intact);
                    }
                }

                push_unique_pair(&mut pairs, left.to_string(), right.to_string());
                push_unique_pair(&mut pairs, right.to_string(), left.to_string());
                if let Some(compact_l) = compact_stylized_artist(left) {
                    push_unique_pair(&mut pairs, compact_l, right.to_string());
                }
                if let Some(compact_r) = compact_stylized_artist(right) {
                    push_unique_pair(&mut pairs, compact_r, left.to_string());
                }
                if let Some(best_r) = pick_most_distinctive_artist_credit(right) {
                    push_unique_pair(&mut pairs, best_r, left.to_string());
                }
                if let Some(best_l) = pick_most_distinctive_artist_credit(left) {
                    push_unique_pair(&mut pairs, best_l, right.to_string());
                }
                push_unique_pair(&mut pairs, q_artist.clone(), right.to_string());
                if !primary_artist.is_empty() {
                    push_unique_pair(&mut pairs, primary_artist.clone(), right.to_string());
                }
            }
        } else {
            let q_title = if stripped.is_empty() {
                raw_title.trim().to_string()
            } else {
                stripped.clone()
            };

            for ba in &bracket_info.bracket_artists {
                push_artist_variants_for_title(&mut pairs, ba, &q_title);
            }
            push_artist_variants_for_title(&mut pairs, &q_artist, &q_title);
            if !primary_artist.is_empty() {
                push_unique_pair(&mut pairs, primary_artist.clone(), q_title.clone());
            }
            for fa in &bracket_info.feat_artists {
                push_artist_variants_for_title(&mut pairs, fa, &q_title);
            }
        }

        let built = build_plan_queries(
            &pairs,
            &stripped,
            &q_artist,
            &primary_artist,
            ambiguous_dash,
            has_split_separator,
        );

        Self {
            pairs,
            artist_hints,
            has_explicit_embedded_artist,
            lrclib_structured: built.structured,
            lrclib_fallback_queries: built.fallback,
            ovh_pairs: built.ovh,
            target_ver_flags,
        }
    }
}

#[cfg(test)]
pub(crate) fn extract_artist_title_pairs(
    raw_title: &str,
    raw_artist: &str,
) -> Vec<(String, String)> {
    LyricsQueryPlan::from_track(raw_title, raw_artist).pairs
}

#[cfg(test)]
pub(crate) fn build_lrclib_search_queries(
    _pairs: &[(String, String)],
    raw_title: &str,
    raw_artist: &str,
) -> Vec<String> {
    LyricsQueryPlan::from_track(raw_title, raw_artist).lrclib_fallback_queries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean_title(raw: &str) -> String {
        let mut s = strip_soundcloud_noise(raw);
        if let Some((_, right)) = split_title_dash(&s) {
            s = right.to_string();
        }
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn clean_title_handles_multibyte_cjk_brackets_without_panic() {
        assert_eq!(
            clean_title("YOASOBI - 夜に駆ける 【Official Music Video】 (2020)"),
            "夜に駆ける"
        );
        assert_eq!(clean_title("Track [Remix] 【HQ】"), "Track");
    }

    #[test]
    fn extract_artist_title_pairs_prefers_embedded_artist_on_soundcloud_uploads() {
        let pairs = extract_artist_title_pairs(
            "Sơn Tùng M-TP - Lạc Trôi (Official Audio)",
            "Chill Music Channel",
        );
        assert_eq!(
            pairs[0],
            ("Sơn Tùng M-TP".to_string(), "Lạc Trôi".to_string())
        );
        assert_eq!(
            pairs[1],
            ("Lạc Trôi".to_string(), "Sơn Tùng M-TP".to_string())
        );
        assert!(pairs.contains(&("Chill Music Channel".to_string(), "Lạc Trôi".to_string())));
    }

    #[test]
    fn bracket_artist_and_separator_first_cleaning_preserve_gducky() {
        let p_paren = LyricsQueryPlan::from_track("Breakfast (GDucky)", "Chill Music VN");
        assert_eq!(
            p_paren.lrclib_structured[0],
            ("GDucky".to_string(), "Breakfast".to_string())
        );

        let p_sq = LyricsQueryPlan::from_track("Breakfast [Gducky]", "Chill Music VN");
        assert_eq!(
            p_sq.lrclib_structured[0],
            ("Gducky".to_string(), "Breakfast".to_string())
        );

        let p_ft = LyricsQueryPlan::from_track("Breakfast ft. Minh - GDucky", "Reupload VN");
        assert!(
            p_ft.lrclib_structured
                .contains(&("GDucky".to_string(), "Breakfast".to_string())),
            "expected GDucky/Breakfast in {:?}",
            p_ft.lrclib_structured
        );

        let p_prod = LyricsQueryPlan::from_track("Breakfast prod. 1517 - GDucky", "Reupload VN");
        assert!(
            p_prod
                .lrclib_structured
                .contains(&("GDucky".to_string(), "Breakfast".to_string())),
            "expected GDucky/Breakfast in {:?}",
            p_prod.lrclib_structured
        );

        let p_hyph = LyricsQueryPlan::from_track("Breakfast - G-Ducky", "Reupload VN");
        assert!(
            p_hyph
                .lrclib_structured
                .contains(&("GDucky".to_string(), "Breakfast".to_string())),
            "expected compact GDucky in {:?}",
            p_hyph.lrclib_structured
        );

        let p_multi =
            LyricsQueryPlan::from_track("Breakfast - DH,G,Ducky,Minh. ig :nam08.28", "nam08.28");
        assert_eq!(
            p_multi.lrclib_structured[0],
            ("GDucky".to_string(), "Breakfast".to_string()),
            "expected merged GDucky first in {:?}",
            p_multi.lrclib_structured
        );

        let p_three_seg =
            LyricsQueryPlan::from_track("GDucky - Breakfast - Official Audio", "Reupload VN");
        assert!(p_three_seg
            .lrclib_structured
            .contains(&("GDucky".to_string(), "Breakfast".to_string())));
    }

    #[test]
    fn bare_generic_single_word_query_is_never_emitted() {
        let plan = LyricsQueryPlan::from_track("Breakfast", "Chill Music VN");
        assert!(
            !plan
                .lrclib_fallback_queries
                .iter()
                .any(|q| q.eq_ignore_ascii_case("Breakfast")),
            "bare single-word query must never be emitted: {:?}",
            plan.lrclib_fallback_queries
        );

        let distinctive = LyricsQueryPlan::from_track("Trăng Hoa Mây Mưa", "Chill Music VN");
        assert!(
            distinctive
                .lrclib_fallback_queries
                .iter()
                .any(|q| q == "Trăng Hoa Mây Mưa"),
            "distinctive reupload title should retain bare fallback query: {:?}",
            distinctive.lrclib_fallback_queries
        );
    }

    #[test]
    fn protected_titles_and_artists_are_never_corrupted() {
        let stand = LyricsQueryPlan::from_track("Stand by Me", "Ben E. King");
        assert_eq!(
            stand.pairs[0],
            ("Ben E. King".to_string(), "Stand by Me".to_string())
        );

        let by_gducky = LyricsQueryPlan::from_track("Breakfast by GDucky", "GDucky");
        assert_eq!(
            by_gducky.pairs[0],
            ("GDucky".to_string(), "Breakfast".to_string())
        );

        let hige = LyricsQueryPlan::from_track("Pretender", "Official HIGE DANdism");
        assert_eq!(
            hige.pairs[0],
            ("Official HIGE DANdism".to_string(), "Pretender".to_string())
        );

        assert_eq!(clean_artist_channel("GDucky - Topic"), "GDucky");
        assert_eq!(clean_artist_channel("GDucky Official"), "GDucky");
        assert_eq!(clean_artist_channel("FleurEastVEVO"), "FleurEast");

        let acdc = LyricsQueryPlan::from_track("AC/DC - Back In Black", "AC/DC");
        assert_eq!(
            acdc.pairs[0],
            ("AC/DC".to_string(), "Back In Black".to_string())
        );

        let ewf =
            LyricsQueryPlan::from_track("Earth, Wind & Fire - September", "Earth, Wind & Fire");
        assert_eq!(
            ewf.pairs[0],
            ("Earth, Wind & Fire".to_string(), "September".to_string())
        );
        assert_eq!(
            ewf.lrclib_structured[0],
            ("Earth, Wind & Fire".to_string(), "September".to_string())
        );
        assert_eq!(
            ewf.ovh_pairs[0],
            ("Earth, Wind & Fire".to_string(), "September".to_string())
        );

        // Nested brackets must not leave dangling `)` and dotted version tags are not artists.
        let nested = LyricsQueryPlan::from_track("Song (feat. Artist (Remix))", "Main Artist");
        assert_eq!(
            nested.pairs[0],
            ("Main Artist".to_string(), "Song".to_string())
        );
        let ver_tag =
            LyricsQueryPlan::from_track("Pretender (Japanese Ver.)", "Official HIGE DANdism");
        assert_eq!(
            ver_tag.lrclib_structured[0],
            ("Official HIGE DANdism".to_string(), "Pretender".to_string())
        );

        // Slash dual-title ("Heaven / Hell" by "Nova") retains intact whole-title pair.
        let slash_title = LyricsQueryPlan::from_track("Heaven / Hell", "Nova");
        assert_eq!(
            slash_title.pairs[0],
            ("Nova".to_string(), "Heaven / Hell".to_string())
        );

        // Standalone titles like "Intro" / "Outro" / "Demo" remain grounded in `ovh_pairs`.
        let standalone_intro = LyricsQueryPlan::from_track("Intro", "Example Artist");
        assert_eq!(
            standalone_intro.ovh_pairs,
            vec![("Example Artist".to_string(), "Intro".to_string())]
        );
    }

    #[test]
    fn detect_version_flags_respects_word_boundaries() {
        assert_eq!(detect_version_flags("Alive"), 0);
        assert_eq!(detect_version_flags("Discover & Undercover Backflip"), 0);
        assert_ne!(detect_version_flags("Alive (Live)"), 0);
        assert_ne!(detect_version_flags("Hello [Piano Cover]"), 0);
        assert_ne!(detect_version_flags("Song (VIP Flip)"), 0);
        assert_ne!(detect_version_flags("Song (Piano Version)"), 0);
        assert_ne!(detect_version_flags("Song (Fast Version)"), 0);
    }
}
