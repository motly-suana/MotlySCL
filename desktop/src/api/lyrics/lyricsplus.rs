// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! LyricsPlus (KPOE `/v2/lyrics/get`) JSON parser.
//!
//! Normalizes syllable-level karaoke timings, line-level and syllable-level background vocals
//! (`is_background`), duet voice slots (`SINGER_PRIMARY`, `SINGER_OPPOSITE`, `SINGER_BOTH`),
//! parent-child ordering between lead lines and their backing vocals, and leading/trailing
//! studio credit cleanup.

use serde::{Deserialize, Deserializer};

use super::parsers::{
    detect_word_precision, strip_boundary_credits, MAX_LINE_DURATION_SECS, MAX_PARSED_LYRIC_LINES,
    MAX_WORDS_PER_LINE, MAX_WORD_DURATION_SECS,
};
use super::{
    LyricLine, LyricWord, SyncPrecision, MAX_LYRICS_BYTES, SINGER_BOTH, SINGER_OPPOSITE,
    SINGER_PRIMARY,
};

#[derive(Debug, Clone, Default)]
pub struct ParsedLyricsPlus {
    pub lines: Vec<LyricLine>,
    pub precision: SyncPrecision,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration_secs: Option<f64>,
}

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusResponse {
    #[serde(deserialize_with = "null_as_default")]
    metadata: LyricsPlusMetadata,
    #[serde(deserialize_with = "null_as_default")]
    lyrics: Vec<LyricsPlusLine>,
    #[serde(deserialize_with = "null_as_default")]
    processing_time: LyricsPlusProcessingTime,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusMetadata {
    title: Option<String>,
    artist: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusProcessingTime {
    selected_song_metadata: Option<LyricsPlusSelectedSong>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusSelectedSong {
    title: Option<String>,
    artist: Option<String>,
    duration: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusLine {
    time: Option<f64>,
    duration: Option<f64>,
    text: Option<String>,
    #[serde(rename = "isBackground", deserialize_with = "null_as_default")]
    is_background: bool,
    #[serde(rename = "oppositeAligned")]
    opposite_aligned: Option<bool>,
    #[serde(deserialize_with = "null_as_default")]
    syllabus: Vec<LyricsPlusSyllable>,
    #[serde(deserialize_with = "null_as_default")]
    element: LyricsPlusElement,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusSyllable {
    time: Option<f64>,
    duration: Option<f64>,
    text: Option<String>,
    #[serde(rename = "isBackground", deserialize_with = "null_as_default")]
    is_background: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsPlusElement {
    singer: Option<String>,
    #[serde(rename = "isBackground", deserialize_with = "null_as_default")]
    is_background: bool,
    #[serde(rename = "oppositeAligned")]
    opposite_aligned: Option<bool>,
}

fn map_singer_id(raw: Option<&str>, opposite_aligned: bool) -> Option<u8> {
    let Some(raw_str) = raw else {
        return opposite_aligned.then_some(SINGER_OPPOSITE);
    };
    let s = raw_str.trim().to_ascii_lowercase();
    if s.is_empty() {
        return opposite_aligned.then_some(SINGER_OPPOSITE);
    }
    match s.as_str() {
        "v1000" | "group" | "all" | "both" => Some(SINGER_BOTH),
        "v1" | "1" => Some(if opposite_aligned {
            SINGER_OPPOSITE
        } else {
            SINGER_PRIMARY
        }),
        "v2" | "2" => Some(SINGER_OPPOSITE),
        _ => {
            let digits: String = s.chars().filter(char::is_ascii_digit).collect();
            match digits.parse::<u32>().ok() {
                Some(n) if n >= 100 => Some(SINGER_BOTH),
                Some(n) if n > 0 && n.is_multiple_of(2) => Some(SINGER_OPPOSITE),
                Some(n) if n > 0 => Some(if opposite_aligned {
                    SINGER_OPPOSITE
                } else {
                    SINGER_PRIMARY
                }),
                _ => opposite_aligned.then_some(SINGER_OPPOSITE),
            }
        }
    }
}

/// Maps an explicit voice tag (e.g. `v1`, `v2`, `v1000`) to a normalized singer slot.
pub(crate) fn parse_singer_tag(raw: &str) -> Option<u8> {
    map_singer_id(Some(raw), false)
}

fn is_closing_punct(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']' | '\'' | '\u{2019}'
    )
}

fn non_empty_trimmed(opt: Option<String>) -> Option<String> {
    opt.and_then(|s| {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_string())
    })
}

fn build_lyricsplus_segment(
    sylls: &[(&LyricsPlusSyllable, bool)],
    fallback_start_ms: f64,
    fallback_dur_ms: Option<f64>,
    is_background: bool,
    singer: Option<u8>,
) -> Option<LyricLine> {
    // Strip leading/trailing whitespace-only syllables BEFORE timing accumulation so stray
    // space tokens never distort `min_start` or linger as unmatched `LyricWord`s.
    let first_non_ws = sylls
        .iter()
        .position(|(s, _)| s.text.as_deref().is_some_and(|t| !t.trim().is_empty()))?;
    let last_non_ws = sylls
        .iter()
        .rposition(|(s, _)| s.text.as_deref().is_some_and(|t| !t.trim().is_empty()))?;
    let active_sylls = &sylls[first_non_ws..=last_non_ws];

    let mut words: Vec<LyricWord> = Vec::with_capacity(active_sylls.len().min(MAX_WORDS_PER_LINE));
    let mut full_text = String::new();
    let mut pending_prefix = String::new();
    let mut min_start = f64::INFINITY;
    let mut max_end = 0.0_f64;
    let mut exceeded_word_cap = false;

    for &(s, space_before) in active_sylls {
        let Some(ref raw_txt) = s.text else {
            continue;
        };
        if raw_txt.is_empty() {
            continue;
        }
        if space_before
            && !full_text.is_empty()
            && !full_text.ends_with(char::is_whitespace)
            && !raw_txt.starts_with(char::is_whitespace)
            && !raw_txt.starts_with(is_closing_punct)
        {
            full_text.push(' ');
            if !exceeded_word_cap {
                if let Some(last) = words.last_mut() {
                    last.text.push(' ');
                } else {
                    pending_prefix.push(' ');
                }
            }
        }
        let Some(start_ms) = s.time.filter(|t| t.is_finite() && *t >= 0.0) else {
            full_text.push_str(raw_txt);
            if !exceeded_word_cap {
                if let Some(last) = words.last_mut() {
                    last.text.push_str(raw_txt);
                } else {
                    pending_prefix.push_str(raw_txt);
                }
            }
            continue;
        };
        let dur_ms = s
            .duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(280.0);
        let t_s = start_ms / 1000.0;
        let d_s = (dur_ms / 1000.0).clamp(0.04, MAX_WORD_DURATION_SECS);
        min_start = min_start.min(t_s);
        max_end = max_end.max(t_s + d_s);
        full_text.push_str(raw_txt);
        if exceeded_word_cap || words.len() >= MAX_WORDS_PER_LINE {
            exceeded_word_cap = true;
            continue;
        }
        let word_text = if pending_prefix.is_empty() {
            raw_txt.clone()
        } else {
            let mut combined = std::mem::take(&mut pending_prefix);
            combined.push_str(raw_txt);
            combined
        };
        words.push(LyricWord {
            time_secs: t_s,
            duration_secs: d_s,
            text: word_text,
        });
    }

    if exceeded_word_cap {
        // Retain complete text and line timing as a clean line-timed fallback rather than
        // truncating lyrics or desynchronizing word-level karaoke past MAX_WORDS_PER_LINE.
        words.clear();
    }

    let trimmed = full_text.trim().to_string();
    if trimmed.is_empty() {
        return None;
    }

    // Trim boundary whitespace from boundary words safely without UTF-8 slicing bugs.
    while let Some(first) = words.first_mut() {
        let t = first.text.trim_start();
        if t.is_empty() {
            words.remove(0);
        } else {
            if t.len() != first.text.len() {
                first.text = t.to_string();
            }
            break;
        }
    }
    while let Some(last) = words.last_mut() {
        let t = last.text.trim_end();
        if t.is_empty() {
            words.pop();
        } else {
            if t.len() != last.text.len() {
                last.text = t.to_string();
            }
            break;
        }
    }

    let time_secs = if min_start.is_finite() {
        min_start
    } else {
        (fallback_start_ms / 1000.0).max(0.0)
    };
    let end_secs = if max_end > time_secs + 0.04 {
        // Real timed syllables already clamp each individual syllable to `MAX_WORD_DURATION_SECS`,
        // so preserve legitimate long multi-syllable lines without truncating before the last syllable.
        Some(max_end)
    } else {
        fallback_dur_ms
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| time_secs + (d / 1000.0).min(MAX_LINE_DURATION_SECS))
    };

    Some(LyricLine {
        time_secs,
        end_secs,
        text: trimmed,
        words,
        is_background,
        singer,
    })
}

struct EmittedEntry {
    anchor_time: f64,
    item_idx: usize,
    sub_rank: usize,
    line: LyricLine,
}

/// Parses a LyricsPlus (KPOE `/v2/lyrics/get`) JSON payload into normalized `LyricLine`s
/// with syllable-level karaoke timings, separated background vocals (`is_background`), and
/// duet voice slots (`singer`).
pub fn parse_lyricsplus_json(bytes: &[u8]) -> Result<ParsedLyricsPlus, String> {
    if bytes.len() > MAX_LYRICS_BYTES {
        return Err("LyricsPlus response exceeded maximum allowed size".to_string());
    }
    let resp: LyricsPlusResponse =
        serde_json::from_slice(bytes).map_err(|e| format!("LyricsPlus JSON parse error: {e}"))?;

    let mut emitted: Vec<EmittedEntry> =
        Vec::with_capacity(resp.lyrics.len().min(MAX_PARSED_LYRIC_LINES));
    for (item_idx, item) in resp.lyrics.iter().enumerate() {
        if emitted.len() >= MAX_PARSED_LYRIC_LINES {
            break;
        }
        let Some(line_start_ms) = item.time.filter(|t| t.is_finite() && *t >= 0.0) else {
            continue;
        };
        let line_is_bg = item.is_background || item.element.is_background;
        let opposite_aligned = item.opposite_aligned.unwrap_or(false)
            || item.element.opposite_aligned.unwrap_or(false);
        let singer = map_singer_id(item.element.singer.as_deref(), opposite_aligned);

        if line_is_bg {
            if !item.syllabus.is_empty() {
                let all: Vec<(&LyricsPlusSyllable, bool)> =
                    item.syllabus.iter().map(|s| (s, false)).collect();
                if let Some(seg) =
                    build_lyricsplus_segment(&all, line_start_ms, item.duration, true, singer)
                {
                    emitted.push(EmittedEntry {
                        anchor_time: seg.time_secs,
                        item_idx,
                        sub_rank: 0,
                        line: seg,
                    });
                    continue;
                }
            }
        } else if !item.syllabus.is_empty() {
            let mut lead: Vec<(&LyricsPlusSyllable, bool)> = Vec::new();
            let mut bg_runs: Vec<Vec<(&LyricsPlusSyllable, bool)>> = Vec::new();
            let mut current_bg: Vec<(&LyricsPlusSyllable, bool)> = Vec::new();
            let mut pending_bg_space = false;
            for s in &item.syllabus {
                if s.is_background {
                    current_bg.push((s, false));
                } else {
                    if !current_bg.is_empty() {
                        let first_ws = current_bg
                            .iter()
                            .filter_map(|(b, _)| b.text.as_deref())
                            .find(|t| !t.is_empty())
                            .is_some_and(|t| t.starts_with(char::is_whitespace));
                        let last_ws = current_bg
                            .iter()
                            .rev()
                            .filter_map(|(b, _)| b.text.as_deref())
                            .find(|t| !t.is_empty())
                            .is_some_and(|t| t.ends_with(char::is_whitespace));
                        pending_bg_space |= first_ws || last_ws;
                        bg_runs.push(std::mem::take(&mut current_bg));
                    }
                    let has_text = s.text.as_deref().is_some_and(|t| !t.is_empty());
                    let carry_space = has_text && pending_bg_space && !lead.is_empty();
                    if has_text {
                        pending_bg_space = false;
                    }
                    lead.push((s, carry_space));
                }
            }
            if !current_bg.is_empty() {
                bg_runs.push(current_bg);
            }

            let lead_line = if !lead.is_empty() {
                build_lyricsplus_segment(&lead, line_start_ms, item.duration, false, singer)
            } else {
                None
            };
            let lead_anchor = lead_line.as_ref().map(|l| l.time_secs);
            let mut emitted_any = false;

            if let Some(l) = lead_line {
                emitted.push(EmittedEntry {
                    anchor_time: l.time_secs,
                    item_idx,
                    sub_rank: 0,
                    line: l,
                });
                emitted_any = true;
            }
            for (run_idx, run) in bg_runs.iter().enumerate() {
                if emitted.len() >= MAX_PARSED_LYRIC_LINES {
                    break;
                }
                if let Some(b) =
                    build_lyricsplus_segment(run, line_start_ms, item.duration, true, singer)
                {
                    // Glue child bg runs to their parent lead line; standalone bg runs sort by their own time.
                    let anchor_time = lead_anchor.unwrap_or(b.time_secs);
                    emitted.push(EmittedEntry {
                        anchor_time,
                        item_idx,
                        sub_rank: 1 + run_idx,
                        line: b,
                    });
                    emitted_any = true;
                }
            }
            if emitted_any {
                continue;
            }
        }

        if let Some(txt) = item
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            let time_secs = line_start_ms / 1000.0;
            let end_secs = item
                .duration
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(|d| time_secs + (d / 1000.0).min(MAX_LINE_DURATION_SECS));
            emitted.push(EmittedEntry {
                anchor_time: time_secs,
                item_idx,
                sub_rank: 0,
                line: LyricLine {
                    time_secs,
                    end_secs,
                    text: txt.to_string(),
                    words: Vec::new(),
                    is_background: line_is_bg,
                    singer,
                },
            });
        }
    }

    emitted.sort_by(|a, b| {
        a.anchor_time
            .total_cmp(&b.anchor_time)
            .then_with(|| a.item_idx.cmp(&b.item_idx))
            .then_with(|| a.sub_rank.cmp(&b.sub_rank))
    });

    let out = strip_boundary_credits(emitted.into_iter().map(|e| e.line).collect());
    if out.is_empty() {
        return Err("LyricsPlus response contained no lyric lines".to_string());
    }

    let precision = detect_word_precision(&out);
    let selected = resp.processing_time.selected_song_metadata.as_ref();
    let title = non_empty_trimmed(selected.and_then(|s| s.title.clone()))
        .or_else(|| non_empty_trimmed(resp.metadata.title));
    let artist = non_empty_trimmed(selected.and_then(|s| s.artist.clone()))
        .or_else(|| non_empty_trimmed(resp.metadata.artist));
    let duration_secs = selected
        .and_then(|s| s.duration)
        .filter(|d| d.is_finite() && *d > 5.0);

    Ok(ParsedLyricsPlus {
        lines: out,
        precision,
        title,
        artist,
        duration_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::lyrics::TrackLyrics;

    #[test]
    fn parse_lyricsplus_json_splits_background_vocals_and_preserves_duet() {
        let json = br#"{
            "lyrics": [
                {
                    "time": 255425,
                    "duration": 5486,
                    "text": "Hello from the outside (Outside)",
                    "syllabus": [
                        {"time": 255425, "duration": 893, "text": "Hello "},
                        {"time": 256318, "duration": 274, "text": "from "},
                        {"time": 258488, "duration": 634, "text": "(Out", "isBackground": true},
                        {"time": 259545, "duration": 1366, "text": "side)", "isBackground": true}
                    ],
                    "element": {"singer": "v1"}
                },
                {
                    "time": 261000,
                    "duration": 2000,
                    "text": "Duet reply",
                    "syllabus": [
                        {"time": 261000, "duration": 900, "text": "Duet "},
                        {"time": 261900, "duration": 1100, "text": "reply"}
                    ],
                    "element": {"singer": "v2"}
                }
            ],
            "processingTime": {
                "selectedSongMetadata": {
                    "title": "Hello",
                    "artist": "Adele",
                    "duration": 295.5
                }
            }
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("parse lyricsplus");
        assert_eq!(parsed.title.as_deref(), Some("Hello"));
        assert_eq!(parsed.artist.as_deref(), Some("Adele"));
        assert_eq!(parsed.lines.len(), 3);
        assert!(!parsed.lines[0].is_background);
        assert_eq!(parsed.lines[0].singer, Some(SINGER_PRIMARY));
        assert_eq!(parsed.lines[0].text, "Hello from");
        assert!(parsed.lines[1].is_background);
        assert_eq!(parsed.lines[1].text, "(Outside)");
        assert_eq!(parsed.lines[1].words.len(), 2);
        assert_eq!(parsed.lines[2].singer, Some(SINGER_OPPOSITE));
        assert_eq!(parsed.lines[2].text, "Duet reply");
    }

    #[test]
    fn parse_lyricsplus_json_survives_untimed_syllables_without_dropping_line() {
        let json = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 2000,
                    "text": "Hello!",
                    "syllabus": [
                        {"time": 10000, "duration": 900, "text": "Hello"},
                        {"time": null, "duration": null, "text": "!"}
                    ]
                }
            ]
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("line must survive untimed punctuation");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].text, "Hello!");
        assert_eq!(parsed.lines[0].words.len(), 1);
    }

    #[test]
    fn map_singer_id_handles_both_group_all_and_opposite_aligned() {
        assert_eq!(map_singer_id(Some("v1000"), false), Some(SINGER_BOTH));
        assert_eq!(map_singer_id(Some("group"), false), Some(SINGER_BOTH));
        assert_eq!(map_singer_id(Some("ALL"), false), Some(SINGER_BOTH));
        assert_eq!(map_singer_id(Some("both"), false), Some(SINGER_BOTH));
        assert_eq!(map_singer_id(Some("v1"), false), Some(SINGER_PRIMARY));
        assert_eq!(map_singer_id(Some("v1"), true), Some(SINGER_OPPOSITE));
        assert_eq!(map_singer_id(Some("v2"), false), Some(SINGER_OPPOSITE));
        assert_eq!(map_singer_id(Some("v3"), false), Some(SINGER_PRIMARY));
        assert_eq!(map_singer_id(Some("v3"), true), Some(SINGER_OPPOSITE));
        assert_eq!(map_singer_id(Some("v4"), false), Some(SINGER_OPPOSITE));
        assert_eq!(map_singer_id(Some("v120"), false), Some(SINGER_BOTH));
        assert_eq!(map_singer_id(None, true), Some(SINGER_OPPOSITE));
        assert_eq!(map_singer_id(None, false), None);
        assert_eq!(map_singer_id(Some(""), true), Some(SINGER_OPPOSITE));
        assert_eq!(map_singer_id(Some("v0"), false), None);
    }

    #[test]
    fn parse_lyricsplus_line_and_element_level_background_and_opposite_aligned() {
        let json = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 2000,
                    "text": "Line-level bg",
                    "isBackground": true,
                    "oppositeAligned": true,
                    "syllabus": [
                        {"time": 10000, "duration": 1000, "text": "Line-level "},
                        {"time": 11000, "duration": 1000, "text": "bg"}
                    ]
                },
                {
                    "time": 13000,
                    "duration": 2000,
                    "text": "Element-level bg",
                    "element": {
                        "singer": "v1",
                        "isBackground": true,
                        "oppositeAligned": true
                    }
                },
                {
                    "time": 16000,
                    "duration": 2000,
                    "text": "Chorus together",
                    "element": {"singer": "v1000"}
                }
            ]
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("parse line/element flags");
        assert_eq!(parsed.lines.len(), 3);
        assert!(parsed.lines[0].is_background);
        assert_eq!(parsed.lines[0].singer, Some(SINGER_OPPOSITE));
        assert_eq!(parsed.lines[0].text, "Line-level bg");
        assert_eq!(parsed.lines[0].words.len(), 2);

        assert!(parsed.lines[1].is_background);
        assert_eq!(parsed.lines[1].singer, Some(SINGER_OPPOSITE));
        assert_eq!(parsed.lines[1].text, "Element-level bg");

        assert!(!parsed.lines[2].is_background);
        assert_eq!(parsed.lines[2].singer, Some(SINGER_BOTH));
    }

    #[test]
    fn parse_lyricsplus_keeps_parent_child_ordering_when_bg_starts_early_or_late() {
        let json = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 4000,
                    "text": "(Ooh) First lead (Yeah)",
                    "syllabus": [
                        {"time": 9500, "duration": 400, "text": "(Ooh)", "isBackground": true},
                        {"time": 10000, "duration": 1500, "text": "First lead"},
                        {"time": 15000, "duration": 600, "text": "(Yeah)", "isBackground": true}
                    ],
                    "element": {"singer": "v1"}
                },
                {
                    "time": 12000,
                    "duration": 2000,
                    "text": "Second lead",
                    "syllabus": [
                        {"time": 12000, "duration": 2000, "text": "Second lead"}
                    ],
                    "element": {"singer": "v1"}
                }
            ]
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("parse parent-child");
        assert_eq!(parsed.lines.len(), 4);
        assert_eq!(parsed.lines[0].text, "First lead");
        assert!(!parsed.lines[0].is_background);
        // Both bg runs belong to "First lead" and stay glued immediately beneath it,
        // even though "(Ooh)" starts at 9.5s (< 10.0s) and "(Yeah)" starts at 15.0s (> 12.0s).
        assert_eq!(parsed.lines[1].text, "(Ooh)");
        assert!(parsed.lines[1].is_background);
        assert_eq!(parsed.lines[2].text, "(Yeah)");
        assert!(parsed.lines[2].is_background);
        assert_eq!(parsed.lines[3].text, "Second lead");
        assert!(!parsed.lines[3].is_background);
    }

    #[test]
    fn parse_lyricsplus_separates_non_contiguous_background_runs() {
        let json = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 5000,
                    "text": "Stay (stay here) with me (oh yeah)",
                    "syllabus": [
                        {"time": 10000, "duration": 500, "text": "Stay "},
                        {"time": 10500, "duration": 400, "text": "(stay ", "isBackground": true},
                        {"time": 10900, "duration": 400, "text": "here)", "isBackground": true},
                        {"time": 11500, "duration": 600, "text": "with me "},
                        {"time": 12200, "duration": 400, "text": "(oh ", "isBackground": true},
                        {"time": 12600, "duration": 400, "text": "yeah)", "isBackground": true}
                    ]
                }
            ]
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("parse bg runs");
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(parsed.lines[0].text, "Stay with me");
        assert!(!parsed.lines[0].is_background);
        assert_eq!(parsed.lines[1].text, "(stay here)");
        assert!(parsed.lines[1].is_background);
        assert_eq!(parsed.lines[2].text, "(oh yeah)");
        assert!(parsed.lines[2].is_background);
    }

    #[test]
    fn parse_lyricsplus_strips_boundary_credits_preventing_false_duet() {
        let json = br#"{
            "lyrics": [
                {"time": 0, "duration": 1000, "text": "Mixed by : Serban Ghenea", "element": {"singer": "v2"}},
                {"time": 1000, "duration": 1000, "text": "Written by : Billie Eilish", "element": {"singer": "v2"}},
                {"time": 10000, "duration": 3000, "text": "I want you to stay", "element": {"singer": "v1"}},
                {"time": 14000, "duration": 3000, "text": "Til I'm in the grave", "element": {"singer": "v1"}},
                {"time": 200000, "duration": 1000, "text": "Mastering Engineer : Randy Merrill", "element": {"singer": "v2"}}
            ]
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("strip credits");
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].text, "I want you to stay");
        assert_eq!(parsed.lines[1].text, "Til I'm in the grave");

        let track = TrackLyrics {
            track_id: 1,
            synced: parsed.lines,
            plain: None,
            instrumental: false,
            source: Some("LyricsPlus".to_string()),
            precision: parsed.precision,
        };
        assert!(!track.has_duet());
    }

    #[test]
    fn parse_lyricsplus_enforces_size_limit_and_null_fields() {
        let too_big = vec![b' '; MAX_LYRICS_BYTES + 1];
        assert!(parse_lyricsplus_json(&too_big).is_err());

        let null_fields = br#"{
            "metadata": null,
            "processingTime": null,
            "lyrics": [
                {
                    "time": 5000,
                    "duration": null,
                    "text": "Safe line",
                    "isBackground": null,
                    "oppositeAligned": null,
                    "syllabus": null,
                    "element": null
                }
            ]
        }"#;
        let parsed = parse_lyricsplus_json(null_fields).expect("handle nulls safely");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].text, "Safe line");
        assert!(!parsed.lines[0].is_background);
        assert_eq!(parsed.lines[0].singer, None);

        let credits_only = r#"{
            "lyrics": [
                {"time": 0, "duration": 1000, "text": "Producer : Finneas"},
                {"time": 1000, "duration": 1000, "text": "暂无歌词"}
            ]
        }"#
        .as_bytes();
        assert!(parse_lyricsplus_json(credits_only).is_err());
    }

    #[test]
    fn parse_lyricsplus_preserves_spaces_across_interleaved_bg_and_handles_edge_fallbacks() {
        let json = br#"{
            "metadata": { "title": "Fallback Title", "artist": "Fallback Artist" },
            "processingTime": {
                "selectedSongMetadata": { "title": "   ", "artist": "" }
            },
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 4000,
                    "text": "Stay (ooh) with me",
                    "syllabus": [
                        {"time": 5000, "duration": 100, "text": " "},
                        {"time": 6000, "duration": 100, "text": "   "},
                        {"time": 10000, "duration": 500, "text": "Stay"},
                        {"time": 10500, "duration": 400, "text": " (ooh) ", "isBackground": true},
                        {"time": 11000, "duration": 600, "text": "with "},
                        {"time": null, "duration": null, "text": ", "},
                        {"time": 11600, "duration": 600, "text": "me"}
                    ]
                },
                {
                    "time": 16000,
                    "duration": 2000,
                    "text": "Fallback line text",
                    "syllabus": [
                        {"time": 16000, "duration": 500, "text": "   "},
                        {"time": 16500, "duration": 500, "text": null}
                    ]
                },
                {
                    "time": 19000,
                    "duration": 2000,
                    "text": "(Standalone bg)",
                    "syllabus": [
                        {"time": 21000, "duration": 1000, "text": "(Standalone bg)", "isBackground": true}
                    ]
                },
                {
                    "time": 20000,
                    "duration": 2000,
                    "text": "Lead at 20s"
                }
            ]
        }"#;
        let parsed = parse_lyricsplus_json(json).expect("edge cases");
        assert_eq!(parsed.title.as_deref(), Some("Fallback Title"));
        assert_eq!(parsed.artist.as_deref(), Some("Fallback Artist"));
        // Interleaved bg preserves space ("Stay with , me") without fake syllable promotion
        assert_eq!(parsed.lines[0].text, "Stay with , me");
        assert!((parsed.lines[0].time_secs - 10.0).abs() < 1e-6);
        assert_eq!(parsed.lines[0].words.len(), 3);
        assert_eq!(parsed.lines[0].words[0].text, "Stay ");
        assert_eq!(parsed.lines[0].words[1].text, "with , ");
        assert_eq!(parsed.lines[0].words[2].text, "me");
        assert_eq!(parsed.precision, SyncPrecision::Word);
        assert_eq!(parsed.lines[1].text, "(ooh)");
        // Empty-text syllabus fell back cleanly to `item.text`
        assert_eq!(parsed.lines[2].text, "Fallback line text");
        // Standalone bg at 21s sorts after lead at 20s instead of using stale item.time=19s
        assert_eq!(parsed.lines[3].text, "Lead at 20s");
        assert_eq!(parsed.lines[4].text, "(Standalone bg)");
        assert!(parsed.lines[4].is_background);

        // Leading untimed punctuation before first timed syllable is preserved on words[0]
        let leading_untimed = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 2000,
                    "text": "\"Hello\"",
                    "syllabus": [
                        {"time": null, "duration": null, "text": "\""},
                        {"time": 10000, "duration": 1000, "text": "Hello"},
                        {"time": null, "duration": null, "text": "\""}
                    ]
                }
            ]
        }"#;
        let lu = parse_lyricsplus_json(leading_untimed).expect("leading untimed");
        assert_eq!(lu.lines[0].text, "\"Hello\"");
        assert_eq!(lu.lines[0].words.len(), 1);
        assert_eq!(lu.lines[0].words[0].text, "\"Hello\"");

        // CJK / intra-word syllables interrupted by a non-whitespace bg run stay joined (no fake space)
        let cjk_interrupted = r#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 2500,
                    "text": "你(oh yeah)好",
                    "syllabus": [
                        {"time": 10000, "duration": 600, "text": "你"},
                        {"time": 10300, "duration": 300, "text": "(oh ", "isBackground": true},
                        {"time": 10600, "duration": 300, "text": "yeah)", "isBackground": true},
                        {"time": 11000, "duration": 700, "text": "好"}
                    ]
                }
            ]
        }"#
        .as_bytes();
        let cjk = parse_lyricsplus_json(cjk_interrupted).expect("cjk bg interruption");
        assert_eq!(cjk.lines[0].text, "你好");
        assert_eq!(cjk.lines[1].text, "(oh yeah)");

        // Trailing empty token inside bg run must NOT mask trailing boundary whitespace
        let bg_trailing_empty = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 2500,
                    "text": "a (x) b",
                    "syllabus": [
                        {"time": 10000, "duration": 500, "text": "a"},
                        {"time": 10200, "duration": 300, "text": "(x) ", "isBackground": true},
                        {"time": 10500, "duration": 100, "text": "", "isBackground": true},
                        {"time": 11000, "duration": 500, "text": "b"}
                    ]
                }
            ]
        }"#;
        let bte = parse_lyricsplus_json(bg_trailing_empty).expect("bg trailing empty");
        assert_eq!(bte.lines[0].text, "a b");

        // Empty lead token right after a bg run must NOT swallow carried boundary whitespace
        let lead_empty_after_bg = br#"{
            "lyrics": [
                {
                    "time": 10000,
                    "duration": 2500,
                    "text": "a (x) b",
                    "syllabus": [
                        {"time": 10000, "duration": 500, "text": "a"},
                        {"time": 10200, "duration": 300, "text": "(x) ", "isBackground": true},
                        {"time": 10600, "duration": 100, "text": ""},
                        {"time": 11000, "duration": 500, "text": "b"}
                    ]
                }
            ]
        }"#;
        let leab = parse_lyricsplus_json(lead_empty_after_bg).expect("lead empty after bg");
        assert_eq!(leab.lines[0].text, "a b");
        assert_eq!(leab.lines[1].text, "(x)");

        // Segment > 8 KiB inside response limit keeps full_text and words 100% consistent
        let big_word = "x".repeat(8_200);
        let big_json = format!(
            r#"{{"lyrics":[{{"time":1000,"duration":2000,"text":"big","syllabus":[{{"time":1000,"duration":1000,"text":"{big_word} "}},{{"time":2000,"duration":500,"text":"FINAL"}}]}}]}}"#
        );
        let big = parse_lyricsplus_json(big_json.as_bytes()).expect("large segment");
        assert!(big.lines[0].text.ends_with("FINAL"));
        assert_eq!(big.lines[0].words.len(), 2);
        assert_eq!(big.lines[0].words[1].text, "FINAL");

        // Segment exceeding MAX_WORDS_PER_LINE preserves full text & end_secs via line-timed fallback
        let mut sylls_json =
            String::from(r#"{"lyrics":[{"time":1000,"duration":30000,"text":"long","syllabus":["#);
        for i in 0..=MAX_WORDS_PER_LINE {
            if i > 0 {
                sylls_json.push(',');
            }
            let t = 1000 + i * 100;
            if i == MAX_WORDS_PER_LINE {
                sylls_json.push_str(&format!(r#"{{"time":{t},"duration":100,"text":"FINAL"}}"#));
            } else {
                sylls_json.push_str(&format!(r#"{{"time":{t},"duration":100,"text":"w{i} "}}"#));
            }
        }
        sylls_json.push_str("]}]}");
        let over = parse_lyricsplus_json(sylls_json.as_bytes()).expect("over word cap");
        assert_eq!(over.lines.len(), 1);
        assert!(over.lines[0].text.ends_with("FINAL"));
        assert!(over.lines[0].words.is_empty());
        assert!(over.lines[0].end_secs.unwrap() > 26.0);

        // Excessively long malformed LyricsPlus duration (90s) is bounded to MAX_LINE_DURATION_SECS
        let absurd_dur = br#"{
            "lyrics": [
                {"time": 10000, "duration": 90000, "text": "Plain outro line"},
                {
                    "time": 40000,
                    "duration": 90000,
                    "text": "Syllable outro",
                    "syllabus": [{"time": 40000, "duration": 45000, "text": "Syllable"}]
                }
            ]
        }"#;
        let ad = parse_lyricsplus_json(absurd_dur).expect("absurd duration clamped");
        assert!((ad.lines[0].end_secs.unwrap() - (10.0 + MAX_LINE_DURATION_SECS)).abs() < 1e-6);
        assert!((ad.lines[1].words[0].duration_secs - MAX_WORD_DURATION_SECS).abs() < 1e-6);
        assert!((ad.lines[1].end_secs.unwrap() - (40.0 + MAX_WORD_DURATION_SECS)).abs() < 1e-6);
    }
}
