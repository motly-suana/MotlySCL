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
//!    applies the `1.2s` word-upgrade grace window STRICTLY when a usable synced result already
//!    exists (never prematurely cutting a running lookup after a miss), and never negative-caches
//!    transient network/provider unavailability.

use std::future::Future;
use std::time::Duration;

use reqwest::Client;

use super::cache::{lookup_cached_lyrics, save_cached_lyrics, CacheLookup};
use super::providers::{
    try_lrclib, try_lyricsplus, try_netease, try_plain_fallbacks, LrclibResult, ProviderResult,
    ScoredLyrics,
};
use super::query::LyricsQueryPlan;
use super::url_guard::{validate_lyricsplus_mirror_url, DEFAULT_LYRICSPLUS_MIRROR};
use super::{LyricsLookupOptions, SyncPrecision, TrackLyrics};

const STAGGER_HEDGE_DELAY: Duration = Duration::from_millis(350);
const WORD_UPGRADE_GRACE: Duration = Duration::from_millis(1200);

fn is_tight_word_match(cand: &ScoredLyrics) -> bool {
    let verified_artist = cand.artist_sim >= 0.45 && cand.text_score >= 95.0;
    let strong_reupload = cand.title_sim >= 0.90
        && cand.text_score >= 75.0
        && cand.dur_diff.is_some_and(|d| d <= 2.5);
    let fits_track = cand.title_sim >= 0.65
        && (verified_artist || strong_reupload)
        && cand.score >= 180.0
        && cand.dur_diff.is_none_or(|d| d <= 3.0);
    if cand.lyrics.instrumental {
        return fits_track;
    }
    cand.lyrics.precision >= SyncPrecision::Word && fits_track
}

fn word_beats_line(word: &ScoredLyrics, line: &ScoredLyrics) -> bool {
    // Never let a weaker artist or title match steal the win via word-sync precision bonuses.
    if word.artist_sim + 0.15 < line.artist_sim || word.title_sim + 0.15 < line.title_sim {
        return false;
    }
    // Never prefer a noticeably drifting word-sync match over a tightly-synced line-sync match.
    let timing_ok = match (word.dur_diff, line.dur_diff) {
        (Some(wd), Some(ld)) => wd <= 4.0 && wd <= ld + 2.5,
        (Some(wd), None) => wd <= 8.0,
        (None, Some(ld)) => {
            (word.artist_sim >= 0.85 && word.title_sim >= 0.90)
                || (ld > 2.5 && word.artist_sim >= 0.70 && word.title_sim >= 0.85)
        }
        (None, None) => true,
    };
    if !timing_ok {
        return false;
    }
    let upgrade_margin = if word.lyrics.precision == SyncPrecision::Syllable
        && word.artist_sim >= 0.85
        && word.title_sim >= 0.90
    {
        25.0
    } else if word.lyrics.precision == SyncPrecision::Syllable {
        15.0
    } else {
        10.0
    };
    word.score + upgrade_margin >= line.score
}

pub(crate) fn pick_better(
    a: Option<ScoredLyrics>,
    b: Option<ScoredLyrics>,
) -> Option<ScoredLyrics> {
    match (a, b) {
        (Some(x), Some(y)) => {
            let x_word = x.lyrics.precision >= SyncPrecision::Word;
            let y_word = y.lyrics.precision >= SyncPrecision::Word;
            match (x_word, y_word) {
                // Explicitly gate Word-vs-Line so a blocked weaker-artist or drifting word-sync
                // cannot fall through and win purely via its +15/+20/+16 precision bonuses.
                (true, false) => {
                    if word_beats_line(&x, &y) {
                        Some(x)
                    } else {
                        Some(y)
                    }
                }
                (false, true) => {
                    if word_beats_line(&y, &x) {
                        Some(y)
                    } else {
                        Some(x)
                    }
                }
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

/// Awaits `secondary` bounded by `grace` ONLY when `already_has_synced` is true;
/// otherwise awaits `secondary` without an artificial early cutoff so a fast miss/open-breaker
/// on one provider never cancels a healthy in-flight provider.
async fn await_upgrade_or_full<T, F>(already_has_synced: bool, grace: Duration, secondary: F) -> T
where
    T: Default,
    F: Future<Output = T>,
{
    if already_has_synced {
        tokio::time::timeout(grace, secondary)
            .await
            .unwrap_or_default()
    } else {
        secondary.await
    }
}

struct LookupCtx<'a> {
    track_id: u64,
    plan: &'a LyricsQueryPlan,
    duration_secs: f64,
    duration_param: u64,
}

#[derive(Default)]
struct SyncedRaceOutcome {
    synced: Option<ScoredLyrics>,
    plain: Option<TrackLyrics>,
    had_transient_error: bool,
}

async fn race_default_lrclib_and_netease(http: &Client, ctx: &LookupCtx<'_>) -> SyncedRaceOutcome {
    let lrclib_fut = try_lrclib(
        http,
        ctx.track_id,
        ctx.plan,
        ctx.duration_secs,
        ctx.duration_param,
    );
    tokio::pin!(lrclib_fut);

    let first_phase: Option<LrclibResult> = tokio::select! {
        res = &mut lrclib_fut => Some(res),
        _ = tokio::time::sleep(STAGGER_HEDGE_DELAY) => None,
    };

    if let Some(lrc) = first_phase {
        if lrc.synced.as_ref().is_some_and(is_tight_word_match) {
            return SyncedRaceOutcome {
                synced: lrc.synced,
                plain: lrc.plain,
                had_transient_error: lrc.had_transient_error,
            };
        }
        let ne = await_upgrade_or_full(
            lrc.synced.is_some(),
            WORD_UPGRADE_GRACE,
            try_netease(http, ctx.track_id, ctx.plan, ctx.duration_secs),
        )
        .await;
        return SyncedRaceOutcome {
            synced: pick_better(lrc.synced, ne.synced),
            plain: lrc.plain,
            had_transient_error: lrc.had_transient_error || ne.had_transient_error,
        };
    }

    // LRCLIB took >350ms -> hedge NetEase concurrently!
    let netease_fut = try_netease(http, ctx.track_id, ctx.plan, ctx.duration_secs);
    tokio::pin!(netease_fut);

    tokio::select! {
        lrc = &mut lrclib_fut => {
            if lrc.synced.as_ref().is_some_and(is_tight_word_match) {
                return SyncedRaceOutcome {
                    synced: lrc.synced,
                    plain: lrc.plain,
                    had_transient_error: lrc.had_transient_error,
                };
            }
            let ne = await_upgrade_or_full(
                lrc.synced.is_some(),
                WORD_UPGRADE_GRACE,
                &mut netease_fut,
            )
            .await;
            SyncedRaceOutcome {
                synced: pick_better(lrc.synced, ne.synced),
                plain: lrc.plain,
                had_transient_error: lrc.had_transient_error || ne.had_transient_error,
            }
        }
        ne = &mut netease_fut => {
            if ne.synced.as_ref().is_some_and(is_tight_word_match) {
                return SyncedRaceOutcome {
                    synced: ne.synced,
                    plain: None,
                    had_transient_error: ne.had_transient_error,
                };
            }
            let lrc = await_upgrade_or_full(
                ne.synced.is_some(),
                WORD_UPGRADE_GRACE,
                &mut lrclib_fut,
            )
            .await;
            SyncedRaceOutcome {
                synced: pick_better(lrc.synced, ne.synced),
                plain: lrc.plain,
                had_transient_error: ne.had_transient_error || lrc.had_transient_error,
            }
        }
    }
}

async fn race_with_opt_in_lyricsplus(
    http: &Client,
    ctx: &LookupCtx<'_>,
    mirror_override: Option<&str>,
) -> SyncedRaceOutcome {
    let lp_fut = try_lyricsplus(
        http,
        ctx.track_id,
        ctx.plan,
        ctx.duration_secs,
        ctx.duration_param,
        mirror_override,
    );
    tokio::pin!(lp_fut);

    let early_lp: Option<ProviderResult> = tokio::select! {
        res = &mut lp_fut => Some(res),
        _ = tokio::time::sleep(STAGGER_HEDGE_DELAY) => None,
    };

    if let Some(lp) = early_lp {
        if lp.synced.as_ref().is_some_and(is_tight_word_match) {
            return SyncedRaceOutcome {
                synced: lp.synced,
                plain: None,
                had_transient_error: lp.had_transient_error,
            };
        }
        // Bound default upgrade attempt when LyricsPlus already returned usable synced lyrics
        // so slow fallback chains never discard the LyricsPlus hit on outer timeout.
        let def = await_upgrade_or_full(
            lp.synced.is_some(),
            WORD_UPGRADE_GRACE,
            race_default_lrclib_and_netease(http, ctx),
        )
        .await;
        return SyncedRaceOutcome {
            synced: pick_better(lp.synced, def.synced),
            plain: def.plain,
            had_transient_error: lp.had_transient_error || def.had_transient_error,
        };
    }

    // LyricsPlus took >350ms -> hedge LRCLIB + NetEase alongside the still-running LyricsPlus.
    let fallback_fut = race_default_lrclib_and_netease(http, ctx);
    tokio::pin!(fallback_fut);

    tokio::select! {
        lp = &mut lp_fut => {
            if lp.synced.as_ref().is_some_and(is_tight_word_match) {
                return SyncedRaceOutcome {
                    synced: lp.synced,
                    plain: None,
                    had_transient_error: lp.had_transient_error,
                };
            }
            let def = await_upgrade_or_full(
                lp.synced.is_some(),
                WORD_UPGRADE_GRACE,
                &mut fallback_fut,
            )
            .await;
            SyncedRaceOutcome {
                synced: pick_better(lp.synced, def.synced),
                plain: def.plain,
                had_transient_error: lp.had_transient_error || def.had_transient_error,
            }
        }
        def = &mut fallback_fut => {
            if def.synced.as_ref().is_some_and(is_tight_word_match) {
                return def;
            }
            let lp = await_upgrade_or_full(
                def.synced.is_some(),
                WORD_UPGRADE_GRACE,
                &mut lp_fut,
            )
            .await;
            SyncedRaceOutcome {
                synced: pick_better(lp.synced, def.synced),
                plain: def.plain,
                had_transient_error: def.had_transient_error || lp.had_transient_error,
            }
        }
    }
}

fn normalized_active_mirror(opts: &LyricsLookupOptions) -> Option<String> {
    if !opts.enable_lyricsplus {
        return None;
    }
    let raw = opts
        .lyricsplus_mirror
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LYRICSPLUS_MIRROR);
    validate_lyricsplus_mirror_url(raw).ok()
}

fn should_persist_cache_entry(resolved: &Option<TrackLyrics>, had_transient_error: bool) -> bool {
    resolved.is_some() || !had_transient_error
}

/// Returns `true` only when the entire trimmed line consists of one or more valid LRC
/// timestamp tags (`[mm:ss]`, `[mm:ss.xx]`, `[mm:ss.xxx]`) with no lyric text following.
/// Preserves digit-prefixed plain text lines such as `[2x Chorus]` or `[99 Luftballons]`.
fn is_empty_lrc_timestamp_line(trimmed: &str) -> bool {
    let mut rest = trimmed;
    let mut saw_timestamp = false;
    while rest.starts_with('[') {
        let Some(end) = rest.find(']') else {
            return false;
        };
        let tag_with_probe = format!("{} x", &rest[..=end]);
        if super::parsers::parse_lrc(&tag_with_probe).is_empty() {
            return false;
        }
        saw_timestamp = true;
        rest = rest[end + 1..].trim_start();
    }
    saw_timestamp && rest.is_empty()
}

/// Loads an offline sidecar `.lrc` file beside a local audio file (`song.lrc` / `song.LRC`),
/// validating regular-file metadata (no symlinks/FIFOs), enforcing `<= 512 KiB` size cap,
/// and normalizing UTF-8 BOM (`\u{FEFF}`) and CRLF (`\r\n`).
pub(crate) fn load_local_sidecar_lrc(
    audio_path: &std::path::Path,
    track_id: u64,
) -> Option<TrackLyrics> {
    use std::io::Read as _;
    let candidates = [
        audio_path.with_extension("lrc"),
        audio_path.with_extension("LRC"),
    ];
    for lrc_path in candidates {
        let Ok(file) = crate::local::open_regular_file_safe(&lrc_path, true) else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if meta.len() == 0 || meta.len() > super::MAX_LYRICS_BYTES as u64 {
            continue;
        }
        let mut buf = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
        if file
            .take(super::MAX_LYRICS_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .is_err()
            || buf.len() > super::MAX_LYRICS_BYTES
        {
            continue;
        }
        let raw_str = String::from_utf8_lossy(&buf);
        let stripped = raw_str.strip_prefix('\u{FEFF}').unwrap_or(&raw_str);
        let clean = stripped.replace("\r\n", "\n").replace('\r', "\n");
        let synced = super::parsers::parse_lrc(&clean);
        if !synced.is_empty() {
            let has_words = synced.iter().any(|l| !l.words.is_empty());
            return Some(TrackLyrics {
                track_id,
                synced,
                plain: None,
                instrumental: false,
                source: Some("local .lrc".to_string()),
                precision: if has_words {
                    SyncPrecision::Word
                } else {
                    SyncPrecision::Line
                },
            });
        }
        // Strip LRC metadata-only header tags (`[ar:...]`, `[ti:...]`, `[offset:...]`) and
        // validated empty timestamp lines (`[00:12.00]`) before accepting a plain-lyrics fallback
        // while preserving bracketed section/lyric lines such as `[Verse: 1]` or `[2x Chorus]`.
        let plain_lines: Vec<&str> = clean
            .lines()
            .filter(|line| {
                let t = line.trim();
                if is_empty_lrc_timestamp_line(t) {
                    return false;
                }
                if t.starts_with('[') && t.ends_with(']') && t.len() >= 4 {
                    let inner = &t[1..t.len() - 1];
                    if let Some((k, _)) = inner.split_once(':') {
                        let key = k.trim();
                        if matches!(
                            key.to_ascii_lowercase().as_str(),
                            "ar" | "ti"
                                | "al"
                                | "by"
                                | "offset"
                                | "re"
                                | "ve"
                                | "length"
                                | "au"
                                | "lr"
                                | "tool"
                        ) {
                            return false;
                        }
                    }
                }
                true
            })
            .collect();
        let plain_joined = plain_lines.join("\n");
        let plain_trimmed = plain_joined.trim();
        if !plain_trimmed.is_empty() {
            return Some(TrackLyrics {
                track_id,
                synced: Vec::new(),
                plain: Some(plain_trimmed.to_string()),
                instrumental: false,
                source: Some("local .lrc".to_string()),
                precision: SyncPrecision::Plain,
            });
        }
    }
    None
}

/// Fetches synced, word/syllable-timed karaoke, or plain lyrics using the Smart Staggered
/// Hedged Race engine, optional disk cache, offline local `.lrc` sidecar, and neutral HTTPS client.
pub async fn fetch_lyrics_for_track_with_options(
    no_redirect_http: &Client,
    track_id: u64,
    title: &str,
    artist: &str,
    duration_secs: f64,
    opts: LyricsLookupOptions,
) -> Result<TrackLyrics, String> {
    // Step -1: Offline sidecar `.lrc` beside a local audio file (0 network, 0 privacy leak).
    if let Some(ref audio_path) = opts.local_audio_path {
        let p = audio_path.clone();
        if let Ok(Some(local_lrc)) =
            tokio::task::spawn_blocking(move || load_local_sidecar_lrc(&p, track_id)).await
        {
            return Ok(local_lrc);
        }
    }
    if opts.skip_online_lookup {
        return Err("No local .lrc sidecar found".to_string());
    }

    let active_mirror = normalized_active_mirror(&opts);

    // Step 0: 0-RAM Disk Cache lookup on blocking pool (~0.3ms).
    if let Some(ref cache_dir) = opts.cache_dir {
        let dir = cache_dir.clone();
        let t = title.to_string();
        let a = artist.to_string();
        let enable_lp = opts.enable_lyricsplus;
        let mirror_key = active_mirror.clone();
        let bypass_neg = opts.bypass_negative_cache;
        if let Ok(lookup) = tokio::task::spawn_blocking(move || {
            lookup_cached_lyrics(
                &dir,
                track_id,
                &t,
                &a,
                duration_secs,
                enable_lp,
                mirror_key.as_deref(),
                bypass_neg,
            )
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

    // Debounce strictly after offline `.lrc` and disk-cache misses so cached/local tracks
    // render instantly while rapid Next/Prev skipping cancels before opening any HTTP sockets.
    if !opts.network_debounce.is_zero() {
        tokio::time::sleep(opts.network_debounce).await;
    }

    let plan = LyricsQueryPlan::from_track(title, artist);
    let duration_param = if duration_secs.is_finite() && duration_secs > 1.0 {
        duration_secs.round().clamp(1.0, 86_400.0) as u64
    } else {
        180
    };
    let lookup_ctx = LookupCtx {
        track_id,
        plan: &plan,
        duration_secs,
        duration_param,
    };

    // Step 1-2: Smart Staggered Hedged Race across synced/word-timed providers.
    let synced_outcome = if opts.enable_lyricsplus {
        race_with_opt_in_lyricsplus(
            no_redirect_http,
            &lookup_ctx,
            opts.lyricsplus_mirror.as_deref(),
        )
        .await
    } else {
        race_default_lrclib_and_netease(no_redirect_http, &lookup_ctx).await
    };

    let mut had_transient_error = synced_outcome.had_transient_error;
    let resolved: Option<TrackLyrics> = if let Some(best) = synced_outcome.synced {
        Some(best.lyrics)
    } else if let Some(plain_lrc) = synced_outcome.plain {
        Some(plain_lrc)
    } else {
        // Step 3: Plain-text fallback chain (Lyrist -> Lyrics.ovh).
        let plain_res = try_plain_fallbacks(no_redirect_http, track_id, &plan, duration_secs).await;
        had_transient_error |= plain_res.had_transient_error;
        plain_res.plain
    };

    // Step 4: Non-blocking disk cache persist — never negative-cache transient outages.
    if should_persist_cache_entry(&resolved, had_transient_error) {
        if let Some(cache_dir) = opts.cache_dir {
            let to_save = resolved.clone();
            let t = title.to_string();
            let a = artist.to_string();
            let used_lp = opts.enable_lyricsplus;
            let mirror_key = active_mirror;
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
                    mirror_key.as_deref(),
                    to_save.as_ref(),
                    epoch_pair,
                );
            });
        }
    }

    resolved.ok_or_else(|| "No lyrics found for this track".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::lyrics::LyricLine;

    fn sample_scored(
        precision: SyncPrecision,
        score: f64,
        text_score: f64,
        title_sim: f64,
        artist_sim: f64,
        dur_diff: Option<f64>,
    ) -> ScoredLyrics {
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
            text_score,
            title_sim,
            artist_sim,
            dur_diff,
        }
    }

    #[test]
    fn pick_better_prefers_word_sync_only_with_comparable_artist_and_timing() {
        let line_hit = sample_scored(SyncPrecision::Line, 225.0, 150.0, 0.9, 1.0, Some(1.0));
        let word_hit = sample_scored(SyncPrecision::Word, 215.0, 150.0, 0.9, 1.0, Some(1.5));
        let winner = pick_better(Some(line_hit.clone()), Some(word_hit)).expect("winner");
        assert_eq!(winner.lyrics.precision, SyncPrecision::Word);

        // A weaker-artist word-sync candidate must NEVER steal the win even when its raw score
        // is higher due to precision bonuses (`228.75 > 228.0`).
        let high_artist_line =
            sample_scored(SyncPrecision::Line, 228.0, 155.5, 1.0, 0.94, Some(0.5));
        let weak_artist_word =
            sample_scored(SyncPrecision::Word, 228.75, 141.25, 1.0, 0.75, Some(0.5));
        let kept = pick_better(Some(high_artist_line), Some(weak_artist_word)).expect("winner");
        assert_eq!(kept.lyrics.precision, SyncPrecision::Line);

        // A noticeably drifting word-sync hit (4.5s off) must NOT beat a tight 0.5s line-sync hit
        // even if precision bonuses push its raw score slightly higher.
        let tight_line = sample_scored(SyncPrecision::Line, 220.0, 160.0, 1.0, 1.0, Some(0.5));
        let drifting_word = sample_scored(SyncPrecision::Word, 225.0, 160.0, 1.0, 1.0, Some(4.5));
        let kept_tight = pick_better(Some(tight_line), Some(drifting_word)).expect("winner");
        assert_eq!(kept_tight.lyrics.precision, SyncPrecision::Line);
    }

    #[test]
    fn tight_word_match_requires_text_affinity_artist_and_duration_fit() {
        assert!(is_tight_word_match(&sample_scored(
            SyncPrecision::Syllable,
            210.0,
            155.0,
            0.95,
            1.0,
            Some(1.0)
        )));
        // Duration-only or artist-only match (`title_sim == 0.0`) MUST NOT short-circuit.
        assert!(!is_tight_word_match(&sample_scored(
            SyncPrecision::Syllable,
            220.0,
            100.0,
            0.0,
            1.0,
            Some(0.0)
        )));
        // Missing artist + non-tight reupload must NOT short-circuit.
        assert!(!is_tight_word_match(&sample_scored(
            SyncPrecision::Syllable,
            190.0,
            100.0,
            0.85,
            0.0,
            None
        )));
        assert!(!is_tight_word_match(&sample_scored(
            SyncPrecision::Line,
            235.0,
            160.0,
            1.0,
            1.0,
            Some(0.5)
        )));
        assert!(!is_tight_word_match(&sample_scored(
            SyncPrecision::Word,
            210.0,
            160.0,
            1.0,
            1.0,
            Some(8.0)
        )));

        let mut wrong_inst = sample_scored(SyncPrecision::Plain, 70.0, 40.0, 0.8, 1.0, Some(30.0));
        wrong_inst.lyrics.instrumental = true;
        assert!(!is_tight_word_match(&wrong_inst));

        let mut tight_inst = sample_scored(SyncPrecision::Plain, 215.0, 155.0, 0.9, 1.0, Some(1.0));
        tight_inst.lyrics.instrumental = true;
        assert!(is_tight_word_match(&tight_inst));
    }

    #[test]
    fn transient_outages_are_never_negative_cached() {
        assert!(!should_persist_cache_entry(&None, true));
        assert!(should_persist_cache_entry(&None, false));
        let found =
            Some(sample_scored(SyncPrecision::Line, 220.0, 150.0, 0.9, 1.0, Some(0.5)).lyrics);
        assert!(should_persist_cache_entry(&found, true));
    }

    #[tokio::test]
    async fn grace_window_applies_only_when_a_usable_hit_already_exists() {
        // When the completed side missed (`already_has_synced == false`), a slow secondary
        // future MUST NOT be cut short by the grace duration.
        let full = await_upgrade_or_full(false, Duration::from_millis(15), async {
            tokio::time::sleep(Duration::from_millis(45)).await;
            42u32
        })
        .await;
        assert_eq!(full, 42);

        // When a usable hit already exists (`already_has_synced == true`), slow upgrades are bounded.
        let bounded = await_upgrade_or_full(true, Duration::from_millis(15), async {
            tokio::time::sleep(Duration::from_millis(80)).await;
            42u32
        })
        .await;
        assert_eq!(bounded, 0);
    }

    #[test]
    fn local_sidecar_lrc_handles_bom_crlf_and_rejects_oversized() {
        let dir = std::env::temp_dir().join(format!("motly_lrc_sidecar_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let audio = dir.join("track.flac");
        let lrc = dir.join("track.lrc");
        std::fs::write(&audio, b"fLaC").unwrap();
        std::fs::write(&lrc, "\u{FEFF}[00:01.00]Hello\r\n[00:05.50]World\r\n").unwrap();

        let local_id = crate::local::LOCAL_TRACK_ID_BIT | 77;
        let parsed = load_local_sidecar_lrc(&audio, local_id).expect("sidecar lrc");
        assert_eq!(parsed.source.as_deref(), Some("local .lrc"));
        assert_eq!(parsed.synced.len(), 2);
        assert_eq!(parsed.synced[0].text, "Hello");
        assert_eq!(parsed.synced[1].text, "World");

        // Metadata-only & empty-timestamp `.lrc` files must not render tags as plain lyrics.
        std::fs::write(
            &lrc,
            "[ar:Artist]\r\n[ti:Title]\r\n[00:12.00]\r\n[offset:0]\r\n",
        )
        .unwrap();
        assert!(load_local_sidecar_lrc(&audio, local_id).is_none());

        // Digit-prefixed plain text lines such as `[2x Chorus]` must be preserved.
        std::fs::write(&lrc, "[ar:Artist]\r\n[2x Chorus]\r\nLine one\r\n").unwrap();
        let plain = load_local_sidecar_lrc(&audio, local_id).expect("plain lrc");
        assert_eq!(plain.plain.as_deref(), Some("[2x Chorus]\nLine one"));

        // Oversized (> 512 KiB) sidecar must be rejected cleanly.
        let big = vec![b'a'; crate::api::lyrics::MAX_LYRICS_BYTES + 16];
        std::fs::write(&lrc, big).unwrap();
        assert!(load_local_sidecar_lrc(&audio, local_id).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn local_sidecar_and_disk_cache_hits_bypass_network_debounce() {
        let dir = std::env::temp_dir().join(format!(
            "motly_lyrics_debounce_bypass_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let audio = dir.join("song.flac");
        let lrc = dir.join("song.lrc");
        std::fs::write(&audio, b"fLaC").unwrap();
        std::fs::write(&lrc, "[00:02.00]Instant sidecar\n").unwrap();

        let http = crate::api::build_no_redirect_http_client();
        let local_id = crate::local::LOCAL_TRACK_ID_BIT | 99;
        let t0 = std::time::Instant::now();
        let res = fetch_lyrics_for_track_with_options(
            &http,
            local_id,
            "Song",
            "Artist",
            180.0,
            LyricsLookupOptions {
                local_audio_path: Some(audio),
                skip_online_lookup: true,
                network_debounce: Duration::from_secs(5),
                ..Default::default()
            },
        )
        .await
        .expect("local sidecar hit");
        assert_eq!(res.synced.len(), 1);
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "sidecar hit must return immediately without sleeping network_debounce"
        );

        // Disk cache hit must also bypass network_debounce.
        let cache_dir = dir.join("cache");
        let cached = TrackLyrics {
            track_id: 555,
            synced: vec![super::super::LyricLine {
                time_secs: 1.0,
                end_secs: None,
                text: "Cached line".to_string(),
                words: Vec::new(),
                is_background: false,
                singer: None,
            }],
            plain: None,
            instrumental: false,
            source: Some("lrclib".to_string()),
            precision: SyncPrecision::Line,
        };
        save_cached_lyrics(
            &cache_dir,
            555,
            "Cached Track",
            "Cached Artist",
            180.0,
            false,
            None,
            Some(&cached),
            None,
        );
        let t1 = std::time::Instant::now();
        let hit = fetch_lyrics_for_track_with_options(
            &http,
            555,
            "Cached Track",
            "Cached Artist",
            180.0,
            LyricsLookupOptions {
                cache_dir: Some(cache_dir),
                network_debounce: Duration::from_secs(5),
                ..Default::default()
            },
        )
        .await
        .expect("disk cache hit");
        assert_eq!(hit.synced[0].text, "Cached line");
        assert!(
            t1.elapsed() < Duration::from_secs(1),
            "disk cache hit must return immediately without sleeping network_debounce"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
