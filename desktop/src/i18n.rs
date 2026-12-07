//! Bilingual application localization (`English` default and `Tiếng Việt`).
//!
//! Uses `&'static Strings` lookup tables so UI rendering pays zero heap allocations
//! per frame for static strings while keeping formatting helpers self-contained.

use serde::{Deserialize, Serialize};

/// Supported UI display languages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    English,
    Vietnamese,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::Vietnamese];

    pub const fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Vietnamese => "Tiếng Việt",
        }
    }
}

/// Rewrites a hard-coded shortcut hint for the current platform.
///
/// macOS uses ⌘ as the primary modifier, and the floating miniplayer moved to
/// ⇧⌘M there because ⌘M is the standard `Window ▸ Minimize` item.
pub fn keys(text: &str) -> String {
    if !cfg!(target_os = "macos") {
        return text.to_string();
    }
    keys_macos(text)
}

fn keys_macos(text: &str) -> String {
    text.replace("Ctrl + Left / Right", "⌘← / ⌘→")
        .replace("Ctrl+Left/Right", "⌘←/⌘→")
        .replace("Ctrl + Right", "⌘→")
        .replace("Ctrl+Right", "⌘→")
        .replace("Ctrl + Left", "⌘←")
        .replace("Ctrl+Left", "⌘←")
        .replace("Ctrl + M", "⇧⌘M")
        .replace("Ctrl+M", "⇧⌘M")
        .replace("Ctrl + V", "⌘V")
        .replace("Ctrl+V", "⌘V")
        .replace("Ctrl + F", "⌘F")
        .replace("Ctrl+F", "⌘F")
        .replace("Ctrl + + / - / 0", "⌘+ / ⌘- / ⌘0")
        .replace("Ctrl + /", "⌘/")
        .replace("Ctrl+/", "⌘/")
        .replace("Ctrl + ", "⌘")
        .replace("Ctrl +", "⌘")
        .replace("Ctrl+", "⌘")
}

/// Platform-appropriate OS label kept in static `Strings` tables.
const fn platform_label(
    windows: &'static str,
    linux: &'static str,
    macos: &'static str,
) -> &'static str {
    if cfg!(target_os = "macos") {
        macos
    } else if cfg!(target_os = "linux") {
        linux
    } else {
        windows
    }
}

/// macOS calls the system tray a "menu bar", and users there expect the UI to
/// say so. `cfg!` inside a `const fn` keeps the tables below as plain statics.
const fn tray_word(other: &'static str, macos: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        macos
    } else {
        other
    }
}

pub struct Strings {
    // Sidebar & Navigation
    pub nav_search: &'static str,
    pub nav_likes: &'static str,
    pub nav_playlists: &'static str,
    pub nav_queue: &'static str,
    pub nav_settings: &'static str,
    pub sidebar_playlists_header: &'static str,
    pub sidebar_expand: &'static str,
    pub sidebar_collapse: &'static str,

    // Top bar & Search
    pub search_placeholder: &'static str,
    pub search_clear: &'static str,
    pub account_signin_tip: &'static str,
    pub account_settings_suffix: &'static str,
    pub search_tab_tracks: &'static str,
    pub search_tab_users: &'static str,
    pub search_users_empty_title: &'static str,
    pub search_users_empty_sub: &'static str,
    pub search_empty_title: &'static str,
    pub search_empty_sub: &'static str,
    pub search_results_label: &'static str,
    pub search_users_label: &'static str,
    pub play_all: &'static str,
    pub load_more: &'static str,
    pub loading: &'static str,

    // Likes, Playlists, Queue & Widgets
    pub likes_signin_title: &'static str,
    pub likes_signin_sub: &'static str,
    pub playlists_signin_title: &'static str,
    pub playlists_signin_sub: &'static str,
    pub signin_with_soundcloud: &'static str,
    pub account_settings_btn: &'static str,
    pub likes_title: &'static str,
    pub likes_refresh_tip: &'static str,
    pub likes_filter_hint: &'static str,
    pub likes_empty_match_title: &'static str,
    pub likes_empty_match_sub: &'static str,
    pub load_more_likes: &'static str,
    pub playlists_title: &'static str,
    pub playlists_refresh_tip: &'static str,
    pub playlists_empty_title: &'static str,
    pub playlists_empty_sub: &'static str,
    pub playlist_badge: &'static str,
    pub album_badge: &'static str,
    pub play_playlist_tip: &'static str,
    pub play_btn: &'static str,
    pub shuffle_btn: &'static str,
    pub clear_btn: &'static str,
    pub queue_title: &'static str,
    pub queue_empty_title: &'static str,
    pub queue_empty_sub: &'static str,
    pub like_tip: &'static str,
    pub unlike_tip: &'static str,
    pub add_to_queue_tip: &'static str,
    pub remove_from_queue_tip: &'static str,

    // Artist Profile View
    pub artist_fallback_name: &'static str,
    pub artist_profile_header: &'static str,
    pub back_tip: &'static str,
    pub refresh_profile_tip: &'static str,
    pub open_in_browser_tip: &'static str,
    pub retry_btn: &'static str,
    pub loading_profile: &'static str,
    pub creator_badge: &'static str,
    pub verified_badge: &'static str,
    pub play_popular_btn: &'static str,
    pub updating_btn: &'static str,
    pub following_btn: &'static str,
    pub follow_btn: &'static str,
    pub prof_popular_label: &'static str,
    pub prof_tracks_label: &'static str,
    pub prof_playlists_label: &'static str,
    pub prof_likes_label: &'static str,
    pub prof_no_tracks_title: &'static str,
    pub prof_no_tracks_sub: &'static str,
    pub prof_no_uploads_title: &'static str,
    pub prof_no_uploads_sub: &'static str,
    pub prof_no_playlists_title: &'static str,
    pub prof_no_playlists_sub: &'static str,
    pub prof_no_likes_title: &'static str,
    pub prof_no_likes_sub: &'static str,

    // Now Playing & Player Bar
    pub now_playing_upper: &'static str,
    pub now_playing_tip: &'static str,
    pub close_now_playing_tip: &'static str,
    pub close_now_playing_esc_tip: &'static str,
    pub nothing_playing: &'static str,
    pub up_next: &'static str,
    pub clear_queue_tip: &'static str,
    pub shuffle_upcoming_tip: &'static str,
    pub like_track_tip: &'static str,
    pub unlike_track_tip: &'static str,
    pub copy_sc_link_tip: &'static str,
    pub ready_to_play: &'static str,
    pub play_space_tip: &'static str,
    pub pause_space_tip: &'static str,
    pub prev_tip: &'static str,
    pub next_tip: &'static str,
    pub shuffle_tip: &'static str,
    pub mute_tip: &'static str,
    pub unmute_tip: &'static str,

    // Window Controls & Tray
    pub win_minimize: &'static str,
    pub win_maximize: &'static str,
    pub win_restore: &'static str,
    pub win_close: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_hide: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_show: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_play_pause: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_play: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_pause: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_next: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_prev: &'static str,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub tray_quit: &'static str,

    // Settings
    pub settings_title: &'static str,
    pub tab_audio: &'static str,
    pub tab_equalizer: &'static str,
    pub tab_appearance: &'static str,
    pub tab_performance: &'static str,
    pub tab_storage: &'static str,
    pub tab_account: &'static str,
    pub tab_about: &'static str,
    pub audio_device_title: &'static str,
    pub audio_device_sub: &'static str,
    pub system_default: &'static str,
    pub rescan_devices_tip: &'static str,
    pub default_endpoint_note: &'static str,
    pub stream_quality_title: &'static str,
    pub stream_quality_sub: &'static str,
    pub prefer_hq_title: &'static str,
    pub prefer_hq_sub: &'static str,
    pub preview_badge_tip: &'static str,
    pub preview_now_playing_note: &'static str,
    pub preview_toast: &'static str,
    pub eq_title: &'static str,
    pub eq_sub: &'static str,
    pub eq_enable: &'static str,
    pub eq_anti_clip: &'static str,
    pub lang_card_title: &'static str,
    pub lang_card_sub: &'static str,
    pub backdrop_title: &'static str,
    pub backdrop_sub: &'static str,
    pub accent_title: &'static str,
    pub accent_sub: &'static str,
    pub density_title: &'static str,
    pub density_sub: &'static str,
    pub compact_rows_title: &'static str,
    pub compact_rows_sub: &'static str,
    pub frameless_title: &'static str,
    pub frameless_sub: &'static str,
    pub cache_title: &'static str,
    pub cache_sub: &'static str,
    pub clear_cache_btn: &'static str,
    pub cache_limit_title: &'static str,
    pub tray_card_title: &'static str,
    pub tray_card_sub: &'static str,
    pub close_to_tray_title: &'static str,
    pub close_to_tray_sub: &'static str,
    pub about_desc: &'static str,
    pub about_engine: &'static str,
    pub about_config_prefix: &'static str,
    pub about_cache_prefix: &'static str,
    pub about_crash_prefix: &'static str,
    pub about_license: &'static str,

    // Login & Account View
    pub account_card_title: &'static str,
    pub account_card_sub: &'static str,
    pub browser_tab_chromium: &'static str,
    pub browser_tab_firefox: &'static str,
    pub browser_tab_manual: &'static str,
    pub recommended_badge: &'static str,
    pub chromium_heading: &'static str,
    pub chromium_desc: &'static str,
    pub signin_browser_allow_btn: &'static str,
    pub connecting_btn: &'static str,
    pub use_backup_server_btn: &'static str,
    pub gateway_hint: &'static str,
    pub waiting_browser_allow: &'static str,
    pub server_motly_badge: &'static str,
    pub server_backup_badge: &'static str,
    pub open_link_btn: &'static str,
    pub copy_link_btn: &'static str,
    pub cancel_btn: &'static str,
    pub firefox_heading: &'static str,
    pub firefox_step1: &'static str,
    pub firefox_step2: &'static str,
    pub import_firefox_btn: &'static str,
    pub firefox_fallback_oauth_btn: &'static str,
    pub manual_heading: &'static str,
    pub manual_step1: &'static str,
    pub manual_step2: &'static str,
    pub manual_step3: &'static str,
    pub show_token_btn: &'static str,
    pub hide_token_btn: &'static str,
    pub clear_input_btn: &'static str,
    pub verifying_btn: &'static str,
    pub signin_btn: &'static str,
    pub view_profile_btn: &'static str,
    pub sync_library_btn: &'static str,
    pub sign_out_btn: &'static str,
    pub standard_account: &'static str,
    pub mode_direct_api: &'static str,
    pub mode_motly_oauth: &'static str,
    pub mode_backup_oauth: &'static str,
    pub mode_signed_in: &'static str,

    // Toasts & Errors
    pub toast_opening_browser: &'static str,
    pub toast_opening_backup_browser: &'static str,
    pub toast_oauth_cancelled: &'static str,
    pub toast_cookie_imported: &'static str,
    pub toast_cookie_not_found: &'static str,
    pub err_invalid_token: &'static str,
    pub toast_session_expired: &'static str,
    pub toast_signed_out: &'static str,
    pub toast_signin_to_follow: &'static str,
    pub toast_signin_to_like: &'static str,
    pub toast_queue_shuffled: &'static str,
    pub toast_link_copied: &'static str,
    pub toast_track_link_copied: &'static str,
    pub toast_syncing_library: &'static str,
    pub toast_secrets_unavailable: &'static str,
    pub toast_config_save_failed: &'static str,
    pub eq_custom_presets: &'static str,
    pub eq_preset_name_ph: &'static str,
    pub eq_save_preset: &'static str,
    pub eq_preset_saved: &'static str,
    pub eq_preset_deleted: &'static str,
    pub eq_preset_name_taken: &'static str,
    pub delete_playlist_btn: &'static str,
    pub toast_playlist_deleted: &'static str,
    pub toast_import_save_failed: &'static str,
    pub radio_loading: &'static str,
    pub radio_empty: &'static str,
    pub lyrics_tab: &'static str,
    pub now_playing_tab: &'static str,
    pub lyrics_searching: &'static str,
    pub lyrics_instrumental: &'static str,
    pub lyrics_not_found: &'static str,
    pub lyrics_retry: &'static str,
    pub lyrics_copy: &'static str,
    pub lyrics_copy_line: &'static str,
    pub import_hint_text: &'static str,
    pub import_name_hint: &'static str,
    pub import_no_matches: &'static str,
    pub import_starting_btn: &'static str,

    // Performance & Feature Toggles
    pub perf_mode_title: &'static str,
    pub perf_mode_sub: &'static str,
    pub perf_enable_ultra_lite: &'static str,
    pub perf_restore_defaults: &'static str,
    pub perf_status_full: &'static str,
    pub perf_status_lite: &'static str,
    pub perf_visual_card_title: &'static str,
    pub perf_visual_card_sub: &'static str,
    pub perf_backdrop_title: &'static str,
    pub perf_backdrop_sub: &'static str,
    pub perf_artwork_title: &'static str,
    pub perf_artwork_sub: &'static str,
    pub perf_cjk_title: &'static str,
    pub perf_cjk_sub: &'static str,
    pub perf_audio_card_title: &'static str,
    pub perf_audio_card_sub: &'static str,
    pub perf_eq_title: &'static str,
    pub perf_eq_sub: &'static str,
    pub perf_speed_pitch_title: &'static str,
    pub perf_speed_pitch_sub: &'static str,
    pub perf_transitions_title: &'static str,
    pub perf_transitions_sub: &'static str,
    pub perf_norm_title: &'static str,
    pub perf_norm_sub: &'static str,
    pub perf_modules_card_title: &'static str,
    pub perf_modules_card_sub: &'static str,
    pub perf_discover_title: &'static str,
    pub perf_discover_sub: &'static str,
    pub perf_radio_title: &'static str,
    pub perf_radio_sub: &'static str,
    pub perf_lyrics_title: &'static str,
    pub perf_lyrics_sub: &'static str,
    pub perf_miniplayer_title: &'static str,
    pub perf_miniplayer_sub: &'static str,
    pub perf_import_title: &'static str,
    pub perf_import_sub: &'static str,
    pub perf_wifi_cast_title: &'static str,
    pub perf_wifi_cast_sub: &'static str,
    pub perf_discord_title: &'static str,
    pub perf_discord_sub: &'static str,
    pub toast_ultra_lite_on: &'static str,
    pub toast_features_restored: &'static str,

    // Wi-Fi Speakers (Google Cast & DLNA)
    pub cast_btn_tip: &'static str,
    pub cast_popover_title: &'static str,
    pub cast_this_computer: &'static str,
    pub cast_this_computer_sub: &'static str,
    pub cast_speakers_heading: &'static str,
    pub cast_scanning_label: &'static str,
    pub cast_empty_label: &'static str,
    pub cast_connecting_label: &'static str,
    pub cast_connected_label: &'static str,
    pub cast_disconnect_btn: &'static str,
    pub cast_local_suspended_note: &'static str,
    pub cast_rescan_tip: &'static str,
    pub cast_firewall_toast: &'static str,
    pub cast_disconnected_toast: &'static str,

    // Track Transitions & AutoMix
    pub transition_card_title: &'static str,
    pub transition_card_sub: &'static str,
    pub transition_mode_off: &'static str,
    pub transition_mode_crossfade: &'static str,
    pub transition_mode_automix: &'static str,
    pub transition_desc_off: &'static str,
    pub transition_desc_crossfade: &'static str,
    pub transition_desc_automix: &'static str,

    // Context menu, Queue/History, Quick Audio, Sleep Timer, A-B Loop, Shortcuts, Normalization
    pub ctx_play_now: &'static str,
    pub ctx_play_next: &'static str,
    pub ctx_move_up: &'static str,
    pub ctx_move_down: &'static str,
    pub ctx_view_artist: &'static str,
    pub ctx_copy_link: &'static str,
    pub queue_tab_up_next: &'static str,
    pub queue_tab_recent: &'static str,
    pub clear_history_btn: &'static str,
    pub recent_empty_title: &'static str,
    pub recent_empty_sub: &'static str,
    pub norm_title: &'static str,
    pub norm_sub: &'static str,
    pub time_remaining_tip: &'static str,
    pub quick_audio_tip: &'static str,
    pub quick_audio_title: &'static str,
    pub quick_open_settings: &'static str,
    pub sleep_timer_title: &'static str,
    pub sleep_off: &'static str,
    pub sleep_end_track: &'static str,
    pub sleep_triggered_toast: &'static str,
    pub ab_loop_title: &'static str,
    pub ab_set_a: &'static str,
    pub ab_set_b: &'static str,
    pub ab_clear: &'static str,
    pub shortcuts_title: &'static str,
    pub toast_url_resolving: &'static str,
    pub update_card_title: &'static str,
    pub update_startup_title: &'static str,
    pub update_startup_sub: &'static str,
    pub update_check_btn: &'static str,
    pub update_checking_btn: &'static str,
    pub update_now_btn: &'static str,
    pub update_dismiss_tip: &'static str,
    pub update_up_to_date: &'static str,
    pub update_check_failed: &'static str,

    // Discord Rich Presence
    pub discord_card_title: &'static str,
    pub discord_card_sub: &'static str,
    pub discord_enable_title: &'static str,
    pub discord_enable_sub: &'static str,
    pub discord_appid_label: &'static str,
    pub discord_save_id_btn: &'static str,
    pub discord_reset_id_btn: &'static str,
    pub discord_id_saved_toast: &'static str,
    pub discord_id_invalid_toast: &'static str,
}

static ENGLISH_STRINGS: Strings = Strings {
    nav_search: "Search",
    nav_likes: "Liked Tracks",
    nav_playlists: "Playlists",
    nav_queue: "Queue",
    nav_settings: "Settings",
    sidebar_playlists_header: "PLAYLISTS",
    sidebar_expand: "Expand sidebar",
    sidebar_collapse: "Collapse sidebar",

    search_placeholder: "Search tracks, artists, remixes...",
    search_clear: "Clear search",
    account_signin_tip: "Sign in to SoundCloud",
    account_settings_suffix: "Account Settings",
    search_tab_tracks: "Tracks",
    search_tab_users: "Artists & Users",
    search_users_empty_title: "Find Artists & Creators",
    search_users_empty_sub: "Search by artist handle or display name, then click a profile card to explore their tracks.",
    search_empty_title: "Search SoundCloud",
    search_empty_sub: "Press Enter or Ctrl+F to find tracks, artists, and DJ sets.",
    search_results_label: "Search Results",
    search_users_label: "Artists & Users",
    play_all: "Play All",
    load_more: "Load More",
    loading: "Loading...",

    likes_signin_title: "Sign in to access Liked Tracks",
    likes_signin_sub: "Authorize with one click in your browser or choose your browser method in Account Settings.",
    playlists_signin_title: "Sign in to browse Playlists",
    playlists_signin_sub: "Authorize with one click in your browser or choose your browser method in Account Settings.",
    signin_with_soundcloud: "Sign in with SoundCloud",
    account_settings_btn: "Account Settings",
    likes_title: "Liked Tracks",
    likes_refresh_tip: "Refresh liked tracks",
    likes_filter_hint: "Filter liked tracks...",
    likes_empty_match_title: "No matching liked tracks",
    likes_empty_match_sub: "Try clearing the filter or refreshing your library.",
    load_more_likes: "Load More Likes",
    playlists_title: "Playlists",
    playlists_refresh_tip: "Refresh playlists",
    playlists_empty_title: "No playlists found",
    playlists_empty_sub: "Create or like playlists on SoundCloud, then refresh.",
    playlist_badge: "PLAYLIST",
    album_badge: "ALBUM",
    play_playlist_tip: "Play playlist",
    play_btn: "Play",
    shuffle_btn: "Shuffle",
    clear_btn: "Clear",
    queue_title: "Queue",
    queue_empty_title: "Your queue is empty",
    queue_empty_sub: "Play any track from Search, Liked Tracks, or Playlists to populate the queue.",
    like_tip: "Like",
    unlike_tip: "Unlike",
    add_to_queue_tip: "Add to queue",
    remove_from_queue_tip: "Remove from queue",

    artist_fallback_name: "Artist",
    artist_profile_header: "Artist Profile",
    back_tip: "Back",
    refresh_profile_tip: "Refresh profile",
    open_in_browser_tip: "Open profile in browser",
    retry_btn: "Retry",
    loading_profile: "Loading profile from SoundCloud...",
    creator_badge: "CREATOR",
    verified_badge: "VERIFIED",
    play_popular_btn: "Play Popular",
    updating_btn: "Updating...",
    following_btn: "Following",
    follow_btn: "Follow",
    prof_popular_label: "Popular",
    prof_tracks_label: "Tracks",
    prof_playlists_label: "Playlists & Albums",
    prof_likes_label: "Likes",
    prof_no_tracks_title: "No tracks found",
    prof_no_tracks_sub: "This creator has no public tracks yet.",
    prof_no_uploads_title: "No tracks uploaded",
    prof_no_uploads_sub: "This creator hasn't posted any public tracks.",
    prof_no_playlists_title: "No public playlists or albums",
    prof_no_playlists_sub: "This creator has no public playlists or albums.",
    prof_no_likes_title: "No public liked tracks",
    prof_no_likes_sub: "This creator's likes are empty or private.",

    now_playing_upper: "NOW PLAYING",
    now_playing_tip: "Now Playing",
    close_now_playing_tip: "Close Now Playing",
    close_now_playing_esc_tip: "Close Now Playing (Esc)",
    nothing_playing: "Nothing playing yet",
    up_next: "Up Next",
    clear_queue_tip: "Clear queue",
    shuffle_upcoming_tip: "Shuffle upcoming",
    like_track_tip: "Like track",
    unlike_track_tip: "Unlike track",
    copy_sc_link_tip: "Copy SoundCloud link",
    ready_to_play: "Ready to play SoundCloud",
    play_space_tip: "Play (Space)",
    pause_space_tip: "Pause (Space)",
    prev_tip: "Previous (Ctrl+Left)",
    next_tip: "Next (Ctrl+Right)",
    shuffle_tip: "Shuffle",
    mute_tip: "Mute",
    unmute_tip: "Unmute",

    win_minimize: "Minimize",
    win_maximize: "Maximize",
    win_restore: "Restore",
    win_close: "Close",
    tray_hide: "Hide MotlySCL",
    tray_show: "Show MotlySCL",
    tray_play_pause: "Play / Pause",
    tray_play: "Play",
    tray_pause: "Pause",
    tray_next: "Next Track",
    tray_prev: "Previous Track",
    tray_quit: "Quit",

    settings_title: "Settings",
    tab_audio: "Audio",
    tab_equalizer: "Equalizer",
    tab_appearance: "Appearance",
    tab_performance: "Performance",
    tab_storage: "Storage & Cache",
    tab_account: "Account & General",
    tab_about: "About",
    audio_device_title: "Audio Output Device",
    audio_device_sub: "Switch soundcards or headphones live without restarting playback.",
    system_default: "System Default",
    rescan_devices_tip: "Rescan audio output devices",
    default_endpoint_note: "Using active OS default audio endpoint.",
    stream_quality_title: "Streaming Quality & Speed",
    stream_quality_sub: "Control non-DRM 256kbps AAC preference and playback rate. Widevine/PlayReady DRM tracks play a 30s preview.",
    prefer_hq_title: "Prefer High-Bitrate AAC (256kbps Non-DRM Go+)",
    prefer_hq_sub: "Requests 256kbps/160kbps AAC on tracks without Widevine/PlayReady CENC DRM.",
    preview_badge_tip: "Playing 30s official SoundCloud preview — full track uses Widevine/PlayReady DRM (requires browser CDM) or requires Go+.",
    preview_now_playing_note: "30s Official Preview · Full track locked by Widevine/PlayReady DRM",
    preview_toast: "Playing 30s official preview (Widevine/PlayReady DRM track)",
    eq_title: "10-Band Graphic Equalizer",
    eq_sub: "Pure-Rust RBJ biquad filter bank applied live with zero restart and click-free gliding.",
    eq_enable: "Enable Equalizer",
    eq_anti_clip: "Auto-Headroom (Anti-Clip)",
    lang_card_title: "Language / Ngôn ngữ",
    lang_card_sub: "Switch the interface language between English and Tiếng Việt.",
    backdrop_title: "Backdrop Style",
    backdrop_sub: "Choose between animated 3-color cover art or ultra-low-power static themes.",
    accent_title: "Accent Color",
    accent_sub: "Automatically adapt to the active track cover or pin a fixed accent color.",
    density_title: "Interface Density & Window Chrome",
    density_sub: "Tune track list compactness and custom frameless window header.",
    compact_rows_title: "Compact Track Rows",
    compact_rows_sub: "Fit more tracks on screen with tighter 48px row height.",
    frameless_title: "Frameless Integrated Titlebar",
    frameless_sub: "Replaces the OS titlebar with integrated window controls (takes effect on next launch).",
    cache_title: "Streaming Audio Disk Cache",
    cache_sub: "Tracks stream through disk cache so RAM stays flat without buffering full audio files.",
    clear_cache_btn: "Clear Cache",
    cache_limit_title: "Maximum Disk Cache Limit (LRU)",
    tray_card_title: tray_word(
        "System Tray & Window Behavior",
        "Menu Bar & Window Behavior",
    ),
    tray_card_sub: "Keep music playing in the background at near-zero CPU when closing the window.",
    close_to_tray_title: tray_word(
        "Minimize to System Tray on Close",
        "Minimize to Menu Bar on Close",
    ),
    close_to_tray_sub: tray_word(
        "Clicking the close button hides MotlySCL to the system tray instead of exiting.",
        "Clicking the close button hides MotlySCL into the menu bar instead of exiting.",
    ),
    about_desc: platform_label(
        "Ultra-lightweight pure Native Rust SoundCloud client for Windows.",
        "Ultra-lightweight pure Native Rust SoundCloud client for Linux.",
        "Ultra-lightweight pure Native Rust SoundCloud client for macOS.",
    ),
    about_engine: "Engine: winit + glutin + egui_glow (OpenGL) + rodio/symphonia + rustls (zero Electron, zero WebView2).",
    about_config_prefix: "Config file:",
    about_cache_prefix: "Audio cache:",
    about_crash_prefix: "Crash log:",
    about_license: "Open Source under GPL-3.0 License. Core API & auth logic adapted from LazerProOk1/soundcloud_mod (MIT License).",

    account_card_title: "SoundCloud Account",
    account_card_sub: "Select your browser below for the easiest, safest sign-in experience.",
    browser_tab_chromium: "Chrome / Edge / Brave & Others",
    browser_tab_firefox: "Firefox / Zen / LibreWolf",
    browser_tab_manual: "Manual Token (F12)",
    recommended_badge: "RECOMMENDED",
    chromium_heading: "1-Click Browser Authorization (Chrome, Edge, Brave, Opera, Cốc Cốc & All Browsers)",
    chromium_desc: "Sign in safely through Motly Auth API (motlysuana.org). Your default browser opens SoundCloud's official Allow screen — no DevTools or cookie copying required. Chromium browsers (v127+) encrypt cookies with App-Bound protection, so 1-click OAuth is recommended.",
    signin_browser_allow_btn: "Sign in with SoundCloud (Browser Allow)",
    connecting_btn: "Connecting...",
    use_backup_server_btn: "Use Backup Auth Server",
    gateway_hint: "Primary API: motlysuana.org (OAuth 2.1 + PKCE) · Automatic fallback to backup servers if unreachable",
    waiting_browser_allow: "Waiting for 'Allow' confirmation in your browser...",
    server_motly_badge: "Server: motlysuana.org",
    server_backup_badge: "Server: Backup OAuth",
    open_link_btn: "Open Link",
    copy_link_btn: "Copy Link",
    cancel_btn: "Cancel",
    firefox_heading: "Instant Cookie Import (Firefox, Zen Browser, LibreWolf, Floorp, Waterfox)",
    firefox_step1: "1. Make sure you are signed in to soundcloud.com in Firefox, Zen, LibreWolf, Floorp, or Waterfox.",
    firefox_step2: "2. Click below to read a safe temporary copy of cookies.sqlite and unlock Direct api-v2 (non-DRM 256kbps AAC; Widevine tracks play 30s preview).",
    import_firefox_btn: "Auto-Import Firefox / Zen Cookie",
    firefox_fallback_oauth_btn: "Use 1-Click Browser Allow Instead",
    manual_heading: "Direct oauth_token / Smart Paste (Any Browser via DevTools F12)",
    manual_step1: "1. Open soundcloud.com and sign in with your account.",
    manual_step2: "2. Press F12 -> Application (Chrome/Edge/Brave) or Storage (Firefox) -> Cookies -> https://soundcloud.com.",
    manual_step3: "3. Copy the oauth_token cookie (starts with 2-...), or paste a Cookie header / cURL / JSON snippet below:",
    show_token_btn: "Show",
    hide_token_btn: "Hide",
    clear_input_btn: "Clear",
    verifying_btn: "Verifying...",
    signin_btn: "Sign In",
    view_profile_btn: "View Profile",
    sync_library_btn: "Sync Library",
    sign_out_btn: "Sign Out",
    standard_account: "Standard Account",
    mode_direct_api: "Direct api-v2",
    mode_motly_oauth: "Motly Auth (motlysuana.org)",
    mode_backup_oauth: "Backup OAuth",
    mode_signed_in: "Signed In",

    toast_opening_browser: "Opening SoundCloud sign-in via motlysuana.org in your browser...",
    toast_opening_backup_browser: "Opening SoundCloud sign-in via backup server in your browser...",
    toast_oauth_cancelled: "Browser sign-in cancelled",
    toast_cookie_imported: "Imported Firefox / Zen session cookie, verifying...",
    toast_cookie_not_found: "No SoundCloud cookie found in Firefox/Zen profiles — use Browser Allow login instead.",
    err_invalid_token: "Invalid token format. Paste oauth_token, Cookie header, cURL, or use Browser Allow sign-in.",
    toast_session_expired: "Session expired — please sign in again",
    toast_signed_out: "Signed out",
    toast_signin_to_follow: "Sign in to follow creators",
    toast_signin_to_like: "Sign in to like tracks",
    toast_queue_shuffled: "Queue shuffled",
    toast_link_copied: "Link copied to clipboard",
    toast_track_link_copied: "Track link copied",
    toast_syncing_library: "Syncing SoundCloud library...",
    toast_secrets_unavailable: "Settings saved, but no Secret Service (GNOME Keyring / KWallet) was found, so your sign-in could NOT be stored. You will be signed out next launch.",
    toast_config_save_failed: "Failed to save settings — changes may be lost. Check disk permissions.",
    eq_custom_presets: "My presets",
    eq_preset_name_ph: "Preset name…",
    eq_save_preset: "Save current EQ as preset",
    eq_preset_saved: "EQ preset saved",
    eq_preset_deleted: "EQ preset deleted",
    eq_preset_name_taken: "This preset name conflicts with a built-in preset",
    delete_playlist_btn: "Delete",
    toast_playlist_deleted: "Removed imported playlist",
    toast_import_save_failed: "Could not persist imported playlists to disk",
    radio_loading: "Loading related tracks radio...",
    radio_empty: "No related tracks found for this track",
    lyrics_tab: "Lyrics",
    now_playing_tab: "Player",
    lyrics_searching: "Searching lyrics...",
    lyrics_instrumental: "Instrumental Track",
    lyrics_not_found: "No lyrics found for this track.",
    lyrics_retry: "Retry Lyrics",
    lyrics_copy: "Copy lyrics",
    lyrics_copy_line: "Copy line",
    import_hint_text: "https://youtube.com/playlist?list=...  or  https://open.spotify.com/playlist/...  or  Artist - Title",
    import_name_hint: "My Imported Mix",
    import_no_matches: "No matching tracks found on SoundCloud.",
    import_starting_btn: "Importing...",

    perf_mode_title: "Memory & Performance Profile",
    perf_mode_sub: "Everything is enabled by default for the full visual experience. Disabling modules takes effect right away, frees RAM/VRAM, and stays OFF across future launches.",
    perf_enable_ultra_lite: "Enable Ultra-Lite Mode (Lowest RAM)",
    perf_restore_defaults: "Restore All Features",
    perf_status_full: "Full Experience (All ON)",
    perf_status_lite: "Ultra-Lite Active",
    perf_visual_card_title: "Graphics, Artwork & Font Memory",
    perf_visual_card_sub: "These controls directly cut RAM, GPU texture memory (VRAM), and open-window working set.",
    perf_backdrop_title: "Animated Backdrop & Liquid Glass Effects",
    perf_backdrop_sub: "Renders flowing 3-color cover shimmer, card specular sheen, and shadows. Turning OFF switches to fast flat surfaces.",
    perf_artwork_title: "Cover Artwork Texture Cache",
    perf_artwork_sub: "Skip row thumbnails or all cover downloads to reduce OpenGL driver RAM on lightweight PCs.",
    perf_cjk_title: "On-Demand Japanese / Korean / Chinese / Emoji Fonts",
    perf_cjk_sub: "Loads heavy system font packs (+15–50 MB on Windows) only when needed. Turn OFF for guaranteed 0 MB fallback font overhead.",
    perf_audio_card_title: "Audio Processing Modules",
    perf_audio_card_sub: "Enable or bypass each audio engine feature independently (e.g. turn OFF EQ while keeping AutoMix ON). Saved presets stay safe when OFF.",
    perf_eq_title: "10-Band Equalizer (EQ)",
    perf_eq_sub: "Hides Equalizer tab & Quick Audio EQ, and runs bit-exact EQ bypass with 0 filter CPU.",
    perf_speed_pitch_title: "Playback Speed & Pitch Shift",
    perf_speed_pitch_sub: "Hides Speed/Pitch sliders and keeps WSOLA time-stretcher in zero-allocation passthrough.",
    perf_transitions_title: "Crossfade & AutoMix Beat-Sync",
    perf_transitions_sub: "Smooth gapless crossfades and BPM beat-matching between tracks. Turning OFF stops next-track prefetching and frees transition buffers.",
    perf_norm_title: "Smart Volume Normalization (-14 dBFS)",
    perf_norm_sub: "Automatic RMS loudness leveling between quiet and loud tracks. Turning OFF runs zero-overhead passthrough.",
    perf_modules_card_title: "Optional App Modules",
    perf_modules_card_sub: "Disable individual modules you don't use to simplify the UI and immediately stop their tasks and free memory buffers.",
    perf_discover_title: "Discover Charts Tab",
    perf_discover_sub: "Trending/Top 50 charts & playlists tab in the sidebar. Turning OFF immediately frees chart lists and stops Discover requests.",
    perf_radio_title: "Related Tracks Radio Autoplay",
    perf_radio_sub: "Auto-populates similar SoundCloud tracks when playing from Search and enables the Radio button in Now Playing.",
    perf_lyrics_title: "Synced Lyrics (LRCLib)",
    perf_lyrics_sub: "Time-synced and plain lyrics lookup via lrclib.net in Now Playing & Player Bar. Turning OFF cancels lookups and clears cached lyrics.",
    perf_miniplayer_title: "Floating Miniplayer (Ctrl+M)",
    perf_miniplayer_sub: "Always-on-top compact player toggle on the player bar and Ctrl+M shortcut.",
    perf_import_title: "3rd-Party Playlist Importer",
    perf_import_sub: "Import mixes from YouTube, Spotify, Apple Music, Deezer, or CSV in the Playlists tab.",
    perf_wifi_cast_title: "Wi-Fi Speakers (Google Cast & DLNA)",
    perf_wifi_cast_sub: "Shows the Cast icon on the player bar. Uses 0 RAM and runs no background scan until opened; turn OFF to hide.",
    perf_discord_title: "Discord Rich Presence",
    perf_discord_sub: "Displays \"Listening to MotlySCL\" with track cover art, live progress bar, and quick buttons on Discord. Uses 0 sockets & 0 tasks when OFF.",
    toast_ultra_lite_on: "Ultra-Lite Mode enabled — unused modules hidden & RAM trimmed",
    toast_features_restored: "All visual & app features restored",

    cast_btn_tip: "Connect to a Wi-Fi speaker (Google Cast / DLNA)",
    cast_popover_title: "Connect to a device",
    cast_this_computer: "This Computer",
    cast_this_computer_sub: "Local system audio output",
    cast_speakers_heading: "Wi-Fi Speakers (Google Cast & DLNA)",
    cast_scanning_label: "Scanning local Wi-Fi network...",
    cast_empty_label: "No Google Cast or DLNA speakers found on your LAN.",
    cast_connecting_label: "Connecting...",
    cast_connected_label: "Connected",
    cast_disconnect_btn: "Disconnect",
    cast_local_suspended_note: "Local audio sink is suspended to save RAM while casting (EQ/DSP bypassed).",
    cast_rescan_tip: "Rescan Wi-Fi speakers",
    cast_firewall_toast: "Speaker could not fetch audio from PC — allow MotlySCL through Firewall (Private network) or disable router AP isolation.",
    cast_disconnected_toast: "Returned playback to This Computer",

    transition_card_title: "Track Transitions & AutoMix",
    transition_card_sub: "Seamless equal-power crossfade and automatic beat-synced transitions between tracks.",
    transition_mode_off: "Off",
    transition_mode_crossfade: "Crossfade",
    transition_mode_automix: "AutoMix (Beat-Sync)",
    transition_desc_off: "Tracks play back-to-back with no overlap.",
    transition_desc_crossfade: "Smooth equal-power volume crossfade at track endings.",
    transition_desc_automix: "Analyzes outro/intro beats in background (~5 KB RAM), trims silence, aligns beats, and falls back to clean crossfade when tempos differ.",

    ctx_play_now: "Play Now",
    ctx_play_next: "Play Next",
    ctx_move_up: "Move Up in Queue",
    ctx_move_down: "Move Down in Queue",
    ctx_view_artist: "View Artist Profile",
    ctx_copy_link: "Copy SoundCloud Link",
    queue_tab_up_next: "Up Next",
    queue_tab_recent: "Recently Played",
    clear_history_btn: "Clear History",
    recent_empty_title: "No listening history yet",
    recent_empty_sub: "Tracks you play appear here automatically (up to 50 recent tracks).",
    norm_title: "Smart Volume Normalization",
    norm_sub: "Smoothly levels quiet and loud tracks to -14 dBFS with soft peak protection.",
    time_remaining_tip: "Click to toggle remaining / total time",
    quick_audio_tip: "Quick Audio, EQ, Sleep Timer & A–B Loop (hover volume to scroll)",
    quick_audio_title: "Quick Audio Controls",
    quick_open_settings: "Open Full Audio Settings",
    sleep_timer_title: "Sleep Timer",
    sleep_off: "Off",
    sleep_end_track: "End of Track",
    sleep_triggered_toast: "Sleep Timer paused playback",
    ab_loop_title: "A–B Section Loop",
    ab_set_a: "Mark A",
    ab_set_b: "Mark B",
    ab_clear: "Clear A–B",
    shortcuts_title: "Keyboard & Mouse Shortcuts",
    toast_url_resolving: "Opening SoundCloud link...",
    update_card_title: "Updates",
    update_startup_title: "Check for updates on startup",
    update_startup_sub: "Runs a single 0-byte HEAD request once at launch (no background polling, no auto-download).",
    update_check_btn: "Check for updates",
    update_checking_btn: "Checking...",
    update_now_btn: "Update Now",
    update_dismiss_tip: "Dismiss this version",
    update_up_to_date: "You are on the latest version.",
    update_check_failed: "Could not check for updates right now.",

    discord_card_title: "Discord Rich Presence",
    discord_card_sub: "Share live \"Listening to MotlySCL\" status with artwork, timestamps, and SoundCloud links via local Discord IPC (no CPU spin if Discord is closed).",
    discord_enable_title: "Enable Discord Rich Presence",
    discord_enable_sub: "Connects safely in the background and clears your status automatically on pause idle or quit.",
    discord_appid_label: "Custom Discord Application ID (optional, leave empty for MotlySCL default)",
    discord_save_id_btn: "Apply ID",
    discord_reset_id_btn: "Default",
    discord_id_saved_toast: "Discord Application ID updated",
    discord_id_invalid_toast: "Invalid Discord Application ID (expected 17–22 digits)",
};

static VIETNAMESE_STRINGS: Strings = Strings {
    nav_search: "Tìm kiếm",
    nav_likes: "Bài đã thích",
    nav_playlists: "Danh sách phát",
    nav_queue: "Hàng đợi",
    nav_settings: "Cài đặt",
    sidebar_playlists_header: "DANH SÁCH PHÁT",
    sidebar_expand: "Mở rộng thanh bên",
    sidebar_collapse: "Thu gọn thanh bên",

    search_placeholder: "Tìm bài hát, nghệ sĩ, bản remix...",
    search_clear: "Xóa tìm kiếm",
    account_signin_tip: "Đăng nhập SoundCloud",
    account_settings_suffix: "Cài đặt tài khoản",
    search_tab_tracks: "Bài hát",
    search_tab_users: "Nghệ sĩ & Người dùng",
    search_users_empty_title: "Tìm Nghệ sĩ & Nhà sáng tạo",
    search_users_empty_sub: "Tìm theo tên hiển thị hoặc handle của nghệ sĩ, sau đó bấm vào thẻ để khám phá nhạc của họ.",
    search_empty_title: "Tìm kiếm trên SoundCloud",
    search_empty_sub: "Nhấn Enter hoặc Ctrl+F để tìm bài hát, nghệ sĩ và DJ set.",
    search_results_label: "Kết quả tìm kiếm",
    search_users_label: "Nghệ sĩ & Người dùng",
    play_all: "Phát tất cả",
    load_more: "Tải thêm",
    loading: "Đang tải...",

    likes_signin_title: "Đăng nhập để xem Bài đã thích",
    likes_signin_sub: "Cấp quyền 1 chạm trên trình duyệt hoặc chọn cách đăng nhập theo trình duyệt trong Cài đặt tài khoản.",
    playlists_signin_title: "Đăng nhập để duyệt Danh sách phát",
    playlists_signin_sub: "Cấp quyền 1 chạm trên trình duyệt hoặc chọn cách đăng nhập theo trình duyệt trong Cài đặt tài khoản.",
    signin_with_soundcloud: "Đăng nhập SoundCloud",
    account_settings_btn: "Cài đặt tài khoản",
    likes_title: "Bài đã thích",
    likes_refresh_tip: "Làm mới bài đã thích",
    likes_filter_hint: "Lọc nhanh bài đã thích...",
    likes_empty_match_title: "Không có bài đã thích phù hợp",
    likes_empty_match_sub: "Thử xóa bộ lọc hoặc làm mới thư viện của bạn.",
    load_more_likes: "Tải thêm bài đã thích",
    playlists_title: "Danh sách phát",
    playlists_refresh_tip: "Làm mới danh sách phát",
    playlists_empty_title: "Chưa có danh sách phát",
    playlists_empty_sub: "Hãy tạo hoặc thích danh sách phát trên SoundCloud rồi làm mới.",
    playlist_badge: "DANH SÁCH PHÁT",
    album_badge: "ALBUM",
    play_playlist_tip: "Phát danh sách",
    play_btn: "Phát",
    shuffle_btn: "Trộn bài",
    clear_btn: "Xóa hết",
    queue_title: "Hàng đợi",
    queue_empty_title: "Hàng đợi đang trống",
    queue_empty_sub: "Phát bất kỳ bài nào từ Tìm kiếm, Bài đã thích hoặc Danh sách phát để thêm vào hàng đợi.",
    like_tip: "Thích",
    unlike_tip: "Bỏ thích",
    add_to_queue_tip: "Thêm vào hàng đợi",
    remove_from_queue_tip: "Xóa khỏi hàng đợi",

    artist_fallback_name: "Nghệ sĩ",
    artist_profile_header: "Hồ sơ Nghệ sĩ",
    back_tip: "Quay lại",
    refresh_profile_tip: "Làm mới hồ sơ",
    open_in_browser_tip: "Mở hồ sơ trên trình duyệt",
    retry_btn: "Thử lại",
    loading_profile: "Đang tải hồ sơ từ SoundCloud...",
    creator_badge: "NGHỆ SĨ",
    verified_badge: "ĐÃ XÁC MINH",
    play_popular_btn: "Phát nổi bật",
    updating_btn: "Đang cập nhật...",
    following_btn: "Đang theo dõi",
    follow_btn: "Theo dõi",
    prof_popular_label: "Nổi bật",
    prof_tracks_label: "Bài hát",
    prof_playlists_label: "Playlist & Album",
    prof_likes_label: "Đã thích",
    prof_no_tracks_title: "Không tìm thấy bài hát",
    prof_no_tracks_sub: "Nghệ sĩ này chưa có bài hát công khai nào.",
    prof_no_uploads_title: "Chưa có bài hát đăng tải",
    prof_no_uploads_sub: "Nghệ sĩ này chưa đăng bài hát công khai nào.",
    prof_no_playlists_title: "Chưa có playlist hoặc album công khai",
    prof_no_playlists_sub: "Nghệ sĩ này chưa có playlist hay album công khai.",
    prof_no_likes_title: "Chưa có bài đã thích công khai",
    prof_no_likes_sub: "Danh sách thích của nghệ sĩ này đang trống hoặc để riêng tư.",

    now_playing_upper: "ĐANG PHÁT",
    now_playing_tip: "Đang phát",
    close_now_playing_tip: "Đóng Đang phát",
    close_now_playing_esc_tip: "Đóng Đang phát (Esc)",
    nothing_playing: "Chưa có bài hát nào đang phát",
    up_next: "Tiếp theo",
    clear_queue_tip: "Xóa hàng đợi",
    shuffle_upcoming_tip: "Trộn danh sách tiếp theo",
    like_track_tip: "Thích bài hát",
    unlike_track_tip: "Bỏ thích bài hát",
    copy_sc_link_tip: "Sao chép liên kết SoundCloud",
    ready_to_play: "Sẵn sàng phát nhạc SoundCloud",
    play_space_tip: "Phát (Space)",
    pause_space_tip: "Tạm dừng (Space)",
    prev_tip: "Bài trước (Ctrl+Left)",
    next_tip: "Bài sau (Ctrl+Right)",
    shuffle_tip: "Phát ngẫu nhiên",
    mute_tip: "Tắt tiếng",
    unmute_tip: "Bật tiếng",

    win_minimize: "Thu nhỏ",
    win_maximize: "Phóng to",
    win_restore: "Khôi phục",
    win_close: "Đóng",
    tray_hide: "Ẩn MotlySCL",
    tray_show: "Hiện MotlySCL",
    tray_play_pause: "Phát / Tạm dừng",
    tray_play: "Phát",
    tray_pause: "Tạm dừng",
    tray_next: "Bài tiếp theo",
    tray_prev: "Bài trước",
    tray_quit: "Thoát",

    settings_title: "Cài đặt",
    tab_audio: "Âm thanh",
    tab_equalizer: "Equalizer",
    tab_appearance: "Giao diện",
    tab_performance: "Hiệu năng",
    tab_storage: "Bộ nhớ đệm",
    tab_account: "Tài khoản & Chung",
    tab_about: "Giới thiệu",
    audio_device_title: "Thiết bị đầu ra âm thanh",
    audio_device_sub: "Chuyển đổi card âm thanh hoặc tai nghe trực tiếp không cần khởi động lại.",
    system_default: "Mặc định hệ thống",
    rescan_devices_tip: "Quét lại thiết bị âm thanh",
    default_endpoint_note: "Đang dùng thiết bị âm thanh mặc định của hệ điều hành.",
    stream_quality_title: "Chất lượng phát & Tốc độ",
    stream_quality_sub: "Điều chỉnh ưu tiên 256kbps AAC (bài không khóa DRM) và tốc độ phát. Bài khóa Widevine/PlayReady phát thử 30s.",
    prefer_hq_title: "Ưu tiên AAC chất lượng cao (256kbps Go+ không DRM)",
    prefer_hq_sub: "Yêu cầu luồng 256kbps/160kbps AAC trên các bài không dính khóa Widevine/PlayReady CENC DRM.",
    preview_badge_tip: "Đang phát bản nghe thử 30s chính chủ — bài gốc dùng khóa Widevine/PlayReady DRM (cần trình duyệt có CDM) hoặc yêu cầu Go+.",
    preview_now_playing_note: "Bản nghe thử 30s · Bài gốc khóa Widevine/PlayReady DRM",
    preview_toast: "Đang phát bản nghe thử 30s (bài khóa Widevine/PlayReady DRM)",
    eq_title: "Bộ cân bằng đồ họa 10 dải (Equalizer)",
    eq_sub: "Bộ lọc RBJ biquad thuần Rust áp dụng tức thì không gián đoạn và chuyển mượt không tiếng lách tách.",
    eq_enable: "Bật Equalizer",
    eq_anti_clip: "Tự động chống méo (Anti-Clip)",
    lang_card_title: "Ngôn ngữ / Language",
    lang_card_sub: "Chuyển đổi ngôn ngữ giao diện giữa Tiếng Anh (English) và Tiếng Việt.",
    backdrop_title: "Kiểu nền động",
    backdrop_sub: "Chọn giữa nền động 3 màu trích xuất từ ảnh bìa hoặc nền tĩnh siêu tiết kiệm pin.",
    accent_title: "Màu nhấn giao diện",
    accent_sub: "Tự động đồng bộ màu theo ảnh bìa bài đang phát hoặc ghim màu cố định.",
    density_title: "Mật độ giao diện & Thanh tiêu đề",
    density_sub: "Điều chỉnh độ thoáng danh sách bài hát và thanh tiêu đề không viền.",
    compact_rows_title: "Hàng bài hát thu gọn",
    compact_rows_sub: "Hiển thị nhiều bài hát hơn trên màn hình với chiều cao hàng 48px.",
    frameless_title: "Thanh tiêu đề tích hợp không viền",
    frameless_sub: "Thay thanh tiêu đề hệ điều hành bằng cụm nút điều khiển tích hợp (áp dụng ở lần mở sau).",
    cache_title: "Bộ nhớ đệm đĩa phát nhạc",
    cache_sub: "Bài hát phát qua bộ nhớ đệm đĩa giúp RAM luôn gọn nhẹ, không ôm toàn bộ tệp âm thanh.",
    clear_cache_btn: "Xóa bộ đệm",
    cache_limit_title: "Giới hạn bộ nhớ đệm tối đa (LRU)",
    tray_card_title: tray_word(
        "Khay hệ thống & Hành vi cửa sổ",
        "Thanh menu & Hành vi cửa sổ",
    ),
    tray_card_sub: "Giữ nhạc phát nền ở mức ~0% CPU khi bấm đóng cửa sổ.",
    close_to_tray_title: tray_word(
        "Thu nhỏ xuống khay hệ thống khi bấm Đóng",
        "Thu nhỏ xuống thanh menu khi bấm Đóng",
    ),
    close_to_tray_sub: tray_word(
        "Bấm nút đóng sẽ ẩn MotlySCL xuống khay hệ thống thay vì thoát hẳn ứng dụng.",
        "Bấm nút đóng sẽ ẩn MotlySCL xuống thanh menu thay vì thoát hẳn ứng dụng.",
    ),
    about_desc: platform_label(
        "Trình nghe nhạc SoundCloud thuần Native Rust siêu nhẹ cho Windows.",
        "Trình nghe nhạc SoundCloud thuần Native Rust siêu nhẹ cho Linux.",
        "Trình nghe nhạc SoundCloud thuần Native Rust siêu nhẹ cho macOS.",
    ),
    about_engine: "Nhân xử lý: winit + glutin + egui_glow (OpenGL) + rodio/symphonia + rustls (không Electron, không WebView2).",
    about_config_prefix: "Tệp cấu hình:",
    about_cache_prefix: "Đệm âm thanh:",
    about_crash_prefix: "Nhật ký lỗi:",
    about_license: "Mã nguồn mở giấy phép GPL-3.0. Logic API & xác thực nền tảng tham khảo từ LazerProOk1/soundcloud_mod (MIT).",

    account_card_title: "Tài khoản SoundCloud",
    account_card_sub: "Chọn trình duyệt bạn đang sử dụng bên dưới để được hướng dẫn đăng nhập nhanh và an toàn nhất.",
    browser_tab_chromium: "Chrome / Edge / Brave & Khác",
    browser_tab_firefox: "Firefox / Zen / LibreWolf",
    browser_tab_manual: "Nhập Token (F12)",
    recommended_badge: "KHUYÊN DÙNG",
    chromium_heading: "Đăng nhập 1-Click qua Trình duyệt (Chrome, Edge, Brave, Opera, Cốc Cốc & Mọi trình duyệt)",
    chromium_desc: "Đăng nhập an toàn qua máy chủ chính thức Motly Auth API (motlysuana.org). Trình duyệt sẽ mở trang xác nhận Allow của SoundCloud — không cần mở F12 hay sao chép cookie. Chrome/Edge (v127+) khóa cookie bằng App-Bound Encryption nên đăng nhập 1-click là tối ưu nhất.",
    signin_browser_allow_btn: "Đăng nhập SoundCloud (Browser Allow)",
    connecting_btn: "Đang kết nối...",
    use_backup_server_btn: "Dùng máy chủ dự phòng",
    gateway_hint: "Máy chủ chính: motlysuana.org (OAuth 2.1 + PKCE) · Tự động chuyển sang máy chủ dự phòng nếu gặp lỗi kết nối",
    waiting_browser_allow: "Đang chờ bạn bấm 'Allow' xác nhận trên trình duyệt...",
    server_motly_badge: "Máy chủ: motlysuana.org",
    server_backup_badge: "Máy chủ: Dự phòng (Backup)",
    open_link_btn: "Mở lại liên kết",
    copy_link_btn: "Sao chép liên kết",
    cancel_btn: "Hủy",
    firefox_heading: "Nhập Cookie tức thì (Firefox, Zen Browser, LibreWolf, Floorp, Waterfox)",
    firefox_step1: "1. Đảm bảo bạn đã đăng nhập sẵn soundcloud.com trên Firefox, Zen, LibreWolf, Floorp hoặc Waterfox.",
    firefox_step2: "2. Bấm nút bên dưới để đọc bản sao tạm an toàn của cookies.sqlite, mở khóa Direct api-v2 (256kbps AAC cho bài không khóa Widevine; bài khóa DRM phát 30s preview).",
    import_firefox_btn: "Tự động nhập Cookie Firefox / Zen",
    firefox_fallback_oauth_btn: "Dùng đăng nhập 1-Click trình duyệt",
    manual_heading: "Nhập trực tiếp oauth_token / Dán thông minh (Mọi trình duyệt qua F12)",
    manual_step1: "1. Mở soundcloud.com trên trình duyệt và đăng nhập tài khoản của bạn.",
    manual_step2: "2. Nhấn F12 -> Application (Chrome/Edge/Brave) hoặc Storage (Firefox) -> Cookies -> https://soundcloud.com.",
    manual_step3: "3. Sao chép giá trị oauth_token (bắt đầu bằng 2-...), hoặc dán cả chuỗi Cookie / lệnh cURL / JSON vào ô bên dưới:",
    show_token_btn: "Hiện",
    hide_token_btn: "Ẩn",
    clear_input_btn: "Xóa",
    verifying_btn: "Đang xác thực...",
    signin_btn: "Đăng nhập",
    view_profile_btn: "Xem hồ sơ",
    sync_library_btn: "Đồng bộ thư viện",
    sign_out_btn: "Đăng xuất",
    standard_account: "Tài khoản Tiêu chuẩn",
    mode_direct_api: "Direct api-v2",
    mode_motly_oauth: "Motly Auth (motlysuana.org)",
    mode_backup_oauth: "OAuth Dự phòng",
    mode_signed_in: "Đã đăng nhập",

    toast_opening_browser: "Đang mở trang đăng nhập SoundCloud qua motlysuana.org...",
    toast_opening_backup_browser: "Đang mở trang đăng nhập SoundCloud qua máy chủ dự phòng...",
    toast_oauth_cancelled: "Đã hủy đăng nhập qua trình duyệt",
    toast_cookie_imported: "Đã nhập cookie từ Firefox / Zen, đang xác thực...",
    toast_cookie_not_found: "Không tìm thấy cookie SoundCloud trong Firefox/Zen — hãy dùng đăng nhập 1-Click Browser Allow.",
    err_invalid_token: "Định dạng token không hợp lệ. Hãy dán oauth_token, Cookie header, cURL hoặc dùng Browser Allow.",
    toast_session_expired: "Phiên đăng nhập đã hết hạn — vui lòng đăng nhập lại",
    toast_signed_out: "Đã đăng xuất",
    toast_signin_to_follow: "Hãy đăng nhập để theo dõi nghệ sĩ",
    toast_signin_to_like: "Hãy đăng nhập để thích bài hát",
    toast_queue_shuffled: "Đã trộn hàng đợi",
    toast_link_copied: "Đã sao chép liên kết",
    toast_track_link_copied: "Đã sao chép liên kết bài hát",
    toast_syncing_library: "Đang đồng bộ thư viện SoundCloud...",
    toast_secrets_unavailable: "Đã lưu cài đặt, nhưng không tìm thấy Secret Service (GNOME Keyring / KWallet) nên không lưu được đăng nhập. Bạn sẽ bị đăng xuất ở lần mở tiếp theo.",
    toast_config_save_failed: "Không lưu được cài đặt — thay đổi có thể bị mất. Hãy kiểm tra quyền ghi đĩa.",
    eq_custom_presets: "Preset của tôi",
    eq_preset_name_ph: "Tên preset…",
    eq_save_preset: "Lưu EQ hiện tại thành preset",
    eq_preset_saved: "Đã lưu preset EQ",
    eq_preset_deleted: "Đã xóa preset EQ",
    eq_preset_name_taken: "Tên preset trùng với preset có sẵn",
    delete_playlist_btn: "Xóa playlist",
    toast_playlist_deleted: "Đã xóa playlist đã nhập",
    toast_import_save_failed: "Không thể lưu danh sách đã nhập xuống đĩa",
    radio_loading: "Đang tải danh sách gợi ý tương tự...",
    radio_empty: "Không tìm thấy bài hát tương tự",
    lyrics_tab: "Lời bài hát",
    now_playing_tab: "Đang phát",
    lyrics_searching: "Đang tìm lời bài hát...",
    lyrics_instrumental: "Nhạc không lời (Instrumental)",
    lyrics_not_found: "Không tìm thấy lời bài hát cho bản nhạc này.",
    lyrics_retry: "Tìm lại lời bài hát",
    lyrics_copy: "Sao chép lời bài hát",
    lyrics_copy_line: "Sao chép dòng này",
    import_hint_text: "https://youtube.com/playlist?list=...  hoặc  https://open.spotify.com/playlist/...  hoặc  Nghệ sĩ - Tên bài",
    import_name_hint: "Danh sách nhạc đã nhập",
    import_no_matches: "Không tìm thấy bài hát khớp trên SoundCloud.",
    import_starting_btn: "Đang đồng bộ...",

    perf_mode_title: "Cấu hình Hiệu năng & Mức ăn RAM",
    perf_mode_sub: "Mặc định mọi tính năng đều bật cho trải nghiệm đầy đủ. Tắt mục nào sẽ ẩn giao diện, giải phóng RAM/GPU ngay lập tức và luôn giữ TẮT ở các lần mở app sau.",
    perf_enable_ultra_lite: "Bật chế độ Siêu nhẹ (Ultra-Lite)",
    perf_restore_defaults: "Bật lại toàn bộ mặc định",
    perf_status_full: "Đầy đủ tính năng (Mặc định)",
    perf_status_lite: "Chế độ Siêu nhẹ",
    perf_visual_card_title: "Đồ họa, Ảnh bìa & Font chữ (Giảm RAM trực tiếp)",
    perf_visual_card_sub: "Tắt các mục này giúp giảm rõ rệt bộ nhớ đệm GPU (VRAM), tải font hệ thống và RAM khi mở cửa sổ.",
    perf_backdrop_title: "Nền động Kawarp & Hiệu ứng kính Liquid Glass",
    perf_backdrop_sub: "Hiển thị nền ảnh bìa chuyển động, đổ bóng và viền sáng kính mờ. Tắt để chuyển sang nền phẳng siêu nhẹ.",
    perf_artwork_title: "Bộ nhớ đệm ảnh bìa Album",
    perf_artwork_sub: "Giảm hoặc tắt tải ảnh bìa ở danh sách để cắt giảm RAM driver OpenGL trên máy cấu hình thấp.",
    perf_cjk_title: "Tự động nạp font Nhật / Hàn / Trung / Emoji",
    perf_cjk_sub: "Chỉ nạp gói font hệ thống (+15–50 MB trên Windows) khi gặp bài CJK. Tắt hẳn để đảm bảo 0 MB RAM font phụ.",
    perf_audio_card_title: "Các tính năng Xử lý Âm thanh (Tắt / Bật độc lập)",
    perf_audio_card_sub: "Bật tắt riêng từng thành phần (ví dụ: tắt Equalizer nhưng vẫn bật AutoMix). Cấu hình đã lưu được giữ nguyên khi tắt.",
    perf_eq_title: "Bộ cân bằng Equalizer 10 dải (EQ)",
    perf_eq_sub: "Ẩn tab Equalizer và phần chỉnh EQ nhanh; tắt là bỏ qua hoàn toàn bộ lọc EQ (0% CPU lọc).",
    perf_speed_pitch_title: "Tốc độ phát (Speed) & Đổi tông (Pitch)",
    perf_speed_pitch_sub: "Ẩn thanh trượt Speed/Pitch và đưa bộ WSOLA về passthrough 0 cấp phát bộ nhớ.",
    perf_transitions_title: "Chuyển bài mượt (Crossfade) & AutoMix theo BPM",
    perf_transitions_sub: "Tự động hòa âm và khớp nhịp giữa hai bài. Tắt sẽ ngừng nạp trước bài kế tiếp và xả sạch buffer chuyển cảnh.",
    perf_norm_title: "Cân bằng âm lượng thông minh (-14 dBFS)",
    perf_norm_sub: "Tự điều chỉnh độ lớn đồng đều giữa các bài. Tắt để phát nguyên bản 0% chi phí xử lý.",
    perf_modules_card_title: "Các tính năng Mở rộng của Ứng dụng",
    perf_modules_card_sub: "Tắt hẳn từng mục bạn không dùng: tắt là ẩn giao diện, dừng tác vụ ngầm và giải phóng bộ nhớ đệm ngay lập tức.",
    perf_discover_title: "Trang Khám phá (Discover Charts)",
    perf_discover_sub: "Mục bảng xếp hạng & playlist thịnh hành ở thanh bên. Tắt là ngừng tải và xả danh sách Discover.",
    perf_radio_title: "Radio tự tìm bài tương tự (Track Radio)",
    perf_radio_sub: "Tự thêm bài gợi ý khi phát 1 bài từ Tìm kiếm và hiện nút Radio trong Now Playing.",
    perf_lyrics_title: "Lời bài hát đồng bộ (Lyrics LRCLib)",
    perf_lyrics_sub: "Ẩn nút/tab Lời bài hát, hủy tìm kiếm từ lrclib.net và giải phóng bộ nhớ lời bài hát.",
    perf_miniplayer_title: "Miniplayer nổi trên cùng (Ctrl+M)",
    perf_miniplayer_sub: "Nút thu gọn Miniplayer ở thanh phát và phím tắt Ctrl+M.",
    perf_import_title: "Nhập Playlist từ nền tảng khác",
    perf_import_sub: "Cho phép nhập playlist từ YouTube / Spotify / Apple Music / Deezer / CSV trong mục Playlist; tắt để hủy & xóa bộ nhớ nhập.",
    perf_wifi_cast_title: "Kết nối loa Wi-Fi (Google Cast & DLNA)",
    perf_wifi_cast_sub: "Hiện nút chọn loa Wi-Fi trên thanh phát. Tiêu tốn 0 RAM và không chạy ngầm khi chưa mở; tắt để ẩn hoàn toàn.",
    perf_discord_title: "Hiển thị trên Discord (Rich Presence)",
    perf_discord_sub: "Hiện \"Listening to MotlySCL\" kèm ảnh bìa, thanh thời gian chạy thật và 2 nút bấm trên Discord. Tắt đi là 0 socket, 0 tác vụ ngầm.",
    toast_ultra_lite_on: "Đã bật chế độ Siêu nhẹ — ẩn bớt tính năng và thu hồi RAM",
    toast_features_restored: "Đã bật lại toàn bộ giao diện & tính năng đầy đủ",

    cast_btn_tip: "Kết nối loa Wi-Fi (Google Cast / DLNA)",
    cast_popover_title: "Kết nối thiết bị phát",
    cast_this_computer: "Máy tính này",
    cast_this_computer_sub: "Phát trực tiếp qua thiết bị âm thanh cục bộ",
    cast_speakers_heading: "Loa Wi-Fi (Google Cast & DLNA)",
    cast_scanning_label: "Đang quét mạng Wi-Fi nội bộ...",
    cast_empty_label: "Không tìm thấy loa Google Cast hoặc DLNA trong mạng LAN.",
    cast_connecting_label: "Đang kết nối...",
    cast_connected_label: "Đang phát",
    cast_disconnect_btn: "Ngắt kết nối",
    cast_local_suspended_note: "Âm thanh trên máy đang tạm nghỉ khi phát qua loa để tiết kiệm RAM (bỏ qua EQ/DSP).",
    cast_rescan_tip: "Quét lại loa Wi-Fi",
    cast_firewall_toast: "Loa không tải được nhạc từ máy tính — hãy cho phép MotlySCL qua Firewall (mạng Private) hoặc tắt AP Isolation trên router.",
    cast_disconnected_toast: "Đã chuyển phát nhạc về lại máy tính",

    transition_card_title: "Chuyển bài mượt & AutoMix",
    transition_card_sub: "Chuyển bài không ngắt quãng với đường cong âm lượng đều và tự động căn nhịp (BPM).",
    transition_mode_off: "Tắt",
    transition_mode_crossfade: "Chuyển mượt",
    transition_mode_automix: "AutoMix (Căn nhịp)",
    transition_desc_off: "Phát nối tiếp từng bài bình thường, không trộn âm.",
    transition_desc_crossfade: "Tự động giảm dần bài cũ và nâng dần bài mới êm ái, không bị hụt âm lượng.",
    transition_desc_automix: "Phân tích nhịp cuối/đầu bài siêu nhẹ (~5 KB RAM), cắt khoảng lặng, tự động căn nhịp và chuyển mượt nếu BPM chênh lệch lớn.",

    ctx_play_now: "Phát ngay",
    ctx_play_next: "Phát tiếp theo",
    ctx_move_up: "Đẩy lên trong hàng đợi",
    ctx_move_down: "Đẩy xuống trong hàng đợi",
    ctx_view_artist: "Xem hồ sơ Nghệ sĩ",
    ctx_copy_link: "Sao chép liên kết SoundCloud",
    queue_tab_up_next: "Sắp phát",
    queue_tab_recent: "Đã nghe gần đây",
    clear_history_btn: "Xóa lịch sử",
    recent_empty_title: "Chưa có lịch sử nghe",
    recent_empty_sub: "Bài hát bạn phát sẽ tự động lưu tại đây (tối đa 50 bài gần nhất).",
    norm_title: "Tự động cân bằng âm lượng",
    norm_sub: "Giữ âm lượng đồng đều giữa các bài to/nhỏ (-14 dBFS) và bảo vệ chống vỡ tiếng.",
    time_remaining_tip: "Bấm để chuyển Thời gian còn lại / Tổng",
    quick_audio_tip: "Âm thanh nhanh, EQ, Hẹn giờ & Lặp A–B (lăn chuột lên thanh âm lượng)",
    quick_audio_title: "Điều khiển Âm thanh nhanh",
    quick_open_settings: "Mở Cài đặt Âm thanh đầy đủ",
    sleep_timer_title: "Hẹn giờ tắt nhạc",
    sleep_off: "Tắt",
    sleep_end_track: "Hết bài này",
    sleep_triggered_toast: "Hẹn giờ tắt nhạc đã tạm dừng phát",
    ab_loop_title: "Lặp đoạn A–B",
    ab_set_a: "Đặt mốc A",
    ab_set_b: "Đặt mốc B",
    ab_clear: "Xóa lặp A–B",
    shortcuts_title: "Phím tắt & Thao tác nhanh",
    toast_url_resolving: "Đang mở liên kết SoundCloud...",
    update_card_title: "Cập nhật phiên bản",
    update_startup_title: "Kiểm tra bản mới khi mở app",
    update_startup_sub: "Chỉ gửi đúng 1 yêu cầu HEAD 0-byte lúc mở ứng dụng (không chạy ngầm, không tự tải file).",
    update_check_btn: "Kiểm tra cập nhật",
    update_checking_btn: "Đang kiểm tra...",
    update_now_btn: "Cập nhật ngay",
    update_dismiss_tip: "Bỏ qua phiên bản này",
    update_up_to_date: "Bạn đang dùng phiên bản mới nhất.",
    update_check_failed: "Không thể kiểm tra cập nhật lúc này.",

    discord_card_title: "Discord Rich Presence",
    discord_card_sub: "Hiện trạng thái \"Listening to MotlySCL\" kèm ảnh bìa, thanh thời gian và nút nghe trên SoundCloud qua Discord IPC cục bộ (không tốn CPU khi tắt Discord).",
    discord_enable_title: "Bật Discord Rich Presence",
    discord_enable_sub: "Tự nối lại an toàn khi bạn mở Discord sau app và tự xóa trạng thái khi tạm dừng lâu hoặc thoát.",
    discord_appid_label: "Discord Application ID tùy chỉnh (không bắt buộc, để trống dùng ID mặc định của MotlySCL)",
    discord_save_id_btn: "Lưu ID",
    discord_reset_id_btn: "Mặc định",
    discord_id_saved_toast: "Đã cập nhật Discord Application ID",
    discord_id_invalid_toast: "Application ID không hợp lệ (cần 17–22 chữ số)",
};

pub const fn tr(lang: Language) -> &'static Strings {
    match lang {
        Language::English => &ENGLISH_STRINGS,
        Language::Vietnamese => &VIETNAMESE_STRINGS,
    }
}

pub fn tracks_count(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("{count} tracks"),
        Language::Vietnamese => format!("{count} bài hát"),
    }
}

pub fn playlist_subtitle(lang: Language, track_count: usize, creator: &str) -> String {
    match lang {
        Language::English => format!("{track_count} tracks · {creator}"),
        Language::Vietnamese => format!("{track_count} bài hát · {creator}"),
    }
}

pub fn followers_tracks(lang: Language, followers: &str, tracks: u64) -> String {
    match lang {
        Language::English => format!("{followers} followers · {tracks} tracks"),
        Language::Vietnamese => format!("{followers} người theo dõi · {tracks} bài hát"),
    }
}

pub fn profile_stats_line(
    lang: Language,
    followers: &str,
    following: &str,
    tracks: u64,
    likes: &str,
) -> String {
    match lang {
        Language::English => format!(
            "{followers} followers  ·  {following} following  ·  {tracks} tracks  ·  {likes} likes"
        ),
        Language::Vietnamese => format!(
            "{followers} người theo dõi  ·  {following} đang theo dõi  ·  {tracks} bài hát  ·  {likes} lượt thích"
        ),
    }
}

pub fn view_artist_profile_tip(lang: Language, artist: &str) -> String {
    match lang {
        Language::English => format!("View {artist} profile"),
        Language::Vietnamese => format!("Xem hồ sơ {artist}"),
    }
}

pub fn back_to_tip(lang: Language, label: &str) -> String {
    match lang {
        Language::English => format!("Back to {label}"),
        Language::Vietnamese => format!("Quay lại {label}"),
    }
}

pub fn playback_speed_label(lang: Language, speed: f32) -> String {
    match lang {
        Language::English => format!("Playback Speed: {speed:.2}×"),
        Language::Vietnamese => format!("Tốc độ phát: {speed:.2}×"),
    }
}

pub fn brightness_label(lang: Language, pct: i32) -> String {
    match lang {
        Language::English => format!("Backdrop Brightness: {pct}%"),
        Language::Vietnamese => format!("Độ sáng nền: {pct}%"),
    }
}

pub fn cache_used_label(lang: Language, mb: f64, tracks: usize) -> String {
    let size_text = if mb >= 1024.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    };
    match lang {
        Language::English => format!("{size_text} used  ·  {tracks} cached tracks"),
        Language::Vietnamese => format!("Đã dùng {size_text}  ·  {tracks} bài đã đệm"),
    }
}

pub fn cache_folder_label(lang: Language, path: &str) -> String {
    match lang {
        Language::English => format!("Folder: {path}"),
        Language::Vietnamese => format!("Thư mục: {path}"),
    }
}

pub fn eq_preset_label(lang: Language, preset_key: &'static str) -> &'static str {
    match lang {
        Language::English => preset_key,
        Language::Vietnamese => match preset_key {
            "Flat" => "Phẳng (Flat)",
            "Bass Boost" => "Tăng Bass",
            "Vocal" => "Giọng hát (Vocal)",
            "Electronic" => "Điện tử (EDM)",
            "Rock" => "Rock",
            "Pop" => "Pop",
            "Acoustic" => "Acoustic",
            "Late Night" => "Nghe đêm (Late Night)",
            other => other,
        },
    }
}

pub fn signed_in_toast(lang: Language, username: &str) -> String {
    match lang {
        Language::English => format!("Signed in as {username}"),
        Language::Vietnamese => format!("Đã đăng nhập với tên {username}"),
    }
}

pub fn signed_in_oauth_toast(lang: Language, username: &str, is_primary: bool) -> String {
    match (lang, is_primary) {
        (Language::English, true) => {
            format!("Signed in via Motly Auth (motlysuana.org) as {username}")
        }
        (Language::English, false) => format!("Signed in via backup OAuth as {username}"),
        (Language::Vietnamese, true) => {
            format!("Đã đăng nhập qua motlysuana.org với tên {username}")
        }
        (Language::Vietnamese, false) => {
            format!("Đã đăng nhập qua máy chủ dự phòng với tên {username}")
        }
    }
}

pub fn playback_failed_toast(lang: Language, err: &str) -> String {
    match lang {
        Language::English => format!("Playback failed: {err}"),
        Language::Vietnamese => format!("Phát nhạc thất bại: {err}"),
    }
}

pub fn added_to_queue_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Added '{title}' to queue"),
        Language::Vietnamese => format!("Đã thêm '{title}' vào hàng đợi"),
    }
}

pub fn audio_output_toast(lang: Language, device: &str) -> String {
    match lang {
        Language::English => format!("Audio output: {device}"),
        Language::Vietnamese => format!("Đầu ra âm thanh: {device}"),
    }
}

pub fn cleared_cache_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Cleared {count} cached audio files"),
        Language::Vietnamese => format!("Đã xóa {count} tệp nhạc đệm"),
    }
}

pub fn import_matching_label(lang: Language, cur: usize, total: usize) -> String {
    match lang {
        Language::English => format!("Matching {cur}/{total}..."),
        Language::Vietnamese => format!("Đang khớp {cur}/{total}..."),
    }
}

pub fn imported_playlist_toast(lang: Language, title: &str, count: usize) -> String {
    match lang {
        Language::English => format!("Imported '{title}' ({count} tracks)"),
        Language::Vietnamese => format!("Đã nhập '{title}' ({count} bài)"),
    }
}

pub fn perf_custom_status_label(lang: Language, disabled_count: usize) -> String {
    let total = crate::config::PERF_FEATURE_COUNT;
    match lang {
        Language::English => format!("Custom ({disabled_count}/{total} off)"),
        Language::Vietnamese => format!("Tùy chỉnh (Tắt {disabled_count}/{total})"),
    }
}

pub fn cast_connected_toast(lang: Language, device_name: &str) -> String {
    match lang {
        Language::English => format!("Connected to {device_name}"),
        Language::Vietnamese => format!("Đã kết nối tới {device_name}"),
    }
}

pub fn cast_connect_failed_toast(lang: Language, device_name: &str, err: &str) -> String {
    match lang {
        Language::English => format!("Could not connect to {device_name}: {err}"),
        Language::Vietnamese => format!("Không thể kết nối tới {device_name}: {err}"),
    }
}

pub fn transition_duration_label(lang: Language, secs: f32) -> String {
    match lang {
        Language::English => format!("Transition Duration: {secs:.1}s"),
        Language::Vietnamese => format!("Thời lượng chuyển bài: {secs:.1} giây"),
    }
}

pub fn play_next_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Playing '{title}' next"),
        Language::Vietnamese => format!("Sẽ phát '{title}' ngay sau bài này"),
    }
}

pub fn sleep_remaining_label(lang: Language, secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    match lang {
        Language::English => format!("Pauses in {mins}:{rem:02}"),
        Language::Vietnamese => format!("Tự dừng sau {mins}:{rem:02}"),
    }
}

pub fn update_available_label(lang: Language, tag: &str) -> String {
    match lang {
        Language::English => format!("Update {tag} available"),
        Language::Vietnamese => format!("Có bản mới {tag}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_language_is_english_and_all_variants_have_distinct_translations() {
        assert_eq!(Language::default(), Language::English);
        let en = tr(Language::English);
        let vi = tr(Language::Vietnamese);

        assert_ne!(en.settings_title, vi.settings_title);
        assert_ne!(en.account_card_title, vi.account_card_title);
        assert_ne!(en.nav_search, vi.nav_search);
        assert_ne!(en.transition_card_title, vi.transition_card_title);
        assert!(!en.chromium_desc.is_empty());
        assert!(!vi.chromium_desc.is_empty());
        assert!(en.gateway_hint.contains("motlysuana.org"));
        assert!(vi.gateway_hint.contains("motlysuana.org"));
    }

    #[test]
    fn formatted_helpers_render_clean_english_and_vietnamese() {
        assert_eq!(tracks_count(Language::English, 5), "5 tracks");
        assert_eq!(tracks_count(Language::Vietnamese, 5), "5 bài hát");
        assert_eq!(
            transition_duration_label(Language::English, 5.0),
            "Transition Duration: 5.0s"
        );
        assert_eq!(
            transition_duration_label(Language::Vietnamese, 5.0),
            "Thời lượng chuyển bài: 5.0 giây"
        );
        assert_eq!(
            eq_preset_label(Language::Vietnamese, "Bass Boost"),
            "Tăng Bass"
        );
        assert!(cache_used_label(Language::English, 250.0, 42).contains("250.0 MB"));
        assert!(cache_used_label(Language::English, 2048.0, 300).contains("2.00 GB"));
        assert!(cache_used_label(Language::Vietnamese, 5120.0, 800).contains("5.00 GB"));
        assert!(
            signed_in_oauth_toast(Language::Vietnamese, "Minh", true).contains("motlysuana.org")
        );
    }

    #[test]
    fn keys_macos_rewrites_spaced_and_compact_ctrl_shortcuts() {
        assert_eq!(keys_macos("Previous (Ctrl+Left)"), "Previous (⌘←)");
        assert_eq!(keys_macos("Next (Ctrl+Right)"), "Next (⌘→)");
        assert_eq!(keys_macos("Ctrl + Left / Right"), "⌘← / ⌘→");
        assert_eq!(
            keys_macos("Floating Miniplayer (Ctrl+M)"),
            "Floating Miniplayer (⇧⌘M)"
        );
        assert_eq!(keys_macos("Ctrl + M"), "⇧⌘M");
        assert_eq!(keys_macos("Press Enter or Ctrl+F"), "Press Enter or ⌘F");
        assert_eq!(keys_macos("Ctrl + V"), "⌘V");
        assert_eq!(keys_macos("Ctrl + + / - / 0"), "⌘+ / ⌘- / ⌘0");
        assert_eq!(keys_macos("?  or  Ctrl + /"), "?  or  ⌘/");
    }
}
