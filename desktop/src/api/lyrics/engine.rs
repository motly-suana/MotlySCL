// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Smart Staggered Hedged Race coordinator for lyrics resolution.
//!
//! Minimizes latency, socket bursts, and RAM:
//! 1. Checks the 0-RAM disk cache first (`~0.3ms` hit, zero network).
//! 2. Queries the highest-priority source first (LRCLIB v2 by default, or opt-in LyricsPlus).
//! 3. Only hedges secondary sources (`NetEase` / `LRCLIB v2`) if the primary has not returned
//!    a tight `Word`/`Syllable` match within `350ms`.
//! 4. Cancels remaining in-flight futures immediately once a tight `Word`/`Syllable` match arrives,
//!    or gives word-capable sources a `1.2s` grace window after a `Line`-synced result arrives.

use std::time::Duration;

use reqwest::Client;

use super::cache::{lookup_cached_lyrics, save_cached_lyrics, CacheLookup};
use super::normalize::{detect_version_flags, extract_artist_title_pairs};
use super::providers::{
    try_lrclib, try_lyricsplus, try_netease, try_plain_fallbacks, ScoredLyrics,
};
use super::{LyricsLookupOptions, SyncPrecision, TrackLyrics};

const STAGGER_HEDGE_DELAY: Duration = Duration::from_millis(350);
const WORD_UPGRADE_GRACE: Duration = Duration::from_millis(1200);

fn is_tight_word_match(cand: &ScoredLyrics) -> bool {
    let fits_track = cand.score >= 145.0 && cand.dur_diff.is_none_or(|d| d <= 3.5);
    if cand.lyrics.instrumental {
        return fits_track;
    }
    cand.lyrics.precision >= SyncPrecision::Word && fits_track
}

fn pick_better(a: Option<ScoredLyrics>, b: Option<ScoredLyrics>) -> Option<ScoredLyrics> {
    match (a, b) {
        (Some(x), Some(y)) => {
            // Strongly prefer tight word/syllable sync over line-only sync when durations both fit.
            let x_word =
                x.lyrics.precision >= SyncPrecision::Word && x.dur_diff.is_none_or(|d| d <= 5.0);
            let y_word =
                y.lyrics.precision >= SyncPrecision::Word && y.dur_diff.is_none_or(|d| d <= 5.0);
            match (x_word, y_word) {
                (true, false) if x.score + 20.0 >= y.score => Some(x),
                (false, true) if y.score + 20.0 >= x.score => Some(y),
                _ => {
                    if y.score > x.score {
                        Some(y)
                    } else {
                        Some(x)
                    }
                }
            }
        }
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

struct LookupCtx<'a> {
    track_id: u64,
    pairs: &'a [(String, String)],
    raw_title: &'a str,
    target_ver_flags: u16,
    duration_secs: f64,
    duration_param: u64,
}

async fn race_default_lrclib_and_netease(
    http: &Client,
    ctx: &LookupCtx<'_>,
) -> (Option<ScoredLyrics>, Option<TrackLyrics>) {
    let lrclib_fut = try_lrclib(
        http,
        ctx.track_id,
        ctx.pairs,
        ctx.raw_title,
        ctx.target_ver_flags,
        ctx.duration_secs,
        ctx.duration_param,
    );
    tokio::pin!(lrclib_fut);

    let first_phase = tokio::select! {
        res = &mut lrclib_fut => Some(res),
        _ = tokio::time::sleep(STAGGER_HEDGE_DELAY) => None,
    };

    if let Some((lrc_synced, lrc_plain)) = first_phase {
        if lrc_synced.as_ref().is_some_and(is_tight_word_match) {
            return (lrc_synced, lrc_plain);
        }
        // LRCLIB finished fast without word-sync (or missed) -> query NetEase for YRC/LRC.
        // When we already hold a valid LRCLIB Line hit, bound the NetEase upgrade attempt by
        // `WORD_UPGRADE_GRACE` so a slow NetEase response never stalls lyrics we already have.
        let ne_synced = if lrc_synced.is_some() {
            tokio::time::timeout(
                WORD_UPGRADE_GRACE,
                try_netease(
                    http,
                    ctx.track_id,
                    ctx.pairs,
                    ctx.target_ver_flags,
                    ctx.duration_secs,
                ),
            )
            .await
            .ok()
            .flatten()
        } else {
            try_netease(
                http,
                ctx.track_id,
                ctx.pairs,
                ctx.target_ver_flags,
                ctx.duration_secs,
            )
            .await
        };
        return (pick_better(lrc_synced, ne_synced), lrc_plain);
    }

    // LRCLIB took >350ms -> hedge NetEase concurrently!
    let netease_fut = try_netease(
        http,
        ctx.track_id,
        ctx.pairs,
        ctx.target_ver_flags,
        ctx.duration_secs,
    );
    tokio::pin!(netease_fut);

    tokio::select! {
        (lrc_synced, lrc_plain) = &mut lrclib_fut => {
            if lrc_synced.as_ref().is_some_and(is_tight_word_match) {
                // Dropping `netease_fut` cancels the in-flight request immediately.
                return (lrc_synced, lrc_plain);
            }
            let ne_synced = tokio::time::timeout(WORD_UPGRADE_GRACE, &mut netease_fut)
                .await
                .ok()
                .flatten();
            (pick_better(lrc_synced, ne_synced), lrc_plain)
        }
        ne_synced = &mut netease_fut => {
            if ne_synced.as_ref().is_some_and(is_tight_word_match) {
                return (ne_synced, None);
            }
            let (lrc_synced, lrc_plain) =
                tokio::time::timeout(WORD_UPGRADE_GRACE, &mut lrclib_fut)
                    .await
                    .unwrap_or_default();
            (pick_better(lrc_synced, ne_synced), lrc_plain)
        }
    }
}

async fn race_with_opt_in_lyricsplus(
    http: &Client,
    ctx: &LookupCtx<'_>,
    mirror_override: Option<&str>,
) -> (Option<ScoredLyrics>, Option<TrackLyrics>) {
    let lp_fut = try_lyricsplus(
        http,
        ctx.track_id,
        ctx.pairs,
        ctx.target_ver_flags,
        ctx.duration_secs,
        ctx.duration_param,
        mirror_override,
    );
    tokio::pin!(lp_fut);

    let early_lp = tokio::select! {
        res = &mut lp_fut => Some(res),
        _ = tokio::time::sleep(STAGGER_HEDGE_DELAY) => None,
    };

    if let Some(lp_res) = early_lp {
        if lp_res.as_ref().is_some_and(is_tight_word_match) {
            return (lp_res, None);
        }
        // LyricsPlus missed or returned weak match -> run default LRCLIB + NetEase race.
        let (def_synced, lrc_plain) = race_default_lrclib_and_netease(http, ctx).await;
        return (pick_better(lp_res, def_synced), lrc_plain);
    }

    // LyricsPlus took >350ms -> hedge LRCLIB + NetEase alongside the still-running LyricsPlus.
    let fallback_fut = race_default_lrclib_and_netease(http, ctx);
    tokio::pin!(fallback_fut);

    tokio::select! {
        lp_res = &mut lp_fut => {
            if lp_res.as_ref().is_some_and(is_tight_word_match) {
                return (lp_res, None);
            }
            let (def_synced, lrc_plain) =
                tokio::time::timeout(WORD_UPGRADE_GRACE, &mut fallback_fut)
                    .await
                    .unwrap_or_default();
            (pick_better(lp_res, def_synced), lrc_plain)
        }
        (def_synced, lrc_plain) = &mut fallback_fut => {
            if def_synced.as_ref().is_some_and(is_tight_word_match) {
                return (def_synced, lrc_plain);
            }
            let lp_res = tokio::time::timeout(WORD_UPGRADE_GRACE, &mut lp_fut)
                .await
                .ok()
                .flatten();
            (pick_better(lp_res, def_synced), lrc_plain)
        }
    }
}

/// Fetches synced, word/syllable-timed karaoke, or plain lyrics using the Smart Staggered
/// Hedged Race engine, optional disk cache, and neutral no-redirect HTTPS client.
pub async fn fetch_lyrics_for_track_with_options(
    no_redirect_http: &Client,
    track_id: u64,
    title: &str,
    artist: &str,
    duration_secs: f64,
    opts: LyricsLookupOptions,
) -> Result<TrackLyrics, String> {
    // Step 0: 0-RAM Disk Cache lookup on blocking pool (~0.3ms).
    if let Some(ref cache_dir) = opts.cache_dir {
        let dir = cache_dir.clone();
        let t = title.to_string();
        let a = artist.to_string();
        let enable_lp = opts.enable_lyricsplus;
        let bypass_neg = opts.bypass_negative_cache;
        if let Ok(lookup) = tokio::task::spawn_blocking(move || {
            lookup_cached_lyrics(&dir, track_id, &t, &a, duration_secs, enable_lp, bypass_neg)
        })
        .await
        {
            match lookup {
                CacheLookup::Hit(lyrics) => return Ok(lyrics),
                CacheLookup::NegativeHit => {
                    return Err("No lyrics found for this track".to_string());
                }
                CacheLookup::Miss => {}
            }
        }
    }

    let pairs = extract_artist_title_pairs(title, artist);
    let target_ver_flags = detect_version_flags(title);
    let duration_param = if duration_secs.is_finite() && duration_secs > 1.0 {
        duration_secs.round().clamp(1.0, 86_400.0) as u64
    } else {
        180
    };
    let lookup_ctx = LookupCtx {
        track_id,
        pairs: &pairs,
        raw_title: title,
        target_ver_flags,
        duration_secs,
        duration_param,
    };

    // Step 1-2: Smart Staggered Hedged Race across synced/word-timed providers.
    let (best_synced, lrclib_plain) = if opts.enable_lyricsplus {
        race_with_opt_in_lyricsplus(
            no_redirect_http,
            &lookup_ctx,
            opts.lyricsplus_mirror.as_deref(),
        )
        .await
    } else {
        race_default_lrclib_and_netease(no_redirect_http, &lookup_ctx).await
    };

    let resolved: Option<TrackLyrics> = if let Some(best) = best_synced {
        Some(best.lyrics)
    } else if let Some(plain_lrc) = lrclib_plain {
        Some(plain_lrc)
    } else {
        // Step 3: Plain-text fallback chain (Lyrist -> Lyrics.ovh).
        try_plain_fallbacks(no_redirect_http, track_id, &pairs).await
    };

    // Step 4: Non-blocking disk cache persist (respecting Factory Reset / Clear Cache fence).
    if let Some(cache_dir) = opts.cache_dir {
        let to_save = resolved.clone();
        let t = title.to_string();
        let a = artist.to_string();
        let used_lp = opts.enable_lyricsplus;
        let epoch = opts.write_epoch;
        tokio::task::spawn_blocking(move || {
            let epoch_pair = epoch.as_ref().map(|(arc, exp)| (arc.as_ref(), *exp));
            save_cached_lyrics(
                &cache_dir,
                track_id,
                &t,
                &a,
                duration_secs,
                used_lp,
                to_save.as_ref(),
                epoch_pair,
            );
        });
    }

    resolved.ok_or_else(|| "No lyrics found for this track".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::lyrics::LyricLine;

    fn sample_scored(precision: SyncPrecision, score: f64, dur_diff: Option<f64>) -> ScoredLyrics {
        ScoredLyrics {
            lyrics: TrackLyrics {
                track_id: 1,
                synced: vec![LyricLine {
                    time_secs: 1.0,
                    end_secs: Some(3.0),
                    text: "Hi".to_string(),
                    words: Vec::new(),
                    is_background: false,
                    singer: None,
                }],
                plain: None,
                instrumental: false,
                source: Some("Test".to_string()),
                precision,
            },
            score,
            dur_diff,
        }
    }

    #[test]
    fn pick_better_prefers_word_sync_over_similarly_scored_line_sync() {
        let line_hit = sample_scored(SyncPrecision::Line, 175.0, Some(1.0));
        let word_hit = sample_scored(SyncPrecision::Word, 165.0, Some(1.5));
        let winner = pick_better(Some(line_hit), Some(word_hit)).expect("winner");
        assert_eq!(winner.lyrics.precision, SyncPrecision::Word);
    }

    #[test]
    fn tight_word_match_triggers_early_cancellation_threshold() {
        assert!(is_tight_word_match(&sample_scored(
            SyncPrecision::Syllable,
            160.0,
            Some(1.0)
        )));
        assert!(!is_tight_word_match(&sample_scored(
            SyncPrecision::Line,
            190.0,
            Some(0.5)
        )));
        assert!(!is_tight_word_match(&sample_scored(
            SyncPrecision::Word,
            160.0,
            Some(8.0)
        )));

        // Low-confidence / wrong-duration instrumental candidate must NOT short-circuit other providers.
        let mut wrong_inst = sample_scored(SyncPrecision::Plain, 70.0, Some(30.0));
        wrong_inst.lyrics.instrumental = true;
        assert!(!is_tight_word_match(&wrong_inst));

        let mut tight_inst = sample_scored(SyncPrecision::Plain, 165.0, Some(1.0));
        tight_inst.lyrics.instrumental = true;
        assert!(is_tight_word_match(&tight_inst));
    }
}
