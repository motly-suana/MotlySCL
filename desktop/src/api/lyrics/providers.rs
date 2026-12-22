// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Individual network lyrics providers:
//! - **LRCLIB v2** (`/api/get` + `/api/v2/search` + `/api/get/{id}` with `lyricsfile` word-sync)
//! - **LyricsPlus (KPOE)** (opt-in `/v2/lyrics/get` syllable-sync + background vocals + duet)
//! - **NetEase Cloud Music** (`YRC` word-sync + `LRC`)
//! - **Lyrist** & **Lyrics.ovh** (plain fallback)
//!
//! Every provider runs over the neutral `no_redirect_http` client (HTTPS-only, zero redirects,
//! zero SoundCloud auth headers), strict `<= 4s` per-request timeout, `<= 512 KiB` response cap,
//! and per-provider Circuit Breaker protection.

use reqwest::header::USER_AGENT;
use reqwest::{Client, StatusCode};
use serde::Deserialize;

use super::breaker::{self, LyricsProviderId};
use super::normalize::{score_lyrics_candidate, strip_soundcloud_noise};
use super::parsers::{
    detect_word_precision, parse_lrc, parse_lyricsfile, parse_lyricsplus_json, parse_netease_yrc,
};
use super::url_guard::{
    resolve_and_pin_custom_mirror, validate_lyricsplus_mirror_url, DEFAULT_LYRICSPLUS_MIRROR,
};
use super::{SyncPrecision, TrackLyrics, LYRICS_USER_AGENT, MAX_LYRICS_BYTES, SOURCE_TIMEOUT};

#[derive(Debug, Clone)]
pub(crate) struct ScoredLyrics {
    pub lyrics: TrackLyrics,
    pub score: f64,
    pub dur_diff: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibItem {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    synced_lyrics: Option<String>,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    has_word_sync: bool,
    #[serde(default)]
    lyricsfile: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibV2SearchItem {
    id: u64,
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    has_word_sync: bool,
    #[serde(default)]
    has_synced_lyrics: bool,
    #[serde(default)]
    has_plain_lyrics: bool,
    #[serde(default)]
    has_lyricsfile: bool,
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
struct NetEaseArtist {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct NetEaseSong {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    artists: Vec<NetEaseArtist>,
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

async fn read_capped_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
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
    Ok(buf)
}

async fn read_capped_json<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<T, String> {
    let buf = read_capped_bytes(resp, max_bytes).await?;
    serde_json::from_slice(&buf).map_err(|e| format!("Lyrics JSON parse error: {e}"))
}

enum SendOutcome {
    Ok(reqwest::Response),
    NotFound,
    Unavailable,
}

async fn send_guarded(req: reqwest::RequestBuilder, provider: LyricsProviderId) -> SendOutcome {
    match req.timeout(SOURCE_TIMEOUT).send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                breaker::record_success(provider);
                SendOutcome::Ok(resp)
            } else if status == StatusCode::NOT_FOUND {
                breaker::record_neutral(provider);
                SendOutcome::NotFound
            } else if status == StatusCode::TOO_MANY_REQUESTS
                || status.is_server_error()
                || status.is_redirection()
            {
                let retry_after = if status == StatusCode::TOO_MANY_REQUESTS {
                    breaker::parse_retry_after(&resp)
                } else {
                    None
                };
                breaker::record_transient_failure(provider, retry_after);
                SendOutcome::Unavailable
            } else {
                breaker::record_neutral(provider);
                SendOutcome::NotFound
            }
        }
        Err(_) => {
            breaker::record_transient_failure(provider, None);
            SendOutcome::Unavailable
        }
    }
}

fn lrclib_item_to_lyrics(track_id: u64, item: LrcLibItem) -> Option<TrackLyrics> {
    // 1. Prefer LRCLIB v2 `lyricsfile` word/syllable sync whenever available & valid.
    if item.has_word_sync {
        if let Some(ref lf_raw) = item.lyricsfile {
            if !lf_raw.trim().is_empty() {
                if let Ok(parsed) = parse_lyricsfile(lf_raw) {
                    if !parsed.lines.is_empty() && parsed.precision >= SyncPrecision::Word {
                        let plain = item
                            .plain_lyrics
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        return Some(TrackLyrics {
                            track_id,
                            synced: parsed.lines,
                            plain,
                            instrumental: item.instrumental || parsed.instrumental,
                            source: Some("LRCLib".to_string()),
                            precision: parsed.precision,
                        });
                    }
                }
            }
        }
    }

    // 2. Fall back to standard / Enhanced LRC `syncedLyrics`, then `lyricsfile` line-sync.
    let mut synced = item
        .synced_lyrics
        .as_deref()
        .map(parse_lrc)
        .unwrap_or_default();
    if synced.is_empty() {
        if let Some(ref lf_raw) = item.lyricsfile {
            if let Ok(parsed) = parse_lyricsfile(lf_raw) {
                synced = parsed.lines;
            }
        }
    }
    let plain = item
        .plain_lyrics
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if synced.is_empty() && plain.is_none() && !item.instrumental {
        return None;
    }
    let precision = if synced.is_empty() {
        SyncPrecision::Plain
    } else {
        detect_word_precision(&synced)
    };
    Some(TrackLyrics {
        track_id,
        synced,
        plain,
        instrumental: item.instrumental,
        source: Some("LRCLib".to_string()),
        precision,
    })
}

fn score_lrclib_item(
    track_id: u64,
    item: LrcLibItem,
    pairs: &[(String, String)],
    target_ver_flags: u16,
    duration_secs: f64,
    exact_bonus: f64,
) -> (Option<ScoredLyrics>, Option<TrackLyrics>) {
    let cand_title = item.track_name.clone().unwrap_or_default();
    let cand_artist = item.artist_name.clone().unwrap_or_default();
    let cand_dur = item.duration;
    let Some(lyrics) = lrclib_item_to_lyrics(track_id, item) else {
        return (None, None);
    };
    if !lyrics.synced.is_empty() || lyrics.instrumental {
        let (score, dur_diff) = score_lyrics_candidate(
            pairs,
            target_ver_flags,
            duration_secs,
            &cand_title,
            &cand_artist,
            cand_dur,
            lyrics.precision,
        );
        return (
            Some(ScoredLyrics {
                lyrics,
                score: score + exact_bonus,
                dur_diff,
            }),
            None,
        );
    }
    (None, Some(lyrics))
}

/// Fetches lyrics from LRCLIB using:
/// 1. Exact `/api/get` (now parses `hasWordSync` + `lyricsfile` word/syllable timings)
/// 2. Metadata-only `/api/v2/search` -> ranks candidates -> fetches full payload via `/api/get/{id}`
///    for only the top 2 matches (drastically cutting RAM & bandwidth vs v1 `/api/search`)
/// 3. Automatic fallback to `/api/search` only if `/api/v2/search` is unavailable.
pub(crate) async fn try_lrclib(
    http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
    raw_title: &str,
    target_ver_flags: u16,
    duration_secs: f64,
    duration_param: u64,
) -> (Option<ScoredLyrics>, Option<TrackLyrics>) {
    if !breaker::can_attempt(LyricsProviderId::Lrclib) {
        return (None, None);
    }

    let mut best_synced: Option<ScoredLyrics> = None;
    let mut plain_fallback: Option<TrackLyrics> = None;

    // 1. Exact `/api/get` lookup across normalized `(artist, title)` pairs.
    for (q_artist, q_title) in pairs.iter().take(2) {
        if q_title.is_empty() {
            continue;
        }
        let get_url = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}&duration={}",
            urlencoding::encode(q_artist),
            urlencoding::encode(q_title),
            duration_param
        );
        let req = http.get(&get_url).header(USER_AGENT, LYRICS_USER_AGENT);
        match send_guarded(req, LyricsProviderId::Lrclib).await {
            SendOutcome::Ok(resp) => {
                if let Ok(item) = read_capped_json::<LrcLibItem>(resp, MAX_LYRICS_BYTES).await {
                    let (scored, plain) = score_lrclib_item(
                        track_id,
                        item,
                        pairs,
                        target_ver_flags,
                        duration_secs,
                        22.0,
                    );
                    if let Some(s) = scored {
                        let is_word_or_inst =
                            s.lyrics.precision >= SyncPrecision::Word || s.lyrics.instrumental;
                        if best_synced.as_ref().is_none_or(|cur| s.score > cur.score) {
                            best_synced = Some(s);
                        }
                        // Return immediately if exact match already carries word/syllable sync!
                        if is_word_or_inst {
                            return (best_synced, plain_fallback);
                        }
                    } else if plain_fallback.is_none() {
                        plain_fallback = plain;
                    }
                }
            }
            SendOutcome::NotFound => {}
            SendOutcome::Unavailable => return (best_synced, plain_fallback),
        }
    }

    // 2. Deduplicated search queries for `/api/v2/search` (metadata-only, tiny JSON).
    let mut queries: Vec<String> = Vec::with_capacity(3);
    for (a, t) in pairs.iter().take(2) {
        let combined = format!("{a} {t}");
        for cand in [combined.as_str(), t.as_str()] {
            let trimmed = cand.trim();
            if !trimmed.is_empty() && !queries.iter().any(|e| e.eq_ignore_ascii_case(trimmed)) {
                queries.push(trimmed.to_string());
            }
        }
    }
    let raw_t = strip_soundcloud_noise(raw_title);
    if !raw_t.is_empty() && !queries.iter().any(|e| e.eq_ignore_ascii_case(&raw_t)) {
        queries.push(raw_t);
    }

    let mut ranked_v2_ids: Vec<(u64, f64, bool)> = Vec::new();
    let mut plain_candidate_id: Option<u64> = None;
    let mut v2_supported = true;

    for trimmed in queries.iter().take(2) {
        let search_url = format!(
            "https://lrclib.net/api/v2/search?q={}",
            urlencoding::encode(trimmed)
        );
        let req = http.get(&search_url).header(USER_AGENT, LYRICS_USER_AGENT);
        match send_guarded(req, LyricsProviderId::Lrclib).await {
            SendOutcome::Ok(resp) => {
                if let Ok(items) =
                    read_capped_json::<Vec<LrcLibV2SearchItem>>(resp, MAX_LYRICS_BYTES).await
                {
                    for item in items {
                        let cand_title = item.track_name.as_deref().unwrap_or_default();
                        let cand_artist = item.artist_name.as_deref().unwrap_or_default();
                        if item.has_synced_lyrics || item.has_word_sync || item.instrumental {
                            let hint_prec = if item.has_word_sync && item.has_lyricsfile {
                                SyncPrecision::Word
                            } else {
                                SyncPrecision::Line
                            };
                            let (score, dur_diff) = score_lyrics_candidate(
                                pairs,
                                target_ver_flags,
                                duration_secs,
                                cand_title,
                                cand_artist,
                                item.duration,
                                hint_prec,
                            );
                            if dur_diff.is_some_and(|d| d > 25.0) && !ranked_v2_ids.is_empty() {
                                continue;
                            }
                            if !ranked_v2_ids.iter().any(|(id, _, _)| *id == item.id) {
                                ranked_v2_ids.push((item.id, score, item.has_word_sync));
                            }
                        } else if item.has_plain_lyrics && plain_candidate_id.is_none() {
                            plain_candidate_id = Some(item.id);
                        }
                    }
                    // Early exit once we already see a strong word-synced metadata candidate.
                    if ranked_v2_ids
                        .iter()
                        .any(|&(_, score, ws)| ws && score >= 155.0)
                    {
                        break;
                    }
                }
            }
            SendOutcome::NotFound => {
                v2_supported = false;
                break;
            }
            SendOutcome::Unavailable => return (best_synced, plain_fallback),
        }
    }

    if v2_supported && !ranked_v2_ids.is_empty() {
        ranked_v2_ids.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (id, est_score, _) in ranked_v2_ids.into_iter().take(2) {
            // Skip network call if our existing exact `/api/get` match already beats this candidate.
            if best_synced
                .as_ref()
                .is_some_and(|b| b.lyrics.precision >= SyncPrecision::Word && b.score >= est_score)
            {
                break;
            }
            let by_id_url = format!("https://lrclib.net/api/get/{id}");
            let req = http.get(&by_id_url).header(USER_AGENT, LYRICS_USER_AGENT);
            match send_guarded(req, LyricsProviderId::Lrclib).await {
                SendOutcome::Ok(resp) => {
                    if let Ok(item) = read_capped_json::<LrcLibItem>(resp, MAX_LYRICS_BYTES).await {
                        let (scored, plain) = score_lrclib_item(
                            track_id,
                            item,
                            pairs,
                            target_ver_flags,
                            duration_secs,
                            0.0,
                        );
                        if let Some(s) = scored {
                            let got_word = s.lyrics.precision >= SyncPrecision::Word
                                && s.dur_diff.is_some_and(|d| d <= 3.5);
                            if best_synced.as_ref().is_none_or(|cur| s.score > cur.score) {
                                best_synced = Some(s);
                            }
                            if got_word {
                                break;
                            }
                        } else if plain_fallback.is_none() {
                            plain_fallback = plain;
                        }
                    }
                }
                SendOutcome::NotFound => {}
                SendOutcome::Unavailable => break,
            }
        }
    } else if v2_supported && best_synced.is_none() && plain_fallback.is_none() {
        if let Some(pid) = plain_candidate_id {
            let by_id_url = format!("https://lrclib.net/api/get/{pid}");
            let req = http.get(&by_id_url).header(USER_AGENT, LYRICS_USER_AGENT);
            if let SendOutcome::Ok(resp) = send_guarded(req, LyricsProviderId::Lrclib).await {
                if let Ok(item) = read_capped_json::<LrcLibItem>(resp, MAX_LYRICS_BYTES).await {
                    let (_, plain) = score_lrclib_item(
                        track_id,
                        item,
                        pairs,
                        target_ver_flags,
                        duration_secs,
                        0.0,
                    );
                    plain_fallback = plain;
                }
            }
        }
    } else if !v2_supported && best_synced.is_none() {
        // Graceful fallback to v1 `/api/search` only if `/api/v2/search` ever becomes unavailable.
        if let Some(q) = queries.first() {
            let search_url = format!("https://lrclib.net/api/search?q={}", urlencoding::encode(q));
            let req = http.get(&search_url).header(USER_AGENT, LYRICS_USER_AGENT);
            if let SendOutcome::Ok(resp) = send_guarded(req, LyricsProviderId::Lrclib).await {
                if let Ok(items) = read_capped_json::<Vec<LrcLibItem>>(resp, MAX_LYRICS_BYTES).await
                {
                    for item in items {
                        let (scored, plain) = score_lrclib_item(
                            track_id,
                            item,
                            pairs,
                            target_ver_flags,
                            duration_secs,
                            0.0,
                        );
                        if let Some(s) = scored {
                            if best_synced.as_ref().is_none_or(|cur| s.score > cur.score) {
                                best_synced = Some(s);
                            }
                        } else if plain_fallback.is_none() {
                            plain_fallback = plain;
                        }
                    }
                }
            }
        }
    }

    (best_synced, plain_fallback)
}

/// Optional opt-in LyricsPlus (KPOE) provider: fetches syllable/word-timed JSON with
/// background vocals and duet tags over the neutral `no_redirect_http` client (`<= 4s`, `<= 512 KiB`).
pub(crate) async fn try_lyricsplus(
    no_redirect_http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
    target_ver_flags: u16,
    duration_secs: f64,
    duration_param: u64,
    mirror_override: Option<&str>,
) -> Option<ScoredLyrics> {
    if !breaker::can_attempt(LyricsProviderId::LyricsPlus) {
        return None;
    }

    let raw_mirror = mirror_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LYRICSPLUS_MIRROR);
    let base_url = validate_lyricsplus_mirror_url(raw_mirror).ok()?;
    let pinned_client = if base_url == DEFAULT_LYRICSPLUS_MIRROR {
        None
    } else {
        match resolve_and_pin_custom_mirror(&base_url).await {
            Ok(client) => Some(client),
            Err(_) => {
                breaker::record_neutral(LyricsProviderId::LyricsPlus);
                return None;
            }
        }
    };
    let active_client = pinned_client.as_ref().unwrap_or(no_redirect_http);

    let mut best_match: Option<ScoredLyrics> = None;
    for (q_artist, q_title) in pairs.iter().take(2) {
        if q_title.is_empty() {
            continue;
        }
        let url = format!(
            "{base_url}/v2/lyrics/get?title={}&artist={}&duration={duration_param}",
            urlencoding::encode(q_title),
            urlencoding::encode(q_artist)
        );
        let req = active_client
            .get(&url)
            .header(USER_AGENT, LYRICS_USER_AGENT);
        match send_guarded(req, LyricsProviderId::LyricsPlus).await {
            SendOutcome::Ok(resp) => {
                let Ok(bytes) = read_capped_bytes(resp, MAX_LYRICS_BYTES).await else {
                    continue;
                };
                let Ok(parsed) = parse_lyricsplus_json(&bytes) else {
                    continue;
                };
                let cand_title = parsed.title.as_deref().unwrap_or(q_title);
                let cand_artist = parsed.artist.as_deref().unwrap_or(q_artist);
                let (score, dur_diff) = score_lyrics_candidate(
                    pairs,
                    target_ver_flags,
                    duration_secs,
                    cand_title,
                    cand_artist,
                    parsed.duration_secs,
                    parsed.precision,
                );
                // Guard against unrelated wrong-track matches returned by fuzzy upstreams.
                if dur_diff.is_some_and(|d| d > 16.0) || score < 60.0 {
                    continue;
                }
                let candidate = ScoredLyrics {
                    lyrics: TrackLyrics {
                        track_id,
                        synced: parsed.lines,
                        plain: None,
                        instrumental: false,
                        source: Some("LyricsPlus".to_string()),
                        precision: parsed.precision,
                    },
                    score: score + 8.0,
                    dur_diff,
                };
                let is_strong = candidate.lyrics.precision >= SyncPrecision::Word
                    && candidate.dur_diff.is_none_or(|d| d <= 4.0);
                if best_match
                    .as_ref()
                    .is_none_or(|cur| candidate.score > cur.score)
                {
                    best_match = Some(candidate);
                }
                if is_strong {
                    return best_match;
                }
            }
            SendOutcome::NotFound => {}
            SendOutcome::Unavailable => return best_match,
        }
    }
    best_match
}

/// Fetches synced LRC & word-by-word YRC karaoke lyrics from NetEase Cloud Music.
pub(crate) async fn try_netease(
    http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
    target_ver_flags: u16,
    duration_secs: f64,
) -> Option<ScoredLyrics> {
    if !breaker::can_attempt(LyricsProviderId::NetEase) {
        return None;
    }

    let mut best_match: Option<ScoredLyrics> = None;

    for (q_artist, q_title) in pairs.iter().take(2) {
        let query = if q_artist.is_empty() {
            q_title.clone()
        } else {
            format!("{q_title} {q_artist}")
        };
        let search_url = format!(
            "https://music.163.com/api/search/get/web?s={}&type=1&limit=8&offset=0",
            urlencoding::encode(query.trim())
        );
        let req = http
            .get(&search_url)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .header("Referer", "https://music.163.com/");
        let resp = match send_guarded(req, LyricsProviderId::NetEase).await {
            SendOutcome::Ok(r) => r,
            SendOutcome::NotFound => continue,
            SendOutcome::Unavailable => return best_match,
        };
        let Ok(search) = read_capped_json::<NetEaseSearchResp>(resp, MAX_LYRICS_BYTES).await else {
            continue;
        };
        let Some(songs) = search.result.map(|r| r.songs) else {
            continue;
        };
        if songs.is_empty() {
            continue;
        }

        let mut ranked: Vec<(u64, f64, Option<f64>)> = songs
            .iter()
            .map(|s| {
                let artists_joined = s
                    .artists
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let cand_dur = (s.duration > 1000).then_some(s.duration as f64 / 1000.0);
                let (score, dur_diff) = score_lyrics_candidate(
                    pairs,
                    target_ver_flags,
                    duration_secs,
                    &s.name,
                    &artists_joined,
                    cand_dur,
                    SyncPrecision::Line,
                );
                (s.id, score, dur_diff)
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

        for (song_id, base_score, dur_diff) in ranked.into_iter().take(2) {
            if dur_diff.is_some_and(|d| d > 22.0) && best_match.is_some() {
                continue;
            }
            let lyr_url =
                format!("https://music.163.com/api/song/lyric?id={song_id}&lv=1&yv=1&tv=1");
            let lreq = http
                .get(&lyr_url)
                .header(USER_AGENT, LYRICS_USER_AGENT)
                .header("Referer", "https://music.163.com/");
            let lresp = match send_guarded(lreq, LyricsProviderId::NetEase).await {
                SendOutcome::Ok(r) => r,
                SendOutcome::NotFound => continue,
                SendOutcome::Unavailable => return best_match,
            };
            let Ok(lbody) = read_capped_json::<NetEaseLyricResp>(lresp, MAX_LYRICS_BYTES).await
            else {
                continue;
            };

            if let Some(yrc_raw) = lbody.yrc.and_then(|b| b.lyric) {
                let parsed = parse_netease_yrc(&yrc_raw);
                if parsed.len() >= 3 {
                    let precision = detect_word_precision(&parsed);
                    let candidate = ScoredLyrics {
                        lyrics: TrackLyrics {
                            track_id,
                            synced: parsed,
                            plain: None,
                            instrumental: false,
                            source: Some("NetEase".to_string()),
                            precision,
                        },
                        score: base_score + 16.0,
                        dur_diff,
                    };
                    if best_match
                        .as_ref()
                        .is_none_or(|cur| candidate.score > cur.score)
                    {
                        best_match = Some(candidate);
                    }
                    if dur_diff.is_some_and(|d| d <= 3.0) {
                        return best_match;
                    }
                    continue;
                }
            }
            if let Some(lrc_raw) = lbody.lrc.and_then(|b| b.lyric) {
                let parsed = parse_lrc(&lrc_raw);
                if parsed.len() >= 3 {
                    let precision = detect_word_precision(&parsed);
                    let candidate = ScoredLyrics {
                        lyrics: TrackLyrics {
                            track_id,
                            synced: parsed,
                            plain: None,
                            instrumental: false,
                            source: Some("NetEase".to_string()),
                            precision,
                        },
                        score: base_score,
                        dur_diff,
                    };
                    if best_match
                        .as_ref()
                        .is_none_or(|cur| candidate.score > cur.score)
                    {
                        best_match = Some(candidate);
                    }
                    if dur_diff.is_some_and(|d| d <= 3.0) {
                        return best_match;
                    }
                }
            }
        }
    }
    best_match
}

/// Plain-text lyrics fallback chain (`Lyrist` -> `Lyrics.ovh`), guarded by Circuit Breakers.
pub(crate) async fn try_plain_fallbacks(
    http: &Client,
    track_id: u64,
    pairs: &[(String, String)],
) -> Option<TrackLyrics> {
    for (q_artist, q_title) in pairs.iter().take(2) {
        if q_artist.is_empty() || q_title.is_empty() {
            continue;
        }

        if breaker::can_attempt(LyricsProviderId::Lyrist) {
            let lyrist_url = format!(
                "https://lyrist.vercel.app/api/{}/{}",
                urlencoding::encode(q_title),
                urlencoding::encode(q_artist)
            );
            let req = http.get(&lyrist_url).header(USER_AGENT, LYRICS_USER_AGENT);
            if let SendOutcome::Ok(resp) = send_guarded(req, LyricsProviderId::Lyrist).await {
                if let Ok(body) = read_capped_json::<LyristResp>(resp, MAX_LYRICS_BYTES).await {
                    if let Some(txt) = body
                        .lyrics
                        .map(|s| s.trim().to_string())
                        .filter(|s| s.len() > 24)
                    {
                        return Some(TrackLyrics {
                            track_id,
                            synced: Vec::new(),
                            plain: Some(txt),
                            instrumental: false,
                            source: Some("Lyrist".to_string()),
                            precision: SyncPrecision::Plain,
                        });
                    }
                }
            }
        }

        if breaker::can_attempt(LyricsProviderId::LyricsOvh) {
            let ovh_url = format!(
                "https://api.lyrics.ovh/v1/{}/{}",
                urlencoding::encode(q_artist),
                urlencoding::encode(q_title)
            );
            let req = http.get(&ovh_url).header(USER_AGENT, LYRICS_USER_AGENT);
            if let SendOutcome::Ok(resp) = send_guarded(req, LyricsProviderId::LyricsOvh).await {
                if let Ok(body) = read_capped_json::<LyricsOvhResp>(resp, MAX_LYRICS_BYTES).await {
                    if let Some(txt) = body
                        .lyrics
                        .map(|s| s.trim().to_string())
                        .filter(|s| s.len() > 24)
                    {
                        return Some(TrackLyrics {
                            track_id,
                            synced: Vec::new(),
                            plain: Some(txt),
                            instrumental: false,
                            source: Some("Lyrics.ovh".to_string()),
                            precision: SyncPrecision::Plain,
                        });
                    }
                }
            }
        }
    }
    None
}
