// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Read-only history import for explicit library refreshes.

use std::collections::HashSet;
use reqwest::Method;

use crate::api::catalog::{map_raw_track, RawTrackDto};
use crate::api::{SoundCloudClient, WebDiscoverRequestError, SC_API_V2};
use crate::history::MAX_RECENT_TRACKS;
use crate::models::Track;

const PLAY_HISTORY_LIMIT: usize = MAX_RECENT_TRACKS;

/// Parses `api-v2.soundcloud.com/me/play-history/tracks` responses (`collection: [{ track }]`),
/// deduplicating by `track.id > 0` and capping at `MAX_RECENT_TRACKS` (50).
pub fn parse_play_history_tracks(val: &serde_json::Value) -> Vec<Track> {
    let Some(items) = val.get("collection").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut seen = HashSet::with_capacity(items.len().min(PLAY_HISTORY_LIMIT));
    let mut out = Vec::with_capacity(items.len().min(PLAY_HISTORY_LIMIT));

    for item in items {
        let track_val = item.get("track").unwrap_or(item);
        if let Some(track) = serde_json::from_value::<RawTrackDto>(track_val.clone())
            .ok()
            .and_then(|dto| map_raw_track(dto, false))
        {
            if track.id > 0 && seen.insert(track.id) {
                out.push(track);
                if out.len() >= PLAY_HISTORY_LIMIT {
                    break;
                }
            }
        }
    }
    out
}

impl SoundCloudClient {
    /// Pulls recent SoundCloud web/mobile play history via:
    /// 1. Pure direct `oauth_token`, OR
    /// 2. Secondary `web_discover_token` paired with OAuth 1-click ("Web Discover Boost"), OR
    /// 3. Best-effort `motly-auth-api` proxy (`/discover/play-history`) for OAuth 1-click.
    ///
    /// Returns `(Result<Vec<Track>, String>, web_discover_token_expired)`.
    pub async fn fetch_play_history(&self) -> (Result<Vec<Track>, String>, bool) {
        let mut web_boost_expired = false;

        if self.has_direct_token().await {
            let url = format!(
                "{SC_API_V2}/me/play-history/tracks?limit={PLAY_HISTORY_LIMIT}&linked_partitioning=1"
            );
            return (
                self.api_request_json::<serde_json::Value>(Method::GET, &url)
                    .await
                    .map(|val| parse_play_history_tracks(&val)),
                false,
            );
        }

        if self.has_web_discover_token().await {
            let url = format!(
                "{SC_API_V2}/me/play-history/tracks?limit={PLAY_HISTORY_LIMIT}&linked_partitioning=1"
            );
            match self
                .api_request_web_discover_json::<serde_json::Value>(&url, None)
                .await
            {
                Ok(val) => return (Ok(parse_play_history_tracks(&val)), false),
                Err(WebDiscoverRequestError::Unauthorized) => {
                    web_boost_expired = true;
                }
                Err(WebDiscoverRequestError::Other(_)) => {}
            }
        }

        if self.current_session_id().await.is_some() {
            let path = format!("/discover/play-history?limit={PLAY_HISTORY_LIMIT}");
            if let Ok(val) = self
                .scnative_request_json::<serde_json::Value>(Method::GET, &path, None)
                .await
            {
                return (Ok(parse_play_history_tracks(&val)), web_boost_expired);
            }
        }
        (Ok(Vec::new()), web_boost_expired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_play_history_collection_and_deduplicates() {
        let json = serde_json::json!({
            "collection": [
                {
                    "played_at": 1733900000000u64,
                    "track": {
                        "id": 101,
                        "title": "First Song",
                        "duration": 180000,
                        "user": { "id": 1, "username": "Artist A" }
                    }
                },
                {
                    "played_at": 1733800000000u64,
                    "track": {
                        "id": 101,
                        "title": "Duplicate First Song",
                        "duration": 180000,
                        "user": { "id": 1, "username": "Artist A" }
                    }
                },
                {
                    "played_at": 1733700000000u64,
                    "track": {
                        "id": 202,
                        "title": "Second Song",
                        "duration": 210000,
                        "user": { "id": 2, "username": "Artist B" }
                    }
                }
            ]
        });
        let parsed = parse_play_history_tracks(&json);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, 101);
        assert_eq!(parsed[1].id, 202);
    }
}
