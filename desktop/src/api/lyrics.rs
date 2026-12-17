// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Multi-source synced, word-timed (karaoke), and plain lyrics fetcher:
//! 1. **LRCLib** (`https://lrclib.net`) — open zero-key synced LRC / Enhanced LRC database
//! 2. **NetEase Cloud Music** (`https://music.163.com`) — rich synced LRC + word-by-word YRC
//!    coverage across V-Pop, C-Pop, J-Pop, K-Pop, EDM, and global catalogs
//! 3. **Lyrist** (`https://lyrist.vercel.app`) — fast plain-lyrics fallback
//! 4. **Lyrics.ovh** (`https://api.lyrics.ovh`) — secondary plain-lyrics fallback
//!
//! All requests use HTTPS only, strict 5s per-request timeout, 512 KiB response cap,
//! and the neutral HTTP client (zero SoundCloud auth headers ever sent).

use std::time::Duration;

use reqwest::header::USER_AGENT;
use reqwest::Client;
use serde::Deserialize;

const MAX_LYRICS_BYTES: usize = 512 * 1024;
const SOURCE_TIMEOUT: Duration = Duration::from_secs(5);
const LYRICS_USER_AGENT: &str = concat!(
    "MotlySCL/",
    env!("CARGO_PKG_VERSION"),
    " (https://motlysuana.org)"
);

#[derive(Debug, Clone, PartialEq)]
pub struct LyricWord {
    pub time_secs: f64,
    pub duration_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
    pub words: Vec<LyricWord>,
}

#[derive(Debug, Clone)]
pub struct TrackLyrics {
    pub track_id: u64,
    pub synced: Vec<LyricLine>,
    pub plain: Option<String>,
    pub instrumental: bool,
    pub source: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibItem {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
    #[serde(default)]
    instrumental: bool,
}

#[derive(Debug, Deserialize)]
struct NetEaseSearchResp {
    result: Option<NetEaseSearchResult>,
}

#[derive(Debug, Deserialize)]
struct NetEaseSearchResult {
    #[serde(default)]
    songs: Vec<NetEaseSong>,
}

#[derive(Debug, Deserialize)]
struct NetEaseSong {
    id: u64,
    #[serde(default)]
    duration: u64,
}

#[derive(Debug, Deserialize)]
struct NetEaseLyricResp {
    lrc: Option<NetEaseLyricBlock>,
    yrc: Option<NetEaseLyricBlock>,
}

#[derive(Debug, Deserialize)]
struct NetEaseLyricBlock {
    lyric: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LyristResp {
    lyrics: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LyricsOvhResp {
    lyrics: Option<String>,
}

fn strip_brackets(raw: &str) -> String {
    let mut s = raw.to_string();
    // Always advance past `close.len_utf8()` so multi-byte closing delimiters never panic.
    for (open, close) in [('(', ')'), ('[', ']'), ('【', '】'), ('「', '」')] {
        while let Some(i) = s.find(open) {
            if let Some(j) = s[i..].find(close) {
                s.replace_range(i..(i + j + close.len_utf8()), " ");
            } else {
                break;
            }
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cleans SoundCloud-style noise from track titles (brackets, "(Official Audio)", "prod. ...", etc.).
fn clean_title(raw: &str) -> String {
    let mut s = strip_brackets(raw);
    if let Some((_, right)) = s.split_once(" - ") {
        if !right.trim().is_empty() {
            s = right.to_string();
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extracts ordered `(artist, title)` lookup candidates for SoundCloud tracks, where the
/// real artist is often embedded in the title (`"Artist - Song (Official Audio)"`) while
/// `track.artist` is a re-uploader channel name.
fn extract_artist_title_pairs(raw_title: &str, raw_artist: &str) -> Vec<(String, String)> {
    let stripped = strip_brackets(raw_title);
    let cleaned = clean_title(raw_title);
    let artist_clean = strip_brackets(raw_artist);
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(3);

    if let Some((left, right)) = stripped.split_once(" - ") {
        let emb_artist = left.trim();
        let emb_title = right.trim();
        if !emb_artist.is_empty() && !emb_title.is_empty() {
            pairs.push((emb_artist.to_string(), emb_title.to_string()));
        }
    }

    let q_title = if cleaned.is_empty() {
        raw_title.trim().to_string()
    } else {
        cleaned
    };
    let q_artist = if artist_clean.is_empty() {
        raw_artist.trim().to_string()
    } else {
        artist_clean
    };
    if !q_title.is_empty()
        && !pairs
            .iter()
            .any(|(a, t)| a.eq_ignore_ascii_case(&q_artist) && t.eq_ignore_ascii_case(&q_title))
    {
        pairs.push((q_artist, q_title));
    }
    pairs
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (m_str, s_str) = tag.split_once(':')?;
    let mins = m_str.trim().parse::<f64>().ok()?;
    let secs = s_str.trim().parse::<f64>().ok()?;
    if !mins.is_finite() || !secs.is_finite() || mins < 0.0 || secs < 0.0 {
        return None;
    }
    Some(mins * 60.0 + secs)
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
                words.push(LyricWord {
                    time_secs: t,
                    duration_secs: 0.0,
                    text: before.to_string(),
                });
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
            words.push(LyricWord {
                time_secs: t,
                duration_secs: 0.0,
                text: rest.to_string(),
            });
        }
        plain.push_str(rest);
    }

    if words.is_empty() {
        return (plain.trim().to_string(), Vec::new());
    }
    for i in 0..words.len() {
        let dur = if i + 1 < words.len() {
            (words[i + 1].time_secs - words[i].time_secs).clamp(0.08, 6.0)
        } else {
            0.45
        };
        words[i].duration_secs = dur;
    }
    (plain.trim().to_string(), words)
}

/// Parses `[mm:ss.xx]` (including multi-tag lines `[00:12.00][01:24.00]Text` and Enhanced LRC
/// word-timed `<mm:ss.xx>word` lines) into sorted `LyricLine`s.
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for line in lrc.lines() {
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
                // Skip non-timestamp metadata lines like [ar:Artist] or [ti:Title]
                rest = "";
                break;
            } else {
                break;
            }
        }
        let (text, words) = parse_enhanced_lrc_words(rest.trim());
        if !timestamps.is_empty() && !text.is_empty() {
            for t in timestamps {
                out.push(LyricLine {
                    time_secs: t,
                    text: text.clone(),
                    words: words.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    out
}

/// Parses NetEase Cloud Music word-by-word YRC format:
/// `[line_start_ms,line_dur_ms](word_start_ms,word_dur_ms,0)word...`
pub fn parse_netease_yrc(yrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in yrc.lines() {
        let line = raw_line.trim();
        if !line.starts_with('[') {
            continue;
        }
        let Some(end_bracket) = line.find(']') else {
            continue;
        };
        let header = &line[1..end_bracket];
        let Some((start_str, _dur_str)) = header.split_once(',') else {
            continue;
        };
        let Ok(line_start_ms) = start_str.trim().parse::<u64>() else {
            continue;
        };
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
                if !chunk.is_empty() {
                    full_text.push_str(chunk);
                    words.push(LyricWord {
                        time_secs: ws as f64 / 1000.0,
                        duration_secs: (wd as f64 / 1000.0).max(0.06),
                        text: chunk.to_string(),
                    });
                }
            }
            rest = &after_close[next_open..];
        }

        let trimmed = full_text.trim().to_string();
        if !trimmed.is_empty() {
            out.push(LyricLine {
                time_secs: line_start_ms as f64 / 1000.0,
                text: trimmed,
                words,
            });
        }
    }
    out.sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
    out
}

fn item_to_lyrics(track_id: u64, item: LrcLibItem, source: &str) -> Option<TrackLyrics> {
    let synced = item
        .synced_lyrics
        .as_deref()
        .map(parse_lrc)
        .unwrap_or_default();
    let plain = item
        .plain_lyrics
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if synced.is_empty() && plain.is_none() && !item.instrumental {
        return None;
    }
    Some(TrackLyrics {
        track_id,
        synced,
        plain,
        instrumental: item.instrumental,
        source: Some(source.to_string()),
    })
}

async fn read_capped_json<T: serde::de::DeserializeOwned>(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<T, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err("Lyrics response exceeded maximum allowed size".to_string());
        }
    }
    let mut buf = Vec::with_capacity(
        resp.content_length()
            .map(|n| (n as usize).min(max_bytes))
            .unwrap_or(4096),
    );
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Lyrics read error: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err("Lyrics response exceeded maximum allowed size".to_string());
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf).map_err(|e| format!("Lyrics JSON parse error: {e}"))
}

async fn try_lrclib(
    http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
    raw_title: &str,
    duration_param: u64,
) -> Option<TrackLyrics> {
    let mut plain_fallback: Option<TrackLyrics> = None;

    // 1. Exact lookup across extracted (artist, title) pairs
    for (q_artist, q_title) in pairs {
        let get_url = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}&duration={}",
            urlencoding::encode(q_artist),
            urlencoding::encode(q_title),
            duration_param
        );
        if let Ok(resp) = http
            .get(&get_url)
            .timeout(SOURCE_TIMEOUT)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(item) = read_capped_json::<LrcLibItem>(resp, MAX_LYRICS_BYTES).await {
                    if let Some(lyrics) = item_to_lyrics(track_id, item, "LRCLib") {
                        if !lyrics.synced.is_empty() || lyrics.instrumental {
                            return Some(lyrics);
                        }
                        if plain_fallback.is_none() {
                            plain_fallback = Some(lyrics);
                        }
                    }
                }
            }
        }
    }

    // 2. Fuzzy search across deduplicated queries
    let mut queries: Vec<String> = Vec::with_capacity(4);
    for (a, t) in pairs {
        let combined = format!("{a} {t}");
        for cand in [combined.as_str(), t.as_str()] {
            let trimmed = cand.trim();
            if !trimmed.is_empty() && !queries.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
                queries.push(trimmed.to_string());
            }
        }
    }
    let raw_t = raw_title.trim();
    if !raw_t.is_empty() && !queries.iter().any(|e| e.eq_ignore_ascii_case(raw_t)) {
        queries.push(raw_t.to_string());
    }

    for trimmed in queries.into_iter().take(3) {
        let search_url = format!(
            "https://lrclib.net/api/search?q={}",
            urlencoding::encode(&trimmed)
        );
        if let Ok(resp) = http
            .get(&search_url)
            .timeout(SOURCE_TIMEOUT)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(items) =
                    read_capped_json::<Vec<LrcLibItem>>(resp, MAX_LYRICS_BYTES).await
                {
                    if let Some(found) = items.iter().find(|it| {
                        it.synced_lyrics
                            .as_deref()
                            .is_some_and(|s| !s.trim().is_empty())
                    }) {
                        if let Some(lyrics) = item_to_lyrics(
                            track_id,
                            LrcLibItem {
                                synced_lyrics: found.synced_lyrics.clone(),
                                plain_lyrics: found.plain_lyrics.clone(),
                                instrumental: found.instrumental,
                            },
                            "LRCLib",
                        ) {
                            return Some(lyrics);
                        }
                    }
                    if plain_fallback.is_none() {
                        for item in items {
                            if let Some(lyrics) = item_to_lyrics(track_id, item, "LRCLib") {
                                plain_fallback = Some(lyrics);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    plain_fallback
}

async fn try_netease(
    http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
    duration_secs: f64,
) -> Option<TrackLyrics> {
    let duration_ms = if duration_secs.is_finite() && duration_secs > 1.0 {
        Some((duration_secs * 1000.0) as u64)
    } else {
        None
    };

    for (q_artist, q_title) in pairs.iter().take(2) {
        let query = if q_artist.is_empty() {
            q_title.clone()
        } else {
            format!("{q_title} {q_artist}")
        };
        let search_url = format!(
            "https://music.163.com/api/search/get/web?s={}&type=1&limit=5&offset=0",
            urlencoding::encode(query.trim())
        );
        let Ok(resp) = http
            .get(&search_url)
            .timeout(SOURCE_TIMEOUT)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .header("Referer", "https://music.163.com/")
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(search) = read_capped_json::<NetEaseSearchResp>(resp, MAX_LYRICS_BYTES).await else {
            continue;
        };
        let Some(songs) = search.result.map(|r| r.songs) else {
            continue;
        };
        if songs.is_empty() {
            continue;
        }

        // Pick closest duration match when duration is known (within 15s), else top hit.
        let mut ordered_ids: Vec<u64> = Vec::with_capacity(songs.len().min(3));
        if let Some(target_ms) = duration_ms {
            let mut scored: Vec<(u64, u64)> = songs
                .iter()
                .map(|s| (s.id, s.duration.abs_diff(target_ms)))
                .collect();
            scored.sort_by_key(|&(_, diff)| diff);
            for (id, diff) in scored.into_iter().take(2) {
                if diff <= 15_000 || ordered_ids.is_empty() {
                    ordered_ids.push(id);
                }
            }
        } else {
            ordered_ids.extend(songs.iter().take(2).map(|s| s.id));
        }

        for song_id in ordered_ids {
            let lyr_url = format!(
                "https://music.163.com/api/song/lyric?id={song_id}&lv=1&yv=1&tv=1"
            );
            let Ok(lresp) = http
                .get(&lyr_url)
                .timeout(SOURCE_TIMEOUT)
                .header(USER_AGENT, LYRICS_USER_AGENT)
                .header("Referer", "https://music.163.com/")
                .send()
                .await
            else {
                continue;
            };
            if !lresp.status().is_success() {
                continue;
            }
            let Ok(lbody) = read_capped_json::<NetEaseLyricResp>(lresp, MAX_LYRICS_BYTES).await
            else {
                continue;
            };

            // Prefer true word-by-word YRC karaoke lyrics when present!
            if let Some(yrc_raw) = lbody.yrc.and_then(|b| b.lyric) {
                let parsed = parse_netease_yrc(&yrc_raw);
                if parsed.len() >= 3 {
                    return Some(TrackLyrics {
                        track_id,
                        synced: parsed,
                        plain: None,
                        instrumental: false,
                        source: Some("NetEase Karaoke".to_string()),
                    });
                }
            }
            if let Some(lrc_raw) = lbody.lrc.and_then(|b| b.lyric) {
                let parsed = parse_lrc(&lrc_raw);
                if parsed.len() >= 3 {
                    return Some(TrackLyrics {
                        track_id,
                        synced: parsed,
                        plain: None,
                        instrumental: false,
                        source: Some("NetEase".to_string()),
                    });
                }
            }
        }
    }
    None
}

async fn try_plain_fallbacks(
    http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
) -> Option<TrackLyrics> {
    for (q_artist, q_title) in pairs.iter().take(2) {
        if q_artist.is_empty() || q_title.is_empty() {
            continue;
        }
        // Tier 3: Lyrist public API
        let lyrist_url = format!(
            "https://lyrist.vercel.app/api/{}/{}",
            urlencoding::encode(q_title),
            urlencoding::encode(q_artist)
        );
        if let Ok(resp) = http
            .get(&lyrist_url)
            .timeout(SOURCE_TIMEOUT)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = read_capped_json::<LyristResp>(resp, MAX_LYRICS_BYTES).await {
                    if let Some(txt) = body.lyrics.map(|s| s.trim().to_string()).filter(|s| s.len() > 24) {
                        return Some(TrackLyrics {
                            track_id,
                            synced: Vec::new(),
                            plain: Some(txt),
                            instrumental: false,
                            source: Some("Lyrist".to_string()),
                        });
                    }
                }
            }
        }

        // Tier 4: Lyrics.ovh public API
        let ovh_url = format!(
            "https://api.lyrics.ovh/v1/{}/{}",
            urlencoding::encode(q_artist),
            urlencoding::encode(q_title)
        );
        if let Ok(resp) = http
            .get(&ovh_url)
            .timeout(SOURCE_TIMEOUT)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = read_capped_json::<LyricsOvhResp>(resp, MAX_LYRICS_BYTES).await {
                    if let Some(txt) = body.lyrics.map(|s| s.trim().to_string()).filter(|s| s.len() > 24) {
                        return Some(TrackLyrics {
                            track_id,
                            synced: Vec::new(),
                            plain: Some(txt),
                            instrumental: false,
                            source: Some("Lyrics.ovh".to_string()),
                        });
                    }
                }
            }
        }
    }
    None
}

/// Fetches synced, word-timed karaoke, or plain lyrics across LRCLib -> NetEase -> Lyrist -> Lyrics.ovh.
pub async fn fetch_lyrics_for_track(
    http: &Client,
    track_id: u64,
    title: &str,
    artist: &str,
    duration_secs: f64,
) -> Result<TrackLyrics, String> {
    let pairs = extract_artist_title_pairs(title, artist);
    let duration_param = if duration_secs.is_finite() && duration_secs > 1.0 {
        duration_secs.round().clamp(1.0, 86_400.0) as u64
    } else {
        180
    };

    // Tier 1: LRCLib (fastest synced LRC)
    let lrclib_res = try_lrclib(http, track_id, &pairs, title, duration_param).await;
    if let Some(ref lyr) = lrclib_res {
        if !lyr.synced.is_empty() || lyr.instrumental {
            return Ok(lyr.clone());
        }
    }

    // Tier 2: NetEase Cloud Music (synced LRC + true word-by-word YRC karaoke!)
    if let Some(ne_lyr) = try_netease(http, track_id, &pairs, duration_secs).await {
        return Ok(ne_lyr);
    }

    // If LRCLib had plain lyrics, prefer it over extra network calls
    if let Some(plain_lrc) = lrclib_res {
        return Ok(plain_lrc);
    }

    // Tier 3 & 4: Lyrist & Lyrics.ovh plain-lyrics fallbacks
    if let Some(plain_fb) = try_plain_fallbacks(http, track_id, &pairs).await {
        return Ok(plain_fb);
    }

    Err("No lyrics found for this track".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(pairs[0], ("Sơn Tùng M-TP".to_string(), "Lạc Trôi".to_string()));
        assert_eq!(
            pairs[1],
            ("Chill Music Channel".to_string(), "Lạc Trôi".to_string())
        );
    }

    #[test]
    fn parse_lrc_supports_multiple_timestamps_and_ignores_metadata() {
        let sample = "[ar:Artist]\n[00:10.50]First line\n[00:25.00][01:05.25]Chorus\n";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 3);
        assert!((lines[0].time_secs - 10.5).abs() < 0.01);
        assert_eq!(lines[0].text, "First line");
        assert!((lines[1].time_secs - 25.0).abs() < 0.01);
        assert_eq!(lines[1].text, "Chorus");
        assert!((lines[2].time_secs - 65.25).abs() < 0.01);
        assert_eq!(lines[2].text, "Chorus");
    }

    #[test]
    fn parse_lrc_supports_enhanced_word_timed_karaoke_tags() {
        let sample = "[00:12.00]<00:12.00>Good <00:12.40>things <00:12.90>fall apart\n";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Good things fall apart");
        assert_eq!(lines[0].words.len(), 3);
        assert_eq!(lines[0].words[0].text, "Good ");
        assert!((lines[0].words[1].time_secs - 12.4).abs() < 0.01);
    }

    #[test]
    fn parse_netease_yrc_extracts_word_by_word_timing() {
        let sample = "[12000,3200](12000,500,0)Hello (12500,700,0)world\n";
        let lines = parse_netease_yrc(sample);
        assert_eq!(lines.len(), 1);
        assert!((lines[0].time_secs - 12.0).abs() < 0.01);
        assert_eq!(lines[0].text, "Hello world");
        assert_eq!(lines[0].words.len(), 2);
        assert_eq!(lines[0].words[0].text, "Hello ");
        assert!((lines[0].words[0].duration_secs - 0.5).abs() < 0.01);
        assert_eq!(lines[0].words[1].text, "world");
    }
}
