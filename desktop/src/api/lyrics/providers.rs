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
//! and cancellation-safe RAII Circuit Breaker protection (`record_success` only after full body read).

use reqwest::header::USER_AGENT;
use reqwest::{Client, StatusCode};
use serde::Deserialize;

use super::breaker::{self, LyricsProviderId};
use super::engine::pick_better;
use super::lyricsplus::parse_lyricsplus_json;
use super::normalize::{
    candidate_passes_identity_gate, score_lyrics_candidate, synced_drift_limit_secs,
    synced_lines_fit_track_duration,
};
use super::parsers::{
    clean_netease_lines, detect_word_precision, parse_lrc, parse_lyricsfile, parse_netease_yrc,
    NetEaseCleanOutcome,
};
use super::query::LyricsQueryPlan;
use super::url_guard::{
    resolve_and_pin_custom_mirror, validate_lyricsplus_mirror_url, DEFAULT_LYRICSPLUS_MIRROR,
};
use super::{SyncPrecision, TrackLyrics, LYRICS_USER_AGENT, MAX_LYRICS_BYTES, SOURCE_TIMEOUT};

#[derive(Debug, Clone)]
pub(crate) struct ScoredLyrics {
    pub lyrics: TrackLyrics,
    pub score: f64,
    pub text_score: f64,
    pub title_sim: f64,
    pub artist_sim: f64,
    pub dur_diff: Option<f64>,
}

#[derive(Debug, Default)]
pub(crate) struct LrclibResult {
    pub synced: Option<ScoredLyrics>,
    pub plain: Option<TrackLyrics>,
    pub had_transient_error: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ProviderResult {
    pub synced: Option<ScoredLyrics>,
    pub had_transient_error: bool,
}

#[derive(Debug, Default)]
pub(crate) struct PlainResult {
    pub plain: Option<TrackLyrics>,
    pub had_transient_error: bool,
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
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    artist: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LyricsOvhResp {
    lyrics: Option<String>,
}

enum BodyReadError {
    TooLarge,
    Transport,
}

async fn read_capped_bytes(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, BodyReadError> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(BodyReadError::TooLarge);
        }
    }
    let mut buf = Vec::with_capacity(
        resp.content_length()
            .map(|n| (n as usize).min(max_bytes))
            .unwrap_or(4096),
    );
    loop {
        match tokio::time::timeout(SOURCE_TIMEOUT, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if buf.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(BodyReadError::TooLarge);
                }
                buf.extend_from_slice(&chunk);
            }
            Ok(Ok(None)) => return Ok(buf),
            Ok(Err(_)) | Err(_) => return Err(BodyReadError::Transport),
        }
    }
}

enum FetchBytesOutcome {
    Ok(Vec<u8>),
    /// Explicit HTTP 404 (missing record or unsupported v2 endpoint).
    NotFound,
    /// Non-404 client error (`400`/`403`/`422`) or oversized body (`> MAX_LYRICS_BYTES`);
    /// never marks an endpoint as unsupported.
    Rejected,
    Unavailable,
}

/// Sends a single HTTP request and reads its complete bounded body under a cancellation-safe
/// RAII [`breaker::ProbeGuard`]:
/// - Records `success` ONLY after the full response body completes cleanly.
/// - Records `transient_failure` on connect/timeout/body-read errors, `429`, `5xx`, or `3xx`.
/// - Automatically releases a `HalfOpen` probe on future drop/cancellation.
async fn send_and_read_capped(
    req: reqwest::RequestBuilder,
    provider: LyricsProviderId,
    max_bytes: usize,
) -> FetchBytesOutcome {
    let Some(guard) = breaker::try_acquire(provider) else {
        return FetchBytesOutcome::Unavailable;
    };

    match req.timeout(SOURCE_TIMEOUT).send().await {
        Ok(resp) => {
            let status = resp.status();
            if status.is_success() {
                match read_capped_bytes(resp, max_bytes).await {
                    Ok(bytes) => {
                        guard.mark_success();
                        FetchBytesOutcome::Ok(bytes)
                    }
                    Err(BodyReadError::TooLarge) => {
                        guard.mark_neutral();
                        FetchBytesOutcome::Rejected
                    }
                    Err(BodyReadError::Transport) => {
                        guard.mark_transient_failure(None);
                        FetchBytesOutcome::Unavailable
                    }
                }
            } else if status == StatusCode::NOT_FOUND {
                guard.mark_neutral();
                FetchBytesOutcome::NotFound
            } else if status == StatusCode::TOO_MANY_REQUESTS
                || status.is_server_error()
                || status.is_redirection()
            {
                let retry_after = if status == StatusCode::TOO_MANY_REQUESTS {
                    breaker::parse_retry_after(&resp)
                } else {
                    None
                };
                guard.mark_transient_failure(retry_after);
                FetchBytesOutcome::Unavailable
            } else {
                guard.mark_neutral();
                FetchBytesOutcome::Rejected
            }
        }
        Err(_) => {
            guard.mark_transient_failure(None);
            FetchBytesOutcome::Unavailable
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

fn degrade_synced_to_plain(track_id: u64, lyrics: TrackLyrics) -> Option<TrackLyrics> {
    let plain_text = lyrics.plain.or_else(|| {
        let joined: String = lyrics
            .synced
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let trimmed = joined.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    });
    plain_text.map(|p| TrackLyrics {
        track_id,
        synced: Vec::new(),
        plain: Some(p),
        instrumental: false,
        source: lyrics.source,
        precision: SyncPrecision::Plain,
    })
}

fn score_lrclib_item(
    track_id: u64,
    item: LrcLibItem,
    plan: &LyricsQueryPlan,
    duration_secs: f64,
    exact_bonus: f64,
) -> (Option<ScoredLyrics>, Option<(TrackLyrics, f64)>) {
    let cand_title = item.track_name.clone().unwrap_or_default();
    let cand_artist = item.artist_name.clone().unwrap_or_default();
    let cand_dur = item.duration;
    let Some(lyrics) = lrclib_item_to_lyrics(track_id, item) else {
        return (None, None);
    };
    let scored = score_lyrics_candidate(
        plan,
        duration_secs,
        &cand_title,
        &cand_artist,
        cand_dur,
        lyrics.precision,
    );
    if cand_title.is_empty() || !candidate_passes_identity_gate(&scored, plan) {
        return (None, None);
    }
    let plain_equiv_score = score_lyrics_candidate(
        plan,
        duration_secs,
        &cand_title,
        &cand_artist,
        cand_dur,
        SyncPrecision::Plain,
    )
    .total;
    if !lyrics.synced.is_empty() || lyrics.instrumental {
        let drift_limit = synced_drift_limit_secs(&scored, plan.target_ver_flags);
        let drift_bad = drift_limit <= 0.0 || scored.dur_diff.is_some_and(|d| d > drift_limit);
        let timeline_bad = !lyrics.synced.is_empty()
            && !synced_lines_fit_track_duration(&lyrics.synced, duration_secs, drift_limit);
        if drift_bad || timeline_bad {
            // Duration drift, tempo mismatch (Sped Up/Slowed), or out-of-range timestamps:
            // degrade cleanly to plain lyrics instead of desynced karaoke.
            if lyrics.instrumental && lyrics.synced.is_empty() && lyrics.plain.is_none() {
                return (None, None);
            }
            return (
                None,
                degrade_synced_to_plain(track_id, lyrics).map(|p| (p, plain_equiv_score)),
            );
        }
        return (
            Some(ScoredLyrics {
                lyrics,
                score: scored.total + exact_bonus,
                text_score: scored.text_score,
                title_sim: scored.title_sim,
                artist_sim: scored.artist_sim,
                dur_diff: scored.dur_diff,
            }),
            None,
        );
    }
    (None, Some((lyrics, plain_equiv_score)))
}

fn update_best_plain(best: &mut Option<(TrackLyrics, f64)>, cand: Option<(TrackLyrics, f64)>) {
    if let Some((lyrics, score)) = cand {
        if best.as_ref().is_none_or(|(_, cur)| score > *cur) {
            *best = Some((lyrics, score));
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct RankedV2Candidate {
    id: u64,
    score: f64,
    has_word_sync: bool,
    artist_sim: f64,
    dur_diff: Option<f64>,
}

fn collect_lrclib_v2_candidates(
    items: Vec<LrcLibV2SearchItem>,
    plan: &LyricsQueryPlan,
    duration_secs: f64,
    ranked_v2_ids: &mut Vec<RankedV2Candidate>,
    plain_candidate: &mut Option<(u64, f64)>,
) {
    for item in items {
        let cand_title = item.track_name.as_deref().unwrap_or_default();
        let cand_artist = item.artist_name.as_deref().unwrap_or_default();
        if cand_title.is_empty() {
            continue;
        }
        let has_real_word_sync = item.has_word_sync && item.has_lyricsfile;
        let hint_prec = if has_real_word_sync {
            SyncPrecision::Word
        } else if item.has_synced_lyrics || item.instrumental {
            SyncPrecision::Line
        } else {
            SyncPrecision::Plain
        };
        let scored = score_lyrics_candidate(
            plan,
            duration_secs,
            cand_title,
            cand_artist,
            item.duration,
            hint_prec,
        );
        if !candidate_passes_identity_gate(&scored, plan) {
            continue;
        }
        if item.has_synced_lyrics || has_real_word_sync || item.instrumental {
            let drift_limit = synced_drift_limit_secs(&scored, plan.target_ver_flags);
            if drift_limit <= 0.0 || scored.dur_diff.is_some_and(|d| d > drift_limit) {
                if item.has_plain_lyrics || item.has_synced_lyrics || item.has_word_sync {
                    // Score drifted entries on the same Plain scale so they never outrank
                    // a closer true plain entry via phantom Word/Line bonuses.
                    let plain_score = score_lyrics_candidate(
                        plan,
                        duration_secs,
                        cand_title,
                        cand_artist,
                        item.duration,
                        SyncPrecision::Plain,
                    )
                    .total;
                    if plain_candidate.is_none_or(|(_, best_s)| plain_score > best_s) {
                        *plain_candidate = Some((item.id, plain_score));
                    }
                }
                continue;
            }
            if !ranked_v2_ids.iter().any(|c| c.id == item.id) {
                ranked_v2_ids.push(RankedV2Candidate {
                    id: item.id,
                    score: scored.total,
                    has_word_sync: has_real_word_sync,
                    artist_sim: scored.artist_sim,
                    dur_diff: scored.dur_diff,
                });
            }
        } else if item.has_plain_lyrics
            && plain_candidate.is_none_or(|(_, best_s)| scored.total > best_s)
        {
            *plain_candidate = Some((item.id, scored.total));
        }
    }
}

fn has_strong_v2_candidate(ranked: &[RankedV2Candidate]) -> bool {
    ranked
        .iter()
        .any(|c| c.artist_sim >= 0.50 && c.score >= 185.0 && c.dur_diff.is_some_and(|d| d <= 3.5))
}

/// Fetches lyrics from LRCLIB using:
/// 1. Exact `/api/get` (parses `hasWordSync` + `lyricsfile` word/syllable timings)
/// 2. Structured `/api/v2/search?track_name=...&artist_name=...` (immune to the 20-item noise
///    cap of free-text `?q=Breakfast`)
/// 3. Fallback free-text `/api/v2/search?q=...` (only when structured search finds no strong hit,
///    and NEVER emitting bare generic single-word queries)
/// 4. Fetches full payload via `/api/get/{id}` for only the top 2 ranked candidates
/// 5. Automatic fallback to `/api/search` only if `/api/v2/search` is unavailable.
pub(crate) async fn try_lrclib(
    http: &Client,
    track_id: u64,
    plan: &LyricsQueryPlan,
    duration_secs: f64,
    duration_param: u64,
) -> LrclibResult {
    if breaker::is_blocked(LyricsProviderId::Lrclib) {
        return LrclibResult {
            had_transient_error: true,
            ..LrclibResult::default()
        };
    }

    let mut out = LrclibResult::default();
    let mut best_plain: Option<(TrackLyrics, f64)> = None;
    let structured_pairs: &[(String, String)] = if plan.lrclib_structured.is_empty() {
        &plan.pairs
    } else {
        &plan.lrclib_structured
    };

    // 1. Exact `/api/get` lookup across top structured `(artist, title)` pairs.
    for (q_artist, q_title) in structured_pairs.iter().take(2) {
        if q_title.is_empty() {
            continue;
        }
        let get_url = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}&duration={}",
            crate::api::percent_encode(q_artist),
            crate::api::percent_encode(q_title),
            duration_param
        );
        let req = http.get(&get_url).header(USER_AGENT, LYRICS_USER_AGENT);
        match send_and_read_capped(req, LyricsProviderId::Lrclib, MAX_LYRICS_BYTES).await {
            FetchBytesOutcome::Ok(bytes) => {
                if let Ok(item) = serde_json::from_slice::<LrcLibItem>(&bytes) {
                    let (scored, plain) =
                        score_lrclib_item(track_id, item, plan, duration_secs, 22.0);
                    if let Some(s) = scored {
                        let is_word_or_inst = (s.lyrics.precision >= SyncPrecision::Word
                            && s.title_sim >= 0.65
                            && s.artist_sim >= 0.45
                            && s.dur_diff.is_none_or(|d| d <= 3.0))
                            || (s.lyrics.instrumental
                                && s.title_sim >= 0.75
                                && s.artist_sim >= 0.70
                                && s.dur_diff.is_some_and(|d| d <= 3.0));
                        out.synced = pick_better(out.synced.take(), Some(s));
                        if is_word_or_inst {
                            out.plain = best_plain.map(|(p, _)| p);
                            return out;
                        }
                    } else {
                        update_best_plain(&mut best_plain, plain);
                    }
                }
            }
            FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
            FetchBytesOutcome::Unavailable => {
                out.had_transient_error = true;
                out.plain = best_plain.map(|(p, _)| p);
                return out;
            }
        }
    }

    let mut ranked_v2_ids: Vec<RankedV2Candidate> = Vec::new();
    let mut plain_candidate: Option<(u64, f64)> = None;
    let mut v2_supported = true;
    let mut search_aborted_transient = false;

    // 2. Structured `/api/v2/search?track_name=...&artist_name=...` (precise, zero generic noise).
    for (q_artist, q_title) in plan.lrclib_structured.iter().take(3) {
        if q_artist.is_empty() || q_title.is_empty() {
            continue;
        }
        let search_url = format!(
            "https://lrclib.net/api/v2/search?track_name={}&artist_name={}",
            crate::api::percent_encode(q_title),
            crate::api::percent_encode(q_artist)
        );
        let req = http.get(&search_url).header(USER_AGENT, LYRICS_USER_AGENT);
        match send_and_read_capped(req, LyricsProviderId::Lrclib, MAX_LYRICS_BYTES).await {
            FetchBytesOutcome::Ok(bytes) => {
                if let Ok(items) = serde_json::from_slice::<Vec<LrcLibV2SearchItem>>(&bytes) {
                    collect_lrclib_v2_candidates(
                        items,
                        plan,
                        duration_secs,
                        &mut ranked_v2_ids,
                        &mut plain_candidate,
                    );
                    if has_strong_v2_candidate(&ranked_v2_ids) {
                        break;
                    }
                }
            }
            FetchBytesOutcome::NotFound => {
                v2_supported = false;
                break;
            }
            FetchBytesOutcome::Rejected => {}
            FetchBytesOutcome::Unavailable => {
                out.had_transient_error = true;
                search_aborted_transient = true;
                break;
            }
        }
    }

    // 3. Fallback free-text `/api/v2/search?q=...` ONLY if structured search found no strong hit
    //    (e.g. distinctive multi-word reupload without artist in title).
    if v2_supported && !search_aborted_transient && !has_strong_v2_candidate(&ranked_v2_ids) {
        for trimmed in plan.lrclib_fallback_queries.iter().take(2) {
            let search_url = format!(
                "https://lrclib.net/api/v2/search?q={}",
                crate::api::percent_encode(trimmed)
            );
            let req = http.get(&search_url).header(USER_AGENT, LYRICS_USER_AGENT);
            match send_and_read_capped(req, LyricsProviderId::Lrclib, MAX_LYRICS_BYTES).await {
                FetchBytesOutcome::Ok(bytes) => {
                    if let Ok(items) = serde_json::from_slice::<Vec<LrcLibV2SearchItem>>(&bytes) {
                        collect_lrclib_v2_candidates(
                            items,
                            plan,
                            duration_secs,
                            &mut ranked_v2_ids,
                            &mut plain_candidate,
                        );
                        if ranked_v2_ids
                            .iter()
                            .any(|c| c.has_word_sync && c.score >= 200.0 && c.artist_sim >= 0.50)
                            || has_strong_v2_candidate(&ranked_v2_ids)
                        {
                            break;
                        }
                    }
                }
                FetchBytesOutcome::NotFound => {
                    v2_supported = false;
                    break;
                }
                FetchBytesOutcome::Rejected => {}
                FetchBytesOutcome::Unavailable => {
                    out.had_transient_error = true;
                    break;
                }
            }
        }
    }

    if v2_supported && !ranked_v2_ids.is_empty() {
        ranked_v2_ids.sort_by(|a, b| b.score.total_cmp(&a.score));
        for cand in ranked_v2_ids.into_iter().take(2) {
            if out.synced.as_ref().is_some_and(|b| {
                b.lyrics.precision >= SyncPrecision::Word
                    && b.artist_sim >= 0.50
                    && b.dur_diff.is_some_and(|d| d <= 3.5)
                    && b.score >= cand.score
            }) {
                break;
            }
            let by_id_url = format!("https://lrclib.net/api/get/{}", cand.id);
            let req = http.get(&by_id_url).header(USER_AGENT, LYRICS_USER_AGENT);
            match send_and_read_capped(req, LyricsProviderId::Lrclib, MAX_LYRICS_BYTES).await {
                FetchBytesOutcome::Ok(bytes) => {
                    if let Ok(item) = serde_json::from_slice::<LrcLibItem>(&bytes) {
                        let (scored, plain) =
                            score_lrclib_item(track_id, item, plan, duration_secs, 0.0);
                        if let Some(s) = scored {
                            let got_word = s.lyrics.precision >= SyncPrecision::Word
                                && s.artist_sim >= 0.45
                                && s.dur_diff.is_some_and(|d| d <= 3.0);
                            out.synced = pick_better(out.synced.take(), Some(s));
                            if got_word
                                && out
                                    .synced
                                    .as_ref()
                                    .is_some_and(|cur| cur.lyrics.precision >= SyncPrecision::Word)
                            {
                                break;
                            }
                        } else {
                            update_best_plain(&mut best_plain, plain);
                        }
                    }
                }
                FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
                FetchBytesOutcome::Unavailable => {
                    out.had_transient_error = true;
                    break;
                }
            }
        }
    }
    if v2_supported && out.synced.is_none() && !out.had_transient_error {
        if let Some((pid, cand_score)) = plain_candidate {
            if best_plain.as_ref().is_none_or(|(_, cur)| cand_score > *cur) {
                let by_id_url = format!("https://lrclib.net/api/get/{pid}");
                let req = http.get(&by_id_url).header(USER_AGENT, LYRICS_USER_AGENT);
                match send_and_read_capped(req, LyricsProviderId::Lrclib, MAX_LYRICS_BYTES).await {
                    FetchBytesOutcome::Ok(bytes) => {
                        if let Ok(item) = serde_json::from_slice::<LrcLibItem>(&bytes) {
                            let (_, plain) =
                                score_lrclib_item(track_id, item, plan, duration_secs, 0.0);
                            update_best_plain(&mut best_plain, plain);
                        }
                    }
                    FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
                    FetchBytesOutcome::Unavailable => out.had_transient_error = true,
                }
            }
        }
    } else if !v2_supported && out.synced.is_none() {
        if let Some(q) = plan.lrclib_fallback_queries.first() {
            let search_url = format!("https://lrclib.net/api/search?q={}", crate::api::percent_encode(q));
            let req = http.get(&search_url).header(USER_AGENT, LYRICS_USER_AGENT);
            match send_and_read_capped(req, LyricsProviderId::Lrclib, MAX_LYRICS_BYTES).await {
                FetchBytesOutcome::Ok(bytes) => {
                    if let Ok(items) = serde_json::from_slice::<Vec<LrcLibItem>>(&bytes) {
                        for item in items {
                            let (scored, plain) =
                                score_lrclib_item(track_id, item, plan, duration_secs, 0.0);
                            if let Some(s) = scored {
                                out.synced = pick_better(out.synced.take(), Some(s));
                            } else {
                                update_best_plain(&mut best_plain, plain);
                            }
                        }
                    }
                }
                FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
                FetchBytesOutcome::Unavailable => out.had_transient_error = true,
            }
        }
    }

    out.plain = best_plain.map(|(p, _)| p);
    out
}

/// Optional opt-in LyricsPlus (KPOE) provider: fetches syllable/word-timed JSON with
/// background vocals and duet tags over the neutral `no_redirect_http` client (`<= 4s`, `<= 512 KiB`).
pub(crate) async fn try_lyricsplus(
    no_redirect_http: &Client,
    track_id: u64,
    plan: &LyricsQueryPlan,
    duration_secs: f64,
    duration_param: u64,
    mirror_override: Option<&str>,
) -> ProviderResult {
    if breaker::is_blocked(LyricsProviderId::LyricsPlus) {
        return ProviderResult {
            synced: None,
            had_transient_error: true,
        };
    }

    let raw_mirror = mirror_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LYRICSPLUS_MIRROR);
    let Ok(base_url) = validate_lyricsplus_mirror_url(raw_mirror) else {
        return ProviderResult::default();
    };
    let pinned_client = if base_url == DEFAULT_LYRICSPLUS_MIRROR {
        None
    } else {
        match resolve_and_pin_custom_mirror(&base_url).await {
            Ok(client) => Some(client),
            Err(_) => {
                return ProviderResult {
                    synced: None,
                    had_transient_error: true,
                };
            }
        }
    };
    let active_client = pinned_client.as_ref().unwrap_or(no_redirect_http);

    let query_pairs: &[(String, String)] = if plan.lrclib_structured.is_empty() {
        &plan.pairs
    } else {
        &plan.lrclib_structured
    };

    let mut out = ProviderResult::default();
    for (q_artist, q_title) in query_pairs.iter().take(2) {
        if q_title.is_empty() {
            continue;
        }
        let url = format!(
            "{base_url}/v2/lyrics/get?title={}&artist={}&duration={duration_param}",
            crate::api::percent_encode(q_title),
            crate::api::percent_encode(q_artist)
        );
        let req = active_client
            .get(&url)
            .header(USER_AGENT, LYRICS_USER_AGENT);
        match send_and_read_capped(req, LyricsProviderId::LyricsPlus, MAX_LYRICS_BYTES).await {
            FetchBytesOutcome::Ok(bytes) => {
                let Ok(parsed) = parse_lyricsplus_json(&bytes) else {
                    continue;
                };
                // Never synthesize `cand_title = q_title` when the mirror omits title metadata;
                // require real returned title metadata to pass the strict identity gate.
                let Some(cand_title) = parsed
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let cand_artist = parsed.artist.as_deref().unwrap_or_default();
                let scored = score_lyrics_candidate(
                    plan,
                    duration_secs,
                    cand_title,
                    cand_artist,
                    parsed.duration_secs,
                    parsed.precision,
                );
                let drift_limit = synced_drift_limit_secs(&scored, plan.target_ver_flags);
                if !candidate_passes_identity_gate(&scored, plan)
                    || drift_limit <= 0.0
                    || scored.dur_diff.is_some_and(|d| d > drift_limit)
                    || !synced_lines_fit_track_duration(&parsed.lines, duration_secs, drift_limit)
                    || scored.total < 115.0
                {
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
                    score: scored.total + 8.0,
                    text_score: scored.text_score,
                    title_sim: scored.title_sim,
                    artist_sim: scored.artist_sim,
                    dur_diff: scored.dur_diff,
                };
                let is_strong = candidate.lyrics.precision >= SyncPrecision::Word
                    && candidate.title_sim >= 0.70
                    && candidate.artist_sim >= 0.50
                    && candidate.dur_diff.is_none_or(|d| d <= 3.0);
                out.synced = pick_better(out.synced.take(), Some(candidate));
                if is_strong {
                    return out;
                }
            }
            FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
            FetchBytesOutcome::Unavailable => {
                out.had_transient_error = true;
                return out;
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct RankedNetEaseSong {
    song_id: u64,
    base_score: f64,
    text_score: f64,
    title_sim: f64,
    artist_sim: f64,
    dur_diff: Option<f64>,
    drift_limit: f64,
}

fn apply_netease_cleaned(
    best: &mut Option<ScoredLyrics>,
    track_id: u64,
    cleaned: NetEaseCleanOutcome,
    meta: RankedNetEaseSong,
    duration_secs: f64,
    score_bonus: f64,
    allow_instrumental: bool,
) -> (bool, bool) {
    match cleaned {
        NetEaseCleanOutcome::Lines(parsed)
            if parsed.len() >= 3
                && synced_lines_fit_track_duration(&parsed, duration_secs, meta.drift_limit) =>
        {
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
                score: meta.base_score + score_bonus,
                text_score: meta.text_score,
                title_sim: meta.title_sim,
                artist_sim: meta.artist_sim,
                dur_diff: meta.dur_diff,
            };
            *best = pick_better(best.take(), Some(candidate));
            let is_strong = meta.title_sim >= 0.70
                && meta.artist_sim >= 0.50
                && meta.dur_diff.is_some_and(|d| d <= 3.0);
            (true, is_strong)
        }
        NetEaseCleanOutcome::Instrumental
            if allow_instrumental
                && best.is_none()
                && meta.artist_sim >= 0.50
                && meta.title_sim >= 0.75
                && meta.dur_diff.is_some_and(|d| d <= 5.0) =>
        {
            *best = Some(ScoredLyrics {
                lyrics: TrackLyrics {
                    track_id,
                    synced: Vec::new(),
                    plain: None,
                    instrumental: true,
                    source: Some("NetEase".to_string()),
                    precision: SyncPrecision::Plain,
                },
                score: meta.base_score - 15.0,
                text_score: meta.text_score,
                title_sim: meta.title_sim,
                artist_sim: meta.artist_sim,
                dur_diff: meta.dur_diff,
            });
            (true, false)
        }
        _ => (false, false),
    }
}

/// Fetches synced LRC & word-by-word YRC karaoke lyrics from NetEase Cloud Music.
pub(crate) async fn try_netease(
    http: &Client,
    track_id: u64,
    plan: &LyricsQueryPlan,
    duration_secs: f64,
) -> ProviderResult {
    if breaker::is_blocked(LyricsProviderId::NetEase) {
        return ProviderResult {
            synced: None,
            had_transient_error: true,
        };
    }

    let query_pairs: &[(String, String)] = if plan.lrclib_structured.is_empty() {
        &plan.pairs
    } else {
        &plan.lrclib_structured
    };

    let mut out = ProviderResult::default();

    for (q_artist, q_title) in query_pairs.iter().take(2) {
        let query = if q_artist.is_empty() {
            q_title.clone()
        } else {
            format!("{q_title} {q_artist}")
        };
        if query.trim().is_empty() {
            continue;
        }
        // NetEase `/api/search/get` returns plaintext JSON (whereas `/api/search/get/web`
        // now returns an AES-encrypted hex blob).
        let search_url = format!(
            "https://music.163.com/api/search/get?s={}&type=1&limit=8&offset=0",
            crate::api::percent_encode(query.trim())
        );
        let req = http
            .get(&search_url)
            .header(USER_AGENT, LYRICS_USER_AGENT)
            .header("Referer", "https://music.163.com/");
        let bytes =
            match send_and_read_capped(req, LyricsProviderId::NetEase, MAX_LYRICS_BYTES).await {
                FetchBytesOutcome::Ok(b) => b,
                FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => continue,
                FetchBytesOutcome::Unavailable => {
                    out.had_transient_error = true;
                    return out;
                }
            };
        let Ok(search) = serde_json::from_slice::<NetEaseSearchResp>(&bytes) else {
            continue;
        };
        let Some(songs) = search.result.map(|r| r.songs) else {
            continue;
        };
        if songs.is_empty() {
            continue;
        }

        let mut ranked: Vec<RankedNetEaseSong> = songs
            .iter()
            .filter_map(|s| {
                // Join with `", "` so multi-artist credits stay cleanly splittable by
                // `split_artist_credits` (joining with `" "` collapses `["Dick","PC","Tofu"]`).
                let artists_joined = s
                    .artists
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let cand_dur = (s.duration > 1000).then_some(s.duration as f64 / 1000.0);
                let scored = score_lyrics_candidate(
                    plan,
                    duration_secs,
                    &s.name,
                    &artists_joined,
                    cand_dur,
                    SyncPrecision::Line,
                );
                let drift_limit = synced_drift_limit_secs(&scored, plan.target_ver_flags);
                (candidate_passes_identity_gate(&scored, plan)
                    && drift_limit > 0.0
                    && scored.dur_diff.is_none_or(|d| d <= drift_limit))
                .then_some(RankedNetEaseSong {
                    song_id: s.id,
                    base_score: scored.total,
                    text_score: scored.text_score,
                    title_sim: scored.title_sim,
                    artist_sim: scored.artist_sim,
                    dur_diff: scored.dur_diff,
                    drift_limit,
                })
            })
            .collect();
        ranked.sort_by(|a, b| b.base_score.total_cmp(&a.base_score));

        for meta in ranked.into_iter().take(2) {
            let lyr_url = format!(
                "https://music.163.com/api/song/lyric?id={}&lv=1&yv=1&tv=1",
                meta.song_id
            );
            let lreq = http
                .get(&lyr_url)
                .header(USER_AGENT, LYRICS_USER_AGENT)
                .header("Referer", "https://music.163.com/");
            let lbytes =
                match send_and_read_capped(lreq, LyricsProviderId::NetEase, MAX_LYRICS_BYTES).await
                {
                    FetchBytesOutcome::Ok(b) => b,
                    FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => continue,
                    FetchBytesOutcome::Unavailable => {
                        out.had_transient_error = true;
                        return out;
                    }
                };
            let Ok(lbody) = serde_json::from_slice::<NetEaseLyricResp>(&lbytes) else {
                continue;
            };

            if let Some(yrc_raw) = lbody.yrc.and_then(|b| b.lyric) {
                let (accepted, strong) = apply_netease_cleaned(
                    &mut out.synced,
                    track_id,
                    clean_netease_lines(parse_netease_yrc(&yrc_raw)),
                    meta,
                    duration_secs,
                    16.0,
                    false,
                );
                if strong {
                    return out;
                }
                if accepted {
                    continue;
                }
            }

            if let Some(lrc_raw) = lbody.lrc.and_then(|b| b.lyric) {
                let (_, strong) = apply_netease_cleaned(
                    &mut out.synced,
                    track_id,
                    clean_netease_lines(parse_lrc(&lrc_raw)),
                    meta,
                    duration_secs,
                    0.0,
                    true,
                );
                if strong {
                    return out;
                }
            }
        }
    }
    out
}

/// Plain-text lyrics fallback chain (`Lyrist` -> `Lyrics.ovh`), guarded by Circuit Breakers.
pub(crate) async fn try_plain_fallbacks(
    http: &Client,
    track_id: u64,
    plan: &LyricsQueryPlan,
    duration_secs: f64,
) -> PlainResult {
    let mut out = PlainResult::default();
    let lyrist_pairs: &[(String, String)] = if plan.lrclib_structured.is_empty() {
        &plan.pairs
    } else {
        &plan.lrclib_structured
    };

    for (q_artist, q_title) in lyrist_pairs.iter().take(2) {
        if q_artist.is_empty() || q_title.is_empty() {
            continue;
        }
        if breaker::is_blocked(LyricsProviderId::Lyrist) {
            out.had_transient_error = true;
            break;
        }
        let lyrist_url = format!(
            "https://lyrist.vercel.app/api/{}/{}",
            crate::api::percent_encode(q_title),
            crate::api::percent_encode(q_artist)
        );
        let req = http.get(&lyrist_url).header(USER_AGENT, LYRICS_USER_AGENT);
        match send_and_read_capped(req, LyricsProviderId::Lyrist, MAX_LYRICS_BYTES).await {
            FetchBytesOutcome::Ok(bytes) => {
                if let Ok(body) = serde_json::from_slice::<LyristResp>(&bytes) {
                    let meta_ok = match body.title.as_deref().map(str::trim) {
                        Some(ct) if !ct.is_empty() => {
                            let ca = body.artist.as_deref().unwrap_or_default();
                            let scored = score_lyrics_candidate(
                                plan,
                                duration_secs,
                                ct,
                                ca,
                                None,
                                SyncPrecision::Plain,
                            );
                            candidate_passes_identity_gate(&scored, plan)
                        }
                        _ => false,
                    };
                    if meta_ok {
                        if let Some(txt) = body
                            .lyrics
                            .map(|s| s.trim().to_string())
                            .filter(|s| s.len() > 24)
                        {
                            out.plain = Some(TrackLyrics {
                                track_id,
                                synced: Vec::new(),
                                plain: Some(txt),
                                instrumental: false,
                                source: Some("Lyrist".to_string()),
                                precision: SyncPrecision::Plain,
                            });
                            return out;
                        }
                    }
                }
            }
            FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
            FetchBytesOutcome::Unavailable => {
                out.had_transient_error = true;
                break;
            }
        }
    }

    // Lyrics.ovh returns no title/artist/duration metadata to cross-verify; query ONLY grounded
    // pairs so bare generic titles on reupload channels cannot pull unrelated lyrics.
    for (q_artist, q_title) in plan.ovh_pairs.iter().take(2) {
        if q_artist.is_empty() || q_title.is_empty() {
            continue;
        }
        if breaker::is_blocked(LyricsProviderId::LyricsOvh) {
            out.had_transient_error = true;
            break;
        }
        let ovh_url = format!(
            "https://api.lyrics.ovh/v1/{}/{}",
            crate::api::percent_encode(q_artist),
            crate::api::percent_encode(q_title)
        );
        let req = http.get(&ovh_url).header(USER_AGENT, LYRICS_USER_AGENT);
        match send_and_read_capped(req, LyricsProviderId::LyricsOvh, MAX_LYRICS_BYTES).await {
            FetchBytesOutcome::Ok(bytes) => {
                if let Ok(body) = serde_json::from_slice::<LyricsOvhResp>(&bytes) {
                    if let Some(txt) = body
                        .lyrics
                        .map(|s| s.trim().to_string())
                        .filter(|s| s.len() > 24)
                    {
                        out.plain = Some(TrackLyrics {
                            track_id,
                            synced: Vec::new(),
                            plain: Some(txt),
                            instrumental: false,
                            source: Some("Lyrics.ovh".to_string()),
                            precision: SyncPrecision::Plain,
                        });
                        return out;
                    }
                }
            }
            FetchBytesOutcome::NotFound | FetchBytesOutcome::Rejected => {}
            FetchBytesOutcome::Unavailable => {
                out.had_transient_error = true;
                break;
            }
        }
    }
    out
}
