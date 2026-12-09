pub mod backdrop;
#[cfg(feature = "demo-capture")]
pub mod demo;
mod display_text;
pub mod feed_view;
pub mod icons;
pub mod login_view;
pub mod main_view;
pub mod miniplayer;
pub mod now_playing;
pub mod overlays;
pub mod performance_view;
pub mod player_bar;
pub mod profile_view;
pub mod settings_view;
pub mod sidebar;
pub mod theme;
pub mod titlebar;
pub mod widgets;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::api::auth::is_unauthorized_auth_error;
use crate::api::catalog::{is_soundcloud_url, ResolvedSoundCloudUrl};
use crate::api::feed::{append_dedup_capped, MAX_FEED_ITEMS};
use crate::api::importer::{
    extract_playlist_seeds, load_imported_playlists, match_seeds_on_soundcloud,
    save_imported_playlists,
};
use crate::api::lyrics::{fetch_lyrics_for_track, TrackLyrics};
use crate::api::oauth_login::{import_firefox_oauth_token, run_browser_oauth_flow};
use crate::api::{SoundCloudClient, MOTLY_AUTH_API_HOST};
use crate::artwork::{ArtworkCache, ArtworkPalette};
use crate::audio::headless::compute_next_track_hint;
use crate::audio::{
    list_output_devices, AudioEngine, EqParams, HeadlessController, MediaAction, MediaController,
    PlayTrackRequest,
};
use crate::cast::{CastConnectionState, CastDevice, CastManager};
use crate::config::{
    extract_smart_token, normalize_oauth_token, AppConfig, ArtworkMode, BackdropStyle,
    TransitionMode,
};
use crate::history::{load_recent_history, record_recent_track, save_recent_history};
use crate::i18n::{
    added_to_queue_toast, audio_output_toast, cast_connect_failed_toast, cast_connected_toast,
    cleared_cache_toast, imported_playlist_toast, play_next_toast, playback_failed_toast,
    signed_in_oauth_toast, signed_in_toast, tr, update_available_label,
};
use crate::library_cache::{clear_library_cache, load_library_cache, save_library_cache};
use crate::models::{
    AppEvent, LoginBrowserTab, NavTab, Playlist, ProfileTab, RepeatMode, SearchMode, SettingsTab,
    StreamQuality, Toast, ToastKind, Track, User, UserProfile,
};
use crate::playback_progress::{
    PlaybackProgressStore, ProgressDiskSaver, MIN_SAVE_POSITION_SECS,
    PERIODIC_CHECKPOINT_MIN_DELTA_SECS, PERIODIC_CHECKPOINT_SECS,
};
use crate::platform::{NativeApp, TrayAction, TrayController};
use crate::presence::discord::{
    is_valid_client_id as is_valid_discord_id, normalize_client_id as normalize_discord_id,
    DEFAULT_DISCORD_APP_ID,
};
use crate::presence::PresenceController;
use crate::ui::backdrop::DynamicBackdrop;
use crate::ui::main_view::{render_main_view, LikesFilterCache, MainViewProps};
use crate::ui::miniplayer::{render_miniplayer, MiniplayerLayout, MiniplayerProps};
use crate::ui::overlays::{
    render_cast_popover, render_queue_drawer, render_quick_audio_popover, render_shortcuts_modal,
    CastPopoverProps, QueueDrawerProps, QuickAudioProps,
};
use crate::ui::player_bar::{render_player_bar, PlayerBarProps};
use crate::ui::sidebar::{render_sidebar, SidebarProps};
use crate::ui::theme::{
    anim_bool, apply_theme, detect_script_mask, ease_out_cubic, ensure_script_fonts, lerp_color,
    reset_heavy_script_fonts, resolve_accent, restore_ui_fonts, semibold, set_active_theme,
    set_backdrop_effects_enabled, sync_script_fonts, with_alpha, BG_BASE, ERROR_RED, GLASS_MODAL,
    GREEN_GO, TEXT_PRIMARY,
};
use crate::ui::titlebar::{handle_resize_edges, render_window_controls};
use crate::ui::widgets::{ambient_backdrop, soft_shadow, FrameProgressGuard};
use crate::updater::{check_latest_release_once, UpdateInfo};

const SEARCH_PAGE_SIZE: usize = 25;
const TOAST_LIFETIME_SECS: f64 = 4.0;

pub struct MotlyApp {
    rt: tokio::runtime::Handle,
    egui_ctx: egui::Context,
    cfg_path: PathBuf,
    cfg_path_str: String,
    cache_dir_str: String,
    crash_log_path_str: String,
    config: AppConfig,
    client: SoundCloudClient,
    audio: AudioEngine,
    headless: HeadlessController,
    presence: PresenceController,
    artwork: ArtworkCache,
    media: MediaController,
    tray: Option<TrayController>,
    backdrop: DynamicBackdrop,
    window_hidden: Arc<AtomicBool>,
    wake_ui: Arc<dyn Fn() + Send + Sync>,
    hide_requested: bool,
    frameless: bool,

    event_tx: Sender<AppEvent>,
    event_rx: Receiver<AppEvent>,
    media_rx: Receiver<MediaAction>,
    tray_rx: Receiver<TrayAction>,

    active_tab: NavTab,
    settings_tab: SettingsTab,
    return_page: Option<ReturnPage>,
    ui_zoom: f32,
    login_browser_tab: LoginBrowserTab,
    show_token_plain: bool,
    now_playing_open: bool,
    user: Option<User>,
    token_input: String,
    eq_preset_name: String,
    auth_busy: bool,
    auth_error: Option<String>,
    oauth_waiting_url: Option<String>,
    oauth_waiting_host: Option<String>,
    oauth_cancel: Arc<AtomicBool>,
    oauth_flow_gen: u64,
    auth_session_gen: u64,
    profile_load_gen: u64,
    has_session_auth: bool,
    discord_id_input: String,
    loaded_script_fonts: u8,

    output_devices: Vec<String>,
    cache_bytes: u64,
    cache_tracks: usize,

    search_query: String,
    search_mode: SearchMode,
    search_gen: u64,
    search_tracks_query: String,
    search_users_query: String,
    search_results: Vec<Track>,
    search_has_more: bool,
    search_users: Vec<UserProfile>,
    search_users_has_more: bool,
    search_busy: bool,
    search_error: Option<String>,

    profile_view_open: bool,
    active_profile: Option<UserProfile>,
    profile_tab: ProfileTab,
    profile_popular: Vec<Track>,
    profile_tracks: Vec<Track>,
    profile_tracks_next: Option<String>,
    profile_playlists: Vec<Playlist>,
    profile_selected_playlist: Option<Playlist>,
    profile_likes: Vec<Track>,
    profile_likes_next: Option<String>,
    profile_busy: bool,
    profile_tracks_busy: bool,
    profile_likes_busy: bool,
    profile_follow_busy: bool,
    profile_error: Option<String>,

    likes_tracks: Vec<Track>,
    likes_rev: u64,
    likes_filter: String,
    /// Memoized filtered view: invalidated when filter text or likes list revision changes.
    /// Stores indices rather than cloning `Track` items on every frame.
    likes_filtered_cache: LikesFilterCache,
    likes_next_href: Option<String>,
    likes_busy: bool,
    likes_error: Option<String>,

    playlists: Vec<Playlist>,
    imported_playlists: Vec<Playlist>,
    selected_playlist_id: Option<u64>,
    pending_play_playlist_id: Option<u64>,
    playlists_busy: bool,
    playlists_error: Option<String>,

    // Discover charts & recommended playlists
    discover_kind: String,
    discover_genre: String,
    discover_tracks: Vec<Track>,
    discover_playlists: Vec<Playlist>,
    selected_discover_playlist: Option<Playlist>,
    discover_busy: bool,
    discover_gen: u64,
    discover_error: Option<String>,

    // Following Feed (strictly on-demand, cleared on tab leave / tray / disable)
    feed_items: Vec<crate::models::FeedItem>,
    feed_filter: crate::models::FeedFilter,
    feed_next_href: Option<String>,
    feed_busy: bool,
    feed_gen: u64,
    feed_error: Option<String>,

    // Related tracks radio
    radio_busy: bool,
    radio_gen: u64,

    // Lyrics widget
    show_lyrics: bool,
    lyrics: Option<TrackLyrics>,
    lyrics_busy: bool,
    lyrics_gen: u64,
    lyrics_error: Option<String>,

    // Floating Miniplayer
    miniplayer_mode: bool,
    miniplayer_layout: MiniplayerLayout,
    prev_window_size: [f32; 2],

    // 3rd-party Playlist Importer
    import_open: bool,
    import_input: String,
    import_name: String,
    import_busy: bool,
    import_gen: u64,
    import_cancel: Arc<AtomicBool>,
    import_progress: Option<(usize, usize)>,
    import_error: Option<String>,

    queue: Vec<Track>,
    queue_index: Option<usize>,
    recent_history: Vec<Track>,
    progress: Arc<Mutex<PlaybackProgressStore>>,
    progress_saver: ProgressDiskSaver,
    restored_resume_secs: Option<f64>,
    active_track_meta: Option<(u64, f64)>,
    last_progress_checkpoint: Instant,
    last_checkpoint_pos_secs: f64,
    queue_drawer_open: bool,
    queue_drawer_recent_tab: bool,
    queue_page_recent_tab: bool,
    quick_audio_open: bool,
    cast_popover_open: bool,
    cast_scan_busy: bool,
    cast_scan_gen: u64,
    cast_scan_cancel: Arc<AtomicBool>,
    cast_devices: Vec<CastDevice>,
    shortcuts_open: bool,
    url_resolve_busy: bool,
    available_update: Option<UpdateInfo>,
    update_check_busy: bool,
    update_status_msg: Option<String>,
    shuffle: bool,
    repeat: RepeatMode,
    current_quality: Option<StreamQuality>,
    active_load_gen: u64,
    is_buffering: bool,
    drag_seek_secs: Option<f64>,
    muted_restore: Option<f32>,
    last_media_playing: Option<bool>,
    last_tray_state: Option<(Option<u64>, bool)>,

    // Backdrop & accent animation state
    accent_color: egui::Color32,
    dominant_tint: egui::Color32,
    bg_time: f64,
    last_frame_time: f64,

    toast: Option<Toast>,
    /// Set while the credential-store warning is active so we do not re-toast on
    /// every settings save; cleared once a save persists credentials cleanly.
    secret_store_warned: bool,
    /// True from the moment a manually entered token is applied to the
    /// client until verify succeeds (persist) or fails (revert).
    token_pending_persist: bool,
    explicit_quit: bool,
    /// macOS: `Window` menu has been merged into AppKit's main menu.
    #[cfg(target_os = "macos")]
    macos_menu_installed: bool,
}

#[derive(Clone, Copy)]
struct ReturnPage {
    tab: NavTab,
    now_playing_open: bool,
    profile_view_open: bool,
}

impl MotlyApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        egui_ctx: &egui::Context,
        window: &Window,
        window_hidden: Arc<AtomicBool>,
        wake_tray: Arc<dyn Fn() + Send + Sync>,
        sync_tray: crate::platform::TraySyncFn,
        rt: tokio::runtime::Handle,
        cfg_path: PathBuf,
        cache_dir: PathBuf,
        crash_log_path: PathBuf,
        config: AppConfig,
    ) -> Self {
        apply_theme(egui_ctx);

        let (event_tx, event_rx) = crossbeam_channel::unbounded();
        let (media_tx, media_rx) = crossbeam_channel::unbounded();
        let (tray_tx, tray_rx) = crossbeam_channel::unbounded();

        let ctx_repaint = egui_ctx.clone();
        let hidden_for_wake = window_hidden.clone();
        let wake_ui: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if !hidden_for_wake.load(Ordering::Acquire) {
                ctx_repaint.request_repaint();
            }
        });

        let hwnd_ptr: Option<*mut std::ffi::c_void> =
            window.window_handle().ok().and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(win) => Some(win.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            });
        let hwnd_isize: Option<isize> = hwnd_ptr.map(|p| p as isize);

        let eq_params = Arc::new(EqParams::default());
        if config.enable_eq {
            eq_params.set(config.eq_enabled, &config.eq_gains, config.eq_no_clip);
        } else {
            let flat = [0.0f32; 10];
            eq_params.set(false, &flat, false);
        }

        let client = SoundCloudClient::new(config.oauth_token.clone(), config.client_id.clone())
            .expect("HTTP client creation");
        if let Some(ref sid) = config.oauth_session_id {
            let host = config.oauth_api_host.clone();
            let sid_owned = sid.clone();
            rt.block_on(async {
                client.set_oauth_api_host(host).await;
                client.set_oauth_session_id(Some(sid_owned)).await;
            });
        }
        let (init_speed, init_pitch) = if config.enable_speed_pitch {
            (config.playback_speed, config.playback_pitch)
        } else {
            (1.0, 0.0)
        };
        let audio = AudioEngine::new(
            rt.clone(),
            cache_dir.clone(),
            config.volume,
            init_speed,
            init_pitch,
            config.output_device.clone(),
            eq_params,
            event_tx.clone(),
            window_hidden.clone(),
            wake_ui.clone(),
        );
        if config.enable_transitions {
            audio.set_transition_config(config.transition_mode, config.transition_secs);
        } else {
            audio.set_transition_config(TransitionMode::Off, config.transition_secs);
        }
        audio.set_normalize_volume(config.enable_normalization && config.normalize_volume);
        // Share SoundCloudClient's standalone media client (avoids duplicate TLS cert stores
        // and keeps SoundCloud Origin/Referer headers off third-party hosts).
        let mut artwork = ArtworkCache::new(rt.clone(), client.media_http_client(), window_hidden.clone());
        artwork.set_mode(config.artwork_mode);
        let media =
            MediaController::start(hwnd_ptr, media_tx, window_hidden.clone(), wake_ui.clone());
        media.set_allow_cover_url(config.artwork_mode != ArtworkMode::Off);
        let tray = TrayController::init(hwnd_isize, tray_tx, window_hidden.clone(), wake_tray);
        if let Some(ref t) = tray {
            t.set_language(config.language);
        }

        let presence = PresenceController::new(rt.clone(), &config);

        let initial_progress = if config.enable_playback_progress {
            PlaybackProgressStore::load(&cfg_path)
        } else {
            PlaybackProgressStore::default()
        };
        let (initial_queue, initial_queue_index, restored_resume_secs) =
            match initial_progress.last_session().cloned() {
                Some(sess) if config.enable_playback_progress => {
                    let resume = (sess.position_secs >= MIN_SAVE_POSITION_SECS)
                        .then_some(sess.position_secs);
                    (vec![sess.track], Some(0), resume)
                }
                _ => (Vec::new(), None, None),
            };
        let progress = Arc::new(Mutex::new(initial_progress));
        let progress_saver = ProgressDiskSaver::default();

        let headless = HeadlessController::spawn(
            rt.clone(),
            client.clone(),
            audio.clone(),
            media.clone(),
            presence.clone(),
            event_tx.clone(),
            window_hidden.clone(),
            wake_ui.clone(),
            sync_tray,
            progress.clone(),
            progress_saver.clone(),
            cfg_path.clone(),
        );
        audio.attach_headless_tx(headless.tx.clone());
        media.attach_headless_tx(headless.tx.clone());
        if let Some(ref t) = tray {
            t.attach_headless_tx(headless.tx.clone());
        }

        let output_devices = list_output_devices();
        let (cache_bytes, cache_tracks) = audio.cache_stats();
        let has_session_auth = config
            .oauth_session_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let has_saved_token = config.oauth_token.is_some() || has_session_auth;
        let frameless = cfg!(target_os = "windows") && config.frameless_titlebar;
        let initial_accent = resolve_accent(config.accent_mode, None);
        set_active_theme(config.theme_preset);
        set_backdrop_effects_enabled(config.enable_backdrop_effects);
        let imported_playlists = load_imported_playlists(&cfg_path);
        let cached_library = if has_saved_token {
            load_library_cache(&cfg_path)
        } else {
            None
        };
        let mut initial_playlists = imported_playlists.clone();
        let (initial_user, initial_likes) = match cached_library {
            Some(cached) => {
                initial_playlists.extend(cached.playlists);
                (cached.user, cached.likes_tracks)
            }
            None => (None, Vec::new()),
        };
        let recent_history = load_recent_history(&cfg_path);
        let default_recent_tab = !recent_history.is_empty();
        let cfg_path_str = cfg_path.display().to_string();
        let cache_dir_str = cache_dir.display().to_string();
        let crash_log_path_str = crash_log_path.display().to_string();

        let initial_discord_id = config.discord_client_id.clone().unwrap_or_default();

        let mut app = Self {
            rt,
            egui_ctx: egui_ctx.clone(),
            cfg_path,
            cfg_path_str,
            cache_dir_str,
            crash_log_path_str,
            config,
            client,
            audio,
            headless,
            presence,
            artwork,
            media,
            tray,
            backdrop: DynamicBackdrop::new(),
            window_hidden,
            wake_ui,
            hide_requested: false,
            frameless,
            event_tx,
            event_rx,
            media_rx,
            tray_rx,
            active_tab: if has_saved_token {
                NavTab::Likes
            } else {
                NavTab::Search
            },
            settings_tab: SettingsTab::Audio,
            return_page: None,
            ui_zoom: 1.0,
            login_browser_tab: LoginBrowserTab::default(),
            show_token_plain: false,
            now_playing_open: false,
            user: initial_user,
            token_input: String::new(),
            eq_preset_name: String::new(),
            auth_busy: false,
            auth_error: None,
            oauth_waiting_url: None,
            oauth_waiting_host: None,
            oauth_cancel: Arc::new(AtomicBool::new(false)),
            oauth_flow_gen: 0,
            auth_session_gen: 0,
            profile_load_gen: 0,
            has_session_auth,
            discord_id_input: initial_discord_id,
            loaded_script_fonts: 0,
            output_devices,
            cache_bytes,
            cache_tracks,
            search_query: String::new(),
            search_mode: SearchMode::Tracks,
            search_gen: 0,
            search_tracks_query: String::new(),
            search_users_query: String::new(),
            search_results: Vec::new(),
            search_has_more: false,
            search_users: Vec::new(),
            search_users_has_more: false,
            search_busy: false,
            search_error: None,
            profile_view_open: false,
            active_profile: None,
            profile_tab: ProfileTab::Popular,
            profile_popular: Vec::new(),
            profile_tracks: Vec::new(),
            profile_tracks_next: None,
            profile_playlists: Vec::new(),
            profile_selected_playlist: None,
            profile_likes: Vec::new(),
            profile_likes_next: None,
            profile_busy: false,
            profile_tracks_busy: false,
            profile_likes_busy: false,
            profile_follow_busy: false,
            profile_error: None,
            likes_tracks: initial_likes,
            likes_rev: 0,
            likes_filter: String::new(),
            likes_filtered_cache: None,
            likes_next_href: None,
            likes_busy: false,
            likes_error: None,
            playlists: initial_playlists,
            imported_playlists,
            selected_playlist_id: None,
            pending_play_playlist_id: None,
            playlists_busy: false,
            playlists_error: None,
            discover_kind: "trending".to_string(),
            discover_genre: "all-music".to_string(),
            discover_tracks: Vec::new(),
            discover_playlists: Vec::new(),
            selected_discover_playlist: None,
            discover_busy: false,
            discover_gen: 0,
            discover_error: None,
            feed_items: Vec::new(),
            feed_filter: crate::models::FeedFilter::All,
            feed_next_href: None,
            feed_busy: false,
            feed_gen: 0,
            feed_error: None,
            radio_busy: false,
            radio_gen: 0,
            show_lyrics: false,
            lyrics: None,
            lyrics_busy: false,
            lyrics_gen: 0,
            lyrics_error: None,
            miniplayer_mode: false,
            miniplayer_layout: MiniplayerLayout::Card,
            prev_window_size: [1180.0, 760.0],
            import_open: false,
            import_input: String::new(),
            import_name: String::new(),
            import_busy: false,
            import_gen: 0,
            import_cancel: Arc::new(AtomicBool::new(false)),
            import_progress: None,
            import_error: None,
            queue: initial_queue,
            queue_index: initial_queue_index,
            recent_history,
            progress,
            progress_saver,
            restored_resume_secs,
            active_track_meta: None,
            last_progress_checkpoint: Instant::now(),
            last_checkpoint_pos_secs: 0.0,
            queue_drawer_open: false,
            queue_drawer_recent_tab: default_recent_tab,
            queue_page_recent_tab: default_recent_tab,
            quick_audio_open: false,
            cast_popover_open: false,
            cast_scan_busy: false,
            cast_scan_gen: 0,
            cast_scan_cancel: Arc::new(AtomicBool::new(false)),
            cast_devices: Vec::new(),
            shortcuts_open: false,
            url_resolve_busy: false,
            available_update: None,
            update_check_busy: false,
            update_status_msg: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            current_quality: None,
            active_load_gen: 0,
            is_buffering: false,
            drag_seek_secs: None,
            muted_restore: None,
            last_media_playing: None,
            last_tray_state: None,
            accent_color: initial_accent,
            dominant_tint: initial_accent,
            bg_time: 0.0,
            last_frame_time: 0.0,
            toast: None,
            secret_store_warned: false,
            token_pending_persist: false,
            explicit_quit: false,
            #[cfg(target_os = "macos")]
            macos_menu_installed: false,
        };

        let demo_mode = cfg!(feature = "demo-capture") && std::env::var_os("MOTLY_DEMO_VIEW").is_some();
        app.scan_loaded_scripts();
        if has_saved_token && !demo_mode {
            app.trigger_verify_auth();
        }
        if app.active_tab == NavTab::Discover && !demo_mode {
            app.trigger_discover();
        }

        #[allow(unused_mut)]
        let mut is_demo = false;
        #[cfg(feature = "demo-capture")]
        if let Some(d) = demo::build_demo(egui_ctx, &mut app.artwork) {
            is_demo = true;
            app.frameless = true;
            app.user = Some(d.user);
            app.likes_tracks = d.tracks.clone();
            app.playlists = d.playlists;
            app.discover_tracks = d.discover_tracks;
            app.discover_playlists = d.discover_playlists;
            app.discover_busy = false;
            app.playlists_busy = false;
            app.recent_history = d.tracks.clone();
            if let Some(prof) = d.profile {
                app.profile_view_open = true;
                app.active_profile = Some(prof);
                app.profile_popular = d.profile_popular.clone();
                app.profile_tracks = d.profile_popular;
                app.profile_playlists = d.profile_playlists;
            }
            app.queue = d.tracks;
            let q_idx = d.queue_index.min(app.queue.len().saturating_sub(1));
            app.queue_index = Some(q_idx);
            app.restored_resume_secs = None;
            app.active_tab = d.active_tab;
            app.settings_tab = d.settings_tab;
            app.now_playing_open = d.now_playing_open;
            app.show_lyrics = d.show_lyrics;
            app.lyrics = d.lyrics;
            app.import_open = d.import_open;
            app.import_name = d.import_name;
            app.import_input = d.import_input;
            app.quick_audio_open = d.quick_audio_open;
            app.queue_drawer_open = d.queue_drawer_open;
            app.queue_drawer_recent_tab = d.queue_drawer_recent_tab;
            app.shortcuts_open = d.shortcuts_open;
            app.current_quality = Some(d.quality);
            app.config.eq_enabled = d.eq_enabled;
            app.config.eq_gains = d.eq_gains;
            app.config.transition_mode = d.transition_mode;
            app.config.normalize_volume = d.normalize_volume;
            app.config.theme_preset = d.theme_preset;
            app.config.backdrop_style = d.backdrop_style;
            app.config.accent_mode = d.accent_mode;
            app.config.language = d.language;
            app.output_devices = d.output_devices;
            app.cache_bytes = d.cache_bytes;
            app.cache_tracks = d.cache_tracks;
            let cur_art_url = app.queue[q_idx].artwork_url.as_deref();
            let pal = app
                .artwork
                .palette_for(cur_art_url)
                .unwrap_or_else(crate::artwork::ArtworkPalette::idle);
            app.backdrop.snap_to(pal);
            app.dominant_tint = pal.dominant;
            app.accent_color = resolve_accent(
                app.config.accent_mode,
                app.artwork.accent_for(cur_art_url),
            );
            set_active_theme(app.config.theme_preset);
        }

        if app.config.check_updates_on_startup && !is_demo {
            app.trigger_update_check(false);
        }

        app
    }

    fn wake_ui_closure(&self) -> Arc<dyn Fn() + Send + Sync> {
        let ctx = self.egui_ctx.clone();
        let hidden = self.window_hidden.clone();
        Arc::new(move || {
            if !hidden.load(Ordering::Acquire) {
                ctx.request_repaint();
            }
        })
    }

    fn sync_headless(&self) {
        let transitions_enabled = self.config.enable_transitions
            && self.config.transition_mode != TransitionMode::Off;
        self.headless.sync_from_ui(
            &self.queue,
            self.queue_index,
            self.repeat,
            self.config.prefer_hq,
            self.config.audio_cache_limit_mb,
            transitions_enabled,
            self.active_load_gen,
            self.is_buffering,
            self.current_quality == Some(StreamQuality::Preview),
            self.config.artwork_mode == ArtworkMode::Off,
            self.config.enable_playback_progress,
        );
        let hint = if transitions_enabled {
            compute_next_track_hint(
                &self.queue,
                self.queue_index,
                self.repeat,
                self.config.prefer_hq,
                self.config.audio_cache_limit_mb,
                &self.client,
            )
        } else {
            None
        };
        self.audio.set_next_track_hint(hint);
    }

    fn sync_presence(&self) {
        let snap = self.audio.snapshot();
        let track = if snap.has_track {
            self.current_track().cloned()
        } else {
            None
        };
        self.sync_presence_explicit(
            track.as_ref(),
            snap.is_playing,
            snap.position_secs,
            self.current_quality == Some(StreamQuality::Preview),
        );
    }

    fn sync_presence_explicit(
        &self,
        track: Option<&Track>,
        is_playing: bool,
        position_secs: f64,
        is_preview: bool,
    ) {
        self.presence.update_playback(
            track,
            is_playing,
            position_secs,
            is_preview,
            self.config.artwork_mode == ArtworkMode::Off,
        );
    }

    fn clear_search_state(&mut self) {
        self.search_gen = self.search_gen.wrapping_add(1);
        self.search_busy = false;
        self.search_error = None;
        self.search_has_more = false;
        self.search_users_has_more = false;
        self.search_tracks_query.clear();
        self.search_tracks_query.shrink_to_fit();
        self.search_users_query.clear();
        self.search_users_query.shrink_to_fit();
        self.search_results.clear();
        self.search_results.shrink_to_fit();
        self.search_users.clear();
        self.search_users.shrink_to_fit();
    }

    fn clear_profile_state(&mut self) {
        self.profile_load_gen = self.profile_load_gen.wrapping_add(1);
        self.profile_busy = false;
        self.profile_tracks_busy = false;
        self.profile_likes_busy = false;
        self.profile_follow_busy = false;
        self.profile_error = None;
        self.active_profile = None;
        self.profile_selected_playlist = None;
        self.profile_tracks_next = None;
        self.profile_likes_next = None;
        self.profile_popular.clear();
        self.profile_popular.shrink_to_fit();
        self.profile_tracks.clear();
        self.profile_tracks.shrink_to_fit();
        self.profile_playlists.clear();
        self.profile_playlists.shrink_to_fit();
        self.profile_likes.clear();
        self.profile_likes.shrink_to_fit();
    }

    fn release_idle_ui_resources(&mut self, ctx: &egui::Context) {
        self.sync_headless();
        self.quick_audio_open = false;
        self.queue_drawer_open = false;
        self.close_cast_popover();
        self.shortcuts_open = false;
        self.update_status_msg = None;
        self.toast = None;
        self.likes_filtered_cache = None;
        self.artwork.release_gpu_textures();
        self.backdrop.release_texture();
        icons::clear_icon_cache(ctx);
        ctx.clear_animations();
        reset_heavy_script_fonts(ctx, &mut self.loaded_script_fonts);
        if !self.profile_view_open {
            self.clear_profile_state();
        }
        if !self.show_lyrics {
            self.lyrics = None;
            self.lyrics_error = None;
        }
        if self.active_tab != NavTab::Search {
            self.clear_search_state();
        }
        if self.active_tab != NavTab::Discover {
            self.discover_gen = self.discover_gen.wrapping_add(1);
            self.discover_busy = false;
            self.discover_error = None;
            self.discover_tracks.clear();
            self.discover_tracks.shrink_to_fit();
            self.discover_playlists.clear();
            self.discover_playlists.shrink_to_fit();
            self.selected_discover_playlist = None;
        }
        // Always release Following Feed buffer on tray/minimize idle (zero background RAM).
        self.clear_feed_state();
        for pl in &mut self.playlists {
            if Some(pl.id) != self.selected_playlist_id
                && !self.imported_playlists.iter().any(|ip| ip.id == pl.id)
                && !pl.tracks.is_empty()
            {
                pl.tracks.clear();
                pl.tracks.shrink_to_fit();
            }
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context, kind: ToastKind, msg: impl Into<String>) {
        self.toast = Some(Toast {
            message: msg.into(),
            kind,
            created_at: ctx.input(|i| i.time),
        });
    }

    fn save_config(&mut self) {
        let ctx = self.egui_ctx.clone();
        let signed_in = self.config.oauth_token.is_some() || self.config.oauth_session_id.is_some();
        match self.config.save_to(&self.cfg_path) {
            Ok(None) => {
                // Clean save: credentials persisted, clear any prior warning state.
                self.secret_store_warned = false;
            }
            Ok(Some(_warning)) => {
                // Config file was written; only credentials could not be protected
                // (no Secret Service). Warn once, not on every subsequent save.
                if signed_in && !self.secret_store_warned {
                    self.secret_store_warned = true;
                    let s = tr(self.config.language);
                    self.show_toast(&ctx, ToastKind::Error, s.toast_secrets_unavailable);
                }
            }
            Err(err) => {
                let msg = format!("{} ({err})", tr(self.config.language).toast_config_save_failed);
                self.show_toast(&ctx, ToastKind::Error, msg);
            }
        }
    }

    fn current_track(&self) -> Option<&Track> {
        self.queue_index.and_then(|idx| self.queue.get(idx))
    }

    fn current_play_track_request(&self) -> Option<PlayTrackRequest> {
        self.current_track().map(|track| PlayTrackRequest {
            track_id: track.id,
            duration_hint_ms: track.duration_ms,
            prefer_hq: self.config.prefer_hq,
            cache_limit_mb: self.config.audio_cache_limit_mb,
            title: track.title.clone(),
            artist: track.artist.clone(),
            artwork_url: track.artwork_url.clone(),
            start_offset_secs: 0.0,
        })
    }

    fn start_cast_scan(&mut self) {
        if !self.config.enable_wifi_cast {
            return;
        }
        self.cast_scan_cancel.store(true, Ordering::Release);
        self.cast_scan_gen = self.cast_scan_gen.wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cast_scan_cancel = cancel.clone();
        self.cast_scan_busy = true;
        CastManager::discover_devices(
            &self.rt,
            cancel,
            self.cast_scan_gen,
            self.event_tx.clone(),
            self.wake_ui.clone(),
        );
    }

    fn cancel_cast_scan(&mut self) {
        self.cast_scan_cancel.store(true, Ordering::Release);
        self.cast_scan_busy = false;
    }

    fn close_cast_popover(&mut self) {
        self.cast_popover_open = false;
        self.cancel_cast_scan();
        if !self.audio.is_casting() {
            self.cast_devices.clear();
            self.cast_devices.shrink_to_fit();
        }
    }

    fn seek_to(&mut self, secs: f64, is_playing: bool) {
        let clamped = secs.max(0.0);
        let snap = self.audio.snapshot();
        if !snap.has_track && self.restored_resume_secs.is_some() {
            if let Some(track) = self.current_track().cloned() {
                let dur = track.duration_ms as f64 / 1000.0;
                let target = if dur > 0.0 { clamped.min(dur) } else { clamped };
                self.restored_resume_secs = (target >= MIN_SAVE_POSITION_SECS).then_some(target);
                self.persist_track_progress(
                    Some(track),
                    target,
                    dur,
                    false,
                    true,
                    false,
                );
            }
            return;
        }
        self.audio.seek_async(self.client.clone(), clamped);
        self.media.set_playback(is_playing, clamped);
        let track = self.current_track().cloned();
        let is_preview = self.current_quality == Some(StreamQuality::Preview);
        self.sync_presence_explicit(track.as_ref(), is_playing, clamped, is_preview);
        self.last_checkpoint_pos_secs = clamped;
        self.persist_current_progress(clamped, snap.duration_secs, false, true, false);
    }

    fn persist_track_progress(
        &mut self,
        track_opt: Option<Track>,
        pos_secs: f64,
        dur_secs: f64,
        mark_done: bool,
        explicit_reset_if_zero: bool,
        durable_fsync: bool,
    ) {
        if !self.config.enable_playback_progress {
            return;
        }
        let is_preview = self.current_quality == Some(StreamQuality::Preview);
        let Some((track_id, effective_dur, session_track)) = track_opt
            .map(|t| {
                let d = if dur_secs > 1.0 {
                    dur_secs
                } else {
                    t.duration_ms as f64 / 1000.0
                };
                (t.id, d, Some(t))
            })
            .or_else(|| {
                self.active_track_meta
                    .map(|(id, d)| (id, if dur_secs > 1.0 { dur_secs } else { d }, None))
            })
        else {
            return;
        };

        let bytes_to_save = {
            let mut store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            let changed = if mark_done {
                store.mark_completed(track_id, effective_dur)
            } else if explicit_reset_if_zero && pos_secs < MIN_SAVE_POSITION_SECS {
                store.reset_position(track_id)
            } else {
                store.record_position(track_id, pos_secs, effective_dur, is_preview)
            };
            if let Some(tr) = session_track {
                store.set_last_session(Some(tr), if mark_done { 0.0 } else { pos_secs });
            }
            if changed || mark_done || durable_fsync {
                store.serialize_bytes().ok()
            } else {
                None
            }
        };
        if let Some(bytes) = bytes_to_save {
            self.progress_saver
                .schedule(&self.rt, self.cfg_path.clone(), bytes, durable_fsync);
        }
    }

    fn persist_current_progress(
        &mut self,
        pos_secs: f64,
        dur_secs: f64,
        mark_done: bool,
        explicit_reset_if_zero: bool,
        durable_fsync: bool,
    ) {
        let track = self.current_track().cloned();
        self.persist_track_progress(
            track,
            pos_secs,
            dur_secs,
            mark_done,
            explicit_reset_if_zero,
            durable_fsync,
        );
    }

    fn flush_progress_sync_on_exit(&mut self) {
        if !self.config.enable_playback_progress {
            return;
        }
        let snap = self.audio.snapshot();
        let is_preview = self.current_quality == Some(StreamQuality::Preview);
        let cur_track = self.current_track().cloned();
        let pos_secs = if snap.has_track {
            snap.position_secs
        } else {
            self.restored_resume_secs.unwrap_or(0.0)
        };
        let mut store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        if snap.has_track {
            if let Some((tid, hint_dur)) = self.active_track_meta.or_else(|| {
                cur_track
                    .as_ref()
                    .map(|t| (t.id, t.duration_ms as f64 / 1000.0))
            }) {
                let dur = if snap.duration_secs > 1.0 {
                    snap.duration_secs
                } else {
                    hint_dur
                };
                store.record_position(tid, snap.position_secs, dur, is_preview);
            }
        }
        if let Some(tr) = cur_track {
            store.set_last_session(Some(tr), pos_secs);
        }
        let _ = store.save_sync(&self.cfg_path);
    }

    fn apply_feature_flags(&mut self, ctx: &egui::Context, trim_os_memory: bool) {
        set_backdrop_effects_enabled(self.config.enable_backdrop_effects);
        if !self.config.enable_backdrop_effects {
            self.backdrop.release_texture();
        }

        self.artwork.set_mode(self.config.artwork_mode);
        self.media
            .set_allow_cover_url(self.config.artwork_mode != ArtworkMode::Off);
        if self.config.artwork_mode == ArtworkMode::Off {
            if let Some(track) = self.current_track().cloned() {
                let snap = self.audio.snapshot();
                self.media
                    .set_metadata(&track.title, &track.artist, snap.duration_secs, None);
                if snap.has_track {
                    self.media.set_playback(snap.is_playing, snap.position_secs);
                }
            }
        } else {
            if let Some(url) = self
                .current_track()
                .and_then(|t| t.artwork_url.as_deref())
                .map(str::to_string)
            {
                self.artwork.get_or_request_active_thumb(ctx, &url);
                self.artwork.get_or_request_hero(ctx, &url);
            }
        }

        if !self.config.enable_cjk_fonts {
            let req = self.config.language.required_script_mask();
            if req == 0 {
                reset_heavy_script_fonts(ctx, &mut self.loaded_script_fonts);
            } else {
                sync_script_fonts(
                    ctx,
                    &mut self.loaded_script_fonts,
                    req,
                    self.config.language.prefers_chinese_font(),
                );
            }
        } else {
            self.scan_loaded_scripts();
        }

        if !self.config.enable_discover {
            self.discover_gen = self.discover_gen.wrapping_add(1);
            self.discover_busy = false;
            self.discover_error = None;
            self.discover_tracks.clear();
            self.discover_tracks.shrink_to_fit();
            self.discover_playlists.clear();
            self.discover_playlists.shrink_to_fit();
            self.selected_discover_playlist = None;
            if self.active_tab == NavTab::Discover {
                self.active_tab = if self.user.is_some() {
                    NavTab::Likes
                } else {
                    NavTab::Search
                };
            }
        }

        if !self.config.enable_following_feed {
            self.clear_feed_state();
            if self.active_tab == NavTab::Following {
                self.active_tab = if self.user.is_some() {
                    NavTab::Likes
                } else {
                    NavTab::Search
                };
            }
        }

        if !self.config.enable_radio {
            self.radio_gen = self.radio_gen.wrapping_add(1);
            self.radio_busy = false;
        }

        if !self.config.enable_playback_progress {
            self.progress
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            self.restored_resume_secs = None;
        } else {
            let mut store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            if store.is_empty() && store.last_session().is_none() {
                *store = PlaybackProgressStore::load(&self.cfg_path);
            }
        }

        if !self.config.enable_lyrics {
            self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
            self.lyrics_busy = false;
            self.lyrics_error = None;
            self.lyrics = None;
            self.show_lyrics = false;
        }

        if self.config.enable_eq {
            self.audio.set_eq(
                self.config.eq_enabled,
                &self.config.eq_gains,
                self.config.eq_no_clip,
            );
        } else {
            let flat = [0.0f32; 10];
            self.audio.set_eq(false, &flat, false);
            if self.active_tab == NavTab::Settings && self.settings_tab == SettingsTab::Equalizer {
                self.settings_tab = SettingsTab::Audio;
            }
        }

        if self.config.enable_speed_pitch {
            self.audio.set_speed(self.config.playback_speed);
            self.audio.set_pitch_semitones(self.config.playback_pitch);
        } else {
            self.audio.set_speed(1.0);
            self.audio.set_pitch_semitones(0.0);
        }

        if self.config.enable_transitions {
            self.audio
                .set_transition_config(self.config.transition_mode, self.config.transition_secs);
        } else {
            self.audio
                .set_transition_config(TransitionMode::Off, self.config.transition_secs);
        }

        self.audio
            .set_normalize_volume(self.config.enable_normalization && self.config.normalize_volume);

        if !self.config.enable_miniplayer && self.miniplayer_mode {
            self.toggle_miniplayer(ctx);
        }

        if !self.config.enable_playlist_import {
            self.import_cancel.store(true, Ordering::Release);
            self.import_gen = self.import_gen.wrapping_add(1);
            self.import_open = false;
            self.import_busy = false;
            self.import_progress = None;
            self.import_error = None;
            self.import_input.clear();
            self.import_input.shrink_to_fit();
            self.import_name.clear();
            self.import_name.shrink_to_fit();
        }

        if !self.config.enable_wifi_cast {
            if self.audio.is_casting() {
                self.audio.disconnect_cast(None, None);
            }
            self.close_cast_popover();
            self.cast_devices.clear();
            self.cast_devices.shrink_to_fit();
        }

        self.presence.sync_config(&self.config);
        self.sync_headless();

        if trim_os_memory {
            icons::clear_icon_cache(ctx);
            crate::platform::trim_process_memory();
        }
    }

    fn compute_needed_script_mask(&self) -> u8 {
        let mut mask = self.config.language.required_script_mask();
        if !self.config.enable_cjk_fonts {
            return mask;
        }
        for t in self
            .queue
            .iter()
            .chain(self.recent_history.iter())
            .chain(self.likes_tracks.iter())
            .chain(self.discover_tracks.iter())
            .chain(self.feed_items.iter().map(|it| &it.track))
            .chain(self.search_results.iter())
        {
            mask |= detect_script_mask(&t.title) | detect_script_mask(&t.artist);
        }
        for pl in &self.playlists {
            mask |= detect_script_mask(&pl.title) | detect_script_mask(&pl.creator);
        }
        if let Some(ref lyr) = self.lyrics {
            for line in &lyr.synced {
                mask |= detect_script_mask(&line.text);
            }
            if let Some(ref plain) = lyr.plain {
                mask |= detect_script_mask(plain);
            }
        }
        mask
    }

    fn sync_language_fonts(&mut self, ctx: &egui::Context) {
        let target = self.compute_needed_script_mask();
        sync_script_fonts(
            ctx,
            &mut self.loaded_script_fonts,
            target,
            self.config.language.prefers_chinese_font(),
        );
        ctx.clear_animations();
        crate::platform::trim_process_memory();
    }

    fn scan_loaded_scripts(&mut self) {
        let ui_req = self.config.language.required_script_mask();
        let prefer_cn = self.config.language.prefers_chinese_font();
        if !self.config.enable_cjk_fonts {
            if ui_req != 0 {
                ensure_script_fonts(&self.egui_ctx, &mut self.loaded_script_fonts, ui_req, prefer_cn);
            }
            return;
        }
        if self.loaded_script_fonts == crate::ui::theme::ALL_SCRIPT_MASKS {
            return;
        }
        let mask = self.compute_needed_script_mask();
        ensure_script_fonts(&self.egui_ctx, &mut self.loaded_script_fonts, mask, prefer_cn);
    }

    fn scan_tracks_scripts(&mut self, tracks: &[Track]) {
        if !self.config.enable_cjk_fonts {
            return;
        }
        let mut mask = 0u8;
        for t in tracks {
            mask |= detect_script_mask(&t.title) | detect_script_mask(&t.artist);
        }
        ensure_script_fonts(
            &self.egui_ctx,
            &mut self.loaded_script_fonts,
            mask,
            self.config.language.prefers_chinese_font(),
        );
    }

    fn scan_playlists_scripts(&mut self, pls: &[Playlist]) {
        if !self.config.enable_cjk_fonts {
            return;
        }
        let mut mask = 0u8;
        for pl in pls {
            mask |= detect_script_mask(&pl.title) | detect_script_mask(&pl.creator);
            for t in &pl.tracks {
                mask |= detect_script_mask(&t.title) | detect_script_mask(&t.artist);
            }
        }
        ensure_script_fonts(
            &self.egui_ctx,
            &mut self.loaded_script_fonts,
            mask,
            self.config.language.prefers_chinese_font(),
        );
    }

    fn scan_lyrics_scripts(&mut self, lyr: &TrackLyrics) {
        if !self.config.enable_cjk_fonts {
            return;
        }
        let mut mask = 0u8;
        for line in &lyr.synced {
            mask |= detect_script_mask(&line.text);
        }
        if let Some(ref plain) = lyr.plain {
            mask |= detect_script_mask(plain);
        }
        ensure_script_fonts(
            &self.egui_ctx,
            &mut self.loaded_script_fonts,
            mask,
            self.config.language.prefers_chinese_font(),
        );
    }

    fn trigger_verify_auth(&mut self) {
        if self.auth_busy {
            return;
        }
        self.auth_busy = true;
        self.auth_error = None;
        let auth_gen = self.auth_session_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.verify_token_and_fetch_me().await {
                Ok(user) => {
                    let cid = client.current_client_id().await;
                    let _ = tx.send(AppEvent::AuthVerified {
                        auth_gen,
                        user,
                        client_id: cid,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::AuthFailed { auth_gen, error });
                }
            }
            wake();
        });
    }

    fn start_browser_oauth(&mut self, ctx: &egui::Context) {
        self.oauth_cancel.store(true, Ordering::Release);
        let cancel = Arc::new(AtomicBool::new(false));
        self.oauth_cancel = cancel.clone();
        self.oauth_flow_gen += 1;
        let flow_gen = self.oauth_flow_gen;
        let auth_gen = self.auth_session_gen;

        self.auth_busy = true;
        self.auth_error = None;
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;

        let http = self.client.http_client();
        let custom_host = self.config.custom_oauth_api_host.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            run_browser_oauth_flow(http, custom_host, cancel, flow_gen, auth_gen, tx, wake).await;
        });
        let s = tr(self.config.language);
        let msg = if self.config.custom_oauth_api_host.is_some() {
            s.toast_opening_custom_browser
        } else {
            s.toast_opening_browser
        };
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn cancel_browser_oauth(&mut self, ctx: &egui::Context) {
        self.oauth_cancel.store(true, Ordering::Release);
        self.oauth_flow_gen += 1;
        self.auth_busy = false;
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        let msg = tr(self.config.language).toast_oauth_cancelled;
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn import_browser_cookie(&mut self) {
        // Firefox cookie DB scan is blocking I/O; never stall the UI
        // thread with it.
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn_blocking(move || {
            let tok = import_firefox_oauth_token();
            let _ = tx.send(AppEvent::CookieImported(tok));
            wake();
        });
    }

    fn sign_in_with_token(&mut self, raw: &str) {
        let s = tr(self.config.language);
        let Some(token) = extract_smart_token(raw).or_else(|| normalize_oauth_token(raw)) else {
            self.auth_error = Some(s.err_invalid_token.to_string());
            return;
        };
        self.oauth_cancel.store(true, Ordering::Release);
        self.auth_session_gen = self.auth_session_gen.wrapping_add(1);
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        self.config.oauth_token = Some(token.clone());
        self.config.oauth_session_id = None;
        self.config.oauth_api_host = None;
        self.has_session_auth = false;
        // Do NOT persist yet: an unverified token on disk would dead-loop
        // auto-login on next start. AuthVerified persists, AuthFailed
        // reverts.
        self.token_pending_persist = true;
        let client = self.client.clone();
        self.rt.block_on(async {
            client.set_oauth_session_id(None).await;
            client.set_oauth_api_host(None).await;
            client.set_oauth_token(Some(token)).await;
        });
        self.token_input.clear();
        self.trigger_verify_auth();
    }

    /// Clears dead/revoked saved credentials and cached account library after a
    /// definitive HTTP 401 Unauthorized response so startup does not dead-loop
    /// 401 errors forever while pretending the user is still signed in.
    fn clear_expired_auth_session(&mut self) {
        self.oauth_cancel.store(true, Ordering::Release);
        self.oauth_flow_gen = self.oauth_flow_gen.wrapping_add(1);
        self.auth_session_gen = self.auth_session_gen.wrapping_add(1);
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        self.auth_busy = false;
        self.user = None;
        self.show_token_plain = false;
        self.config.oauth_token = None;
        self.config.oauth_session_id = None;
        self.config.oauth_api_host = None;
        self.has_session_auth = false;
        self.token_pending_persist = false;
        crate::platform::secrets::delete_secret("oauth_token");
        crate::platform::secrets::delete_secret("oauth_session_id");
        clear_library_cache(&self.cfg_path);
        self.save_config();
        let _ = std::fs::remove_file(self.cfg_path.with_extension("json.bak"));
        self.likes_tracks.clear();
        self.likes_tracks.shrink_to_fit();
        self.likes_rev = self.likes_rev.wrapping_add(1);
        self.likes_filtered_cache = None;
        self.likes_next_href = None;
        self.likes_busy = false;
        self.clear_feed_state();
        self.playlists_busy = false;
        self.playlists = self.imported_playlists.clone();
        if self
            .selected_playlist_id
            .is_some_and(|id| !self.playlists.iter().any(|p| p.id == id))
        {
            self.selected_playlist_id = None;
        }
        let client = self.client.clone();
        self.rt.block_on(async {
            client.set_oauth_token(None).await;
            client.set_oauth_session_id(None).await;
            client.set_oauth_api_host(None).await;
        });
    }

    fn logout(&mut self, ctx: &egui::Context) {
        self.oauth_cancel.store(true, Ordering::Release);
        self.oauth_flow_gen = self.oauth_flow_gen.wrapping_add(1);
        self.auth_session_gen = self.auth_session_gen.wrapping_add(1);
        self.oauth_waiting_url = None;
        self.oauth_waiting_host = None;
        self.auth_busy = false;
        self.user = None;
        self.show_token_plain = false;
        let prev_sid = self.config.oauth_session_id.take();
        let prev_host = self.config.oauth_api_host.take();
        self.config.oauth_token = None;
        self.has_session_auth = false;
        self.token_pending_persist = false;
        crate::platform::secrets::delete_secret("oauth_token");
        crate::platform::secrets::delete_secret("oauth_session_id");
        clear_library_cache(&self.cfg_path);
        self.save_config();
        let _ = std::fs::remove_file(self.cfg_path.with_extension("json.bak"));
        self.token_input.clear();
        self.token_input.shrink_to_fit();
        self.likes_tracks.clear();
        self.likes_tracks.shrink_to_fit();
        self.likes_filter.clear();
        self.likes_filter.shrink_to_fit();
        self.likes_rev = self.likes_rev.wrapping_add(1);
        self.likes_filtered_cache = None;
        self.likes_next_href = None;
        self.likes_busy = false;
        self.clear_feed_state();
        self.playlists_busy = false;
        self.import_cancel.store(true, Ordering::Release);
        self.import_gen = self.import_gen.wrapping_add(1);
        self.import_open = false;
        self.import_busy = false;
        self.import_progress = None;
        self.import_error = None;
        self.import_input.clear();
        self.import_input.shrink_to_fit();
        self.import_name.clear();
        self.import_name.shrink_to_fit();
        self.profile_view_open = false;
        self.clear_profile_state();
        self.playlists = self.imported_playlists.clone();
        if self
            .selected_playlist_id
            .is_some_and(|id| !self.playlists.iter().any(|p| p.id == id))
        {
            self.selected_playlist_id = None;
        }
        self.pending_play_playlist_id = None;
        self.auth_error = None;
        let client = self.client.clone();
        self.rt.block_on(async {
            client.set_oauth_token(None).await;
            client.set_oauth_session_id(None).await;
            client.set_oauth_api_host(None).await;
        });
        if let Some(sid) = prev_sid {
            let http = self.client.http_client();
            self.rt.spawn(async move {
                SoundCloudClient::logout_remote_session(http, sid, prev_host).await;
            });
        }
        let msg = tr(self.config.language).toast_signed_out;
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn trigger_search(&mut self, query: String, append: bool) {
        let trimmed = query.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if append && self.search_busy {
            return;
        }
        if !append && is_soundcloud_url(&trimmed) {
            let ctx = self.egui_ctx.clone();
            self.resolve_and_open_url(&ctx, trimmed);
            return;
        }
        self.active_tab = NavTab::Search;
        self.profile_view_open = false;
        self.now_playing_open = false;

        let mode = self.search_mode;
        let active_query = if append {
            let committed = match mode {
                SearchMode::Tracks => &self.search_tracks_query,
                SearchMode::Users => &self.search_users_query,
            };
            if committed.trim().is_empty() {
                trimmed
            } else {
                committed.trim().to_string()
            }
        } else {
            // Invalidate any stale results on the other tab (or on query change) and trim RAM
            // so switching between Tracks and Artists always syncs to the latest query.
            if self.search_tracks_query != trimmed || mode == SearchMode::Tracks {
                self.search_results.clear();
                self.search_results.shrink_to_fit();
                self.search_has_more = false;
                self.search_tracks_query.clear();
            }
            if self.search_users_query != trimmed || mode == SearchMode::Users {
                self.search_users.clear();
                self.search_users.shrink_to_fit();
                self.search_users_has_more = false;
                self.search_users_query.clear();
            }
            trimmed
        };

        self.search_gen = self.search_gen.wrapping_add(1);
        let gen = self.search_gen;
        self.search_busy = true;
        self.search_error = None;
        let offset = match mode {
            SearchMode::Tracks => {
                if append {
                    self.search_results.len()
                } else {
                    0
                }
            }
            SearchMode::Users => {
                if append {
                    self.search_users.len()
                } else {
                    0
                }
            }
        };
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match mode {
                SearchMode::Tracks => {
                    match client
                        .search_tracks(&active_query, SEARCH_PAGE_SIZE, offset)
                        .await
                    {
                        Ok((tracks, has_more)) => {
                            let _ = tx.send(AppEvent::SearchResults {
                                gen,
                                query: active_query,
                                tracks,
                                has_more,
                                append,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::SearchFailed { gen, error: e });
                        }
                    }
                }
                SearchMode::Users => {
                    match client
                        .search_users(&active_query, SEARCH_PAGE_SIZE, offset)
                        .await
                    {
                        Ok((users, has_more)) => {
                            let _ = tx.send(AppEvent::UserSearchResults {
                                gen,
                                query: active_query,
                                users,
                                has_more,
                                append,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::UserSearchFailed { gen, error: e });
                        }
                    }
                }
            }
            wake();
        });
    }

    fn open_profile(&mut self, user_id: u64, force_refresh: bool) {
        if user_id == 0 {
            return;
        }
        self.now_playing_open = false;
        self.profile_view_open = true;
        self.profile_selected_playlist = None;
        if !force_refresh
            && self
                .active_profile
                .as_ref()
                .is_some_and(|p| p.id == user_id)
        {
            return;
        }
        let switching = self.active_profile.as_ref().is_none_or(|p| p.id != user_id);
        if switching {
            self.active_profile = None;
            self.profile_tab = ProfileTab::Popular;
            self.profile_popular.clear();
            self.profile_popular.shrink_to_fit();
            self.profile_tracks.clear();
            self.profile_tracks.shrink_to_fit();
            self.profile_tracks_next = None;
            self.profile_playlists.clear();
            self.profile_playlists.shrink_to_fit();
            self.profile_likes.clear();
            self.profile_likes.shrink_to_fit();
            self.profile_likes_next = None;
        }
        self.profile_busy = true;
        self.profile_tracks_busy = false;
        self.profile_likes_busy = false;
        self.profile_error = None;
        self.profile_load_gen += 1;
        let gen = self.profile_load_gen;

        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let (prof_res, top_res, tracks_res, pls_res) = tokio::join!(
                client.fetch_user_profile(user_id),
                client.fetch_user_top_tracks(user_id),
                client.fetch_user_tracks(user_id, None),
                client.fetch_user_playlists(user_id),
            );
            match prof_res {
                Ok(profile) => {
                    let popular = top_res.unwrap_or_default();
                    let (tracks, tracks_next) = tracks_res.unwrap_or_default();
                    let playlists = pls_res.unwrap_or_default();
                    let _ = tx.send(AppEvent::ProfileLoaded {
                        gen,
                        profile: Box::new(profile),
                        popular,
                        tracks,
                        tracks_next,
                        playlists,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::ProfileFailed {
                        gen,
                        error,
                    });
                }
            }
            wake();
        });
    }

    fn load_more_profile_tracks(&mut self) {
        let Some(uid) = self.active_profile.as_ref().map(|p| p.id) else {
            return;
        };
        if self.profile_tracks_busy {
            return;
        }
        let Some(next) = self.profile_tracks_next.clone() else {
            return;
        };
        self.profile_tracks_busy = true;
        let gen = self.profile_load_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_user_tracks(uid, Some(&next)).await {
                Ok((tracks, next_href)) => {
                    let _ = tx.send(AppEvent::ProfileTracksPage {
                        gen,
                        tracks,
                        next_href,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::ProfileTracksFailed {
                        gen,
                        error,
                    });
                }
            }
            wake();
        });
    }

    fn load_profile_likes(&mut self, append: bool) {
        let Some(uid) = self.active_profile.as_ref().map(|p| p.id) else {
            return;
        };
        if self.profile_likes_busy {
            return;
        }
        let next = if append {
            let Some(n) = self.profile_likes_next.clone() else {
                return;
            };
            Some(n)
        } else {
            None
        };
        self.profile_likes_busy = true;
        let gen = self.profile_load_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_user_likes(uid, next.as_deref()).await {
                Ok((tracks, next_href)) => {
                    let _ = tx.send(AppEvent::ProfileLikesPage {
                        gen,
                        user_id: uid,
                        tracks,
                        next_href,
                        append,
                    });
                }
                Err(_) => {
                    let _ = tx.send(AppEvent::ProfileLikesPage {
                        gen,
                        user_id: uid,
                        tracks: Vec::new(),
                        next_href: None,
                        append,
                    });
                }
            }
            wake();
        });
    }

    fn enter_settings(&mut self, tab: SettingsTab) {
        if self.active_tab != NavTab::Settings {
            self.return_page = Some(ReturnPage {
                tab: self.active_tab,
                now_playing_open: self.now_playing_open,
                profile_view_open: self.profile_view_open,
            });
        }
        self.now_playing_open = false;
        self.profile_view_open = false;
        self.active_tab = NavTab::Settings;
        self.settings_tab = tab;
    }

    fn toggle_settings(&mut self, tab: SettingsTab) {
        if !self.now_playing_open
            && !self.profile_view_open
            && self.active_tab == NavTab::Settings
            && (self.settings_tab == tab
                || (tab == SettingsTab::Equalizer && self.settings_tab == SettingsTab::Audio))
        {
            if let Some(page) = self.return_page.take() {
                self.active_tab = page.tab;
                self.now_playing_open = page.now_playing_open;
                self.profile_view_open = page.profile_view_open;
                return;
            }
        }
        self.enter_settings(tab);
    }

    fn toggle_follow_profile(&mut self, ctx: &egui::Context, target_id: u64, follow: bool) {
        let Some(my_id) = self.user.as_ref().map(|u| u.id) else {
            self.enter_settings(SettingsTab::Account);
            let msg = tr(self.config.language).toast_signin_to_follow;
            self.show_toast(ctx, ToastKind::Info, msg);
            return;
        };
        if self.profile_follow_busy {
            return;
        }
        self.profile_follow_busy = true;
        if let Some(ref mut prof) = self.active_profile {
            if prof.id == target_id {
                prof.is_following = follow;
                if follow {
                    prof.followers_count = prof.followers_count.saturating_add(1);
                } else {
                    prof.followers_count = prof.followers_count.saturating_sub(1);
                }
            }
        }
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let res = client.set_user_followed(my_id, target_id, follow).await;
            let _ = tx.send(AppEvent::FollowToggleResult {
                user_id: target_id,
                is_following: follow,
                error: res.err(),
            });
            wake();
        });
    }

    fn trigger_likes(&mut self, append: bool) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            return;
        };
        if self.likes_busy {
            return;
        }
        let next = if append {
            self.likes_next_href.clone()
        } else {
            None
        };
        if append && next.is_none() {
            return;
        }
        self.likes_busy = true;
        self.likes_error = None;
        let auth_gen = self.auth_session_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_likes(uid, next.as_deref()).await {
                Ok((tracks, next_href)) => {
                    let _ = tx.send(AppEvent::LikesLoaded {
                        auth_gen,
                        tracks,
                        next_href,
                        append,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::LikesFailed { auth_gen, error });
                }
            }
            wake();
        });
    }

    fn trigger_playlists(&mut self) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            return;
        };
        if self.playlists_busy {
            return;
        }
        self.playlists_busy = true;
        self.playlists_error = None;
        let auth_gen = self.auth_session_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_playlists(uid).await {
                Ok(playlists) => {
                    let _ = tx.send(AppEvent::PlaylistsLoaded {
                        auth_gen,
                        playlists,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::PlaylistsFailed { auth_gen, error });
                }
            }
            wake();
        });
    }

    fn trigger_playlist_tracks(&mut self, playlist_id: u64, open_view: bool) {
        if open_view {
            self.active_tab = NavTab::Playlists;
            self.now_playing_open = false;
            self.selected_playlist_id = Some(playlist_id);
        }
        if self.imported_playlists.iter().any(|p| p.id == playlist_id) {
            self.playlists_busy = false;
            return;
        }
        self.playlists_busy = true;
        let auth_gen = self.auth_session_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_playlist_tracks(playlist_id).await {
                Ok(tracks) => {
                    let _ = tx.send(AppEvent::PlaylistTracksLoaded {
                        auth_gen,
                        playlist_id,
                        tracks,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::PlaylistTracksFailed { auth_gen, error });
                }
            }
            wake();
        });
    }

    fn shuffle_upcoming_queue(&mut self) {
        if self.queue.len() <= 1 {
            return;
        }
        let mut seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);
        if seed == 0 {
            seed = 0xDEAD_BEEF_CAFE_BABE;
        }
        let mut next_u64 = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };

        if let Some(cur) = self.queue_index {
            if cur < self.queue.len() {
                self.queue.swap(0, cur);
                self.queue_index = Some(0);
                let tail = &mut self.queue[1..];
                for i in (1..tail.len()).rev() {
                    let j = (next_u64() as usize) % (i + 1);
                    tail.swap(i, j);
                }
                self.sync_headless();
                return;
            }
        }
        for i in (1..self.queue.len()).rev() {
            let j = (next_u64() as usize) % (i + 1);
            self.queue.swap(i, j);
        }
        self.sync_headless();
    }

    fn play_queue_at(&mut self, index: usize) {
        self.play_queue_at_opts(index, true);
    }

    fn play_queue_at_opts(&mut self, index: usize, allow_resume: bool) {
        let Some(track) = self.queue.get(index).cloned() else {
            return;
        };
        let prev_snap = self.audio.snapshot();
        let prev_active_meta = self.active_track_meta;
        if prev_snap.has_track {
            if let Some((old_id, old_dur)) = prev_active_meta {
                if old_id != track.id {
                    self.persist_track_progress(
                        None,
                        prev_snap.position_secs,
                        prev_snap.duration_secs.max(old_dur),
                        false,
                        false,
                        false,
                    );
                }
            }
        }

        let start_offset_secs = if allow_resume
            && self.config.enable_playback_progress
            && !(prev_snap.has_track && prev_active_meta.is_some_and(|(id, _)| id == track.id))
        {
            let store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            store.resume_secs(track.id)
        } else {
            0.0
        };

        let track_for_history = track.clone();
        self.pending_play_playlist_id = None;
        self.restored_resume_secs = None;
        self.queue_index = Some(index);
        self.active_track_meta = Some((track.id, track.duration_ms as f64 / 1000.0));
        self.last_progress_checkpoint = Instant::now();
        self.last_checkpoint_pos_secs = start_offset_secs;
        self.is_buffering = true;
        self.current_quality = None;
        self.drag_seek_secs = None;
        self.last_media_playing = Some(true);

        if self.config.enable_playback_progress {
            let bytes = {
                let mut store = self.progress.lock().unwrap_or_else(|e| e.into_inner());
                store.set_last_session(Some(track.clone()), start_offset_secs);
                store.serialize_bytes().ok()
            };
            if let Some(bytes) = bytes {
                self.progress_saver
                    .schedule(&self.rt, self.cfg_path.clone(), bytes, false);
            }
        }

        self.media.set_metadata(
            &track.title,
            &track.artist,
            track.duration_ms as f64 / 1000.0,
            track.artwork_url.as_deref(),
        );
        self.media.set_playback(true, start_offset_secs);

        self.active_load_gen = self.audio.play_track(
            self.client.clone(),
            PlayTrackRequest {
                track_id: track.id,
                duration_hint_ms: track.duration_ms,
                prefer_hq: self.config.prefer_hq,
                cache_limit_mb: self.config.audio_cache_limit_mb,
                title: track.title.clone(),
                artist: track.artist.clone(),
                artwork_url: track.artwork_url.clone(),
                start_offset_secs,
            },
        );
        if self.config.enable_cjk_fonts {
            let mask = detect_script_mask(&track.title) | detect_script_mask(&track.artist);
            ensure_script_fonts(
                &self.egui_ctx,
                &mut self.loaded_script_fonts,
                mask,
                self.config.language.prefers_chinese_font(),
            );
        }

        self.lyrics = None;
        self.lyrics_error = None;
        self.lyrics_busy = false;
        self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
        if self.config.enable_lyrics && self.show_lyrics {
            self.trigger_lyrics();
        }
        self.record_history(track_for_history);
        self.sync_headless();
    }

    fn record_history(&mut self, track: Track) {
        record_recent_track(&mut self.recent_history, track);
        let _ = save_recent_history(&self.cfg_path, &self.recent_history);
    }

    fn persist_library_cache(&self) {
        if self.user.is_none()
            && self.config.oauth_token.is_none()
            && self.config.oauth_session_id.is_none()
        {
            return;
        }
        let sc_playlists: Vec<Playlist> = self
            .playlists
            .iter()
            .filter(|pl| !self.imported_playlists.iter().any(|ip| ip.id == pl.id))
            .cloned()
            .collect();
        let _ = save_library_cache(
            &self.cfg_path,
            self.user.as_ref(),
            &self.likes_tracks,
            &sc_playlists,
        );
    }

    fn play_next_in_queue(&mut self, ctx: &egui::Context, track: Track) {
        let title = track.title.clone();
        if let Some(cur) = self.queue_index {
            let insert_at = (cur + 1).min(self.queue.len());
            self.queue.insert(insert_at, track);
        } else {
            self.queue.push(track);
        }
        self.sync_headless();
        let msg = play_next_toast(self.config.language, &title);
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn enqueue_track_with_toast(&mut self, ctx: &egui::Context, track: Track) {
        let title = track.title.clone();
        self.queue.push(track);
        self.sync_headless();
        let msg = added_to_queue_toast(self.config.language, &title);
        self.show_toast(ctx, ToastKind::Info, msg);
    }

    fn copy_track_url(&mut self, ctx: &egui::Context, url: String) {
        ctx.copy_text(url);
        let msg = tr(self.config.language).toast_track_link_copied;
        self.show_toast(ctx, ToastKind::Success, msg);
    }

    fn remove_queue_at(&mut self, idx: usize) {
        if idx >= self.queue.len() {
            return;
        }
        let removing_current = self.queue_index == Some(idx);
        if removing_current {
            let snap = self.audio.snapshot();
            if snap.has_track {
                self.persist_current_progress(snap.position_secs, snap.duration_secs, false, false, false);
            }
        }
        self.queue.remove(idx);
        if let Some(cur) = self.queue_index {
            if idx == cur {
                if self.queue.is_empty() {
                    self.audio.stop();
                    self.queue_index = None;
                    self.active_track_meta = None;
                    self.restored_resume_secs = None;
                    self.current_quality = None;
                    self.sync_presence_explicit(None, false, 0.0, false);
                } else {
                    let next = cur.min(self.queue.len() - 1);
                    self.play_queue_at_opts(next, false);
                }
            } else if idx < cur {
                self.queue_index = Some(cur - 1);
            }
        }
        self.sync_headless();
    }

    fn clear_queue_and_stop(&mut self) {
        let snap = self.audio.snapshot();
        if snap.has_track {
            self.persist_current_progress(snap.position_secs, snap.duration_secs, false, false, true);
        }
        self.audio.stop();
        self.queue.clear();
        self.queue.shrink_to_fit();
        self.queue_index = None;
        self.active_track_meta = None;
        self.restored_resume_secs = None;
        self.current_quality = None;
        self.now_playing_open = false;
        self.sync_presence_explicit(None, false, 0.0, false);
        self.sync_headless();
    }

    fn move_queue_item(&mut self, idx: usize, delta: isize) {
        if self.queue.len() < 2 || idx >= self.queue.len() {
            return;
        }
        let target = if delta < 0 {
            idx.checked_sub(delta.unsigned_abs())
        } else {
            idx.checked_add(delta as usize)
        };
        let Some(new_idx) = target.filter(|&j| j < self.queue.len()) else {
            return;
        };
        if new_idx == idx {
            return;
        }
        self.queue.swap(idx, new_idx);
        if let Some(cur) = self.queue_index {
            if cur == idx {
                self.queue_index = Some(new_idx);
            } else if cur == new_idx {
                self.queue_index = Some(idx);
            }
        }
        self.sync_headless();
    }

    fn resolve_and_open_url(&mut self, ctx: &egui::Context, url: String) {
        if self.url_resolve_busy {
            return;
        }
        self.url_resolve_busy = true;
        let msg = tr(self.config.language).toast_url_resolving;
        self.show_toast(ctx, ToastKind::Info, msg);
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.resolve_soundcloud_url(&url).await {
                Ok(res) => {
                    let _ = tx.send(AppEvent::UrlResolved(res));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::UrlResolveFailed(e));
                }
            }
            wake();
        });
    }

    /// Runs a single isolated 0-byte `HEAD` request against GitHub Releases and exits
    /// immediately (zero background threads, zero polling timers, zero retained sockets).
    fn trigger_update_check(&mut self, manual: bool) {
        if self.update_check_busy {
            return;
        }
        self.update_check_busy = true;
        if manual {
            self.update_status_msg = None;
        }
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let result = check_latest_release_once().await;
            let _ = tx.send(AppEvent::UpdateCheckFinished { manual, result });
            wake();
        });
    }

    fn trigger_related_radio(&mut self, seed_track_id: u64) {
        if !self.config.enable_radio {
            return;
        }
        self.radio_busy = true;
        self.radio_gen = self.radio_gen.wrapping_add(1);
        let gen = self.radio_gen;
        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_related_tracks(seed_track_id, 25).await {
                Ok(tracks) => {
                    let _ = tx.send(AppEvent::RelatedTracksLoaded {
                        gen,
                        seed_track_id,
                        tracks,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::RelatedTracksFailed {
                        gen,
                        seed_track_id,
                        error,
                    });
                }
            }
            wake();
        });
    }

    fn clear_feed_state(&mut self) {
        self.feed_gen = self.feed_gen.wrapping_add(1);
        self.feed_busy = false;
        self.feed_error = None;
        self.feed_next_href = None;
        self.feed_items.clear();
        self.feed_items.shrink_to_fit();
    }

    fn trigger_following_feed(&mut self, load_more: bool) {
        if !self.config.enable_following_feed || self.user.is_none() || self.feed_busy {
            return;
        }
        if load_more && self.feed_items.len() >= MAX_FEED_ITEMS {
            self.feed_next_href = None;
            return;
        }
        let next_href = if load_more {
            match self.feed_next_href.clone() {
                Some(h) => Some(h),
                None => return,
            }
        } else {
            None
        };
        self.feed_gen = self.feed_gen.wrapping_add(1);
        let gen = self.feed_gen;
        self.feed_busy = true;
        self.feed_error = None;

        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            match client.fetch_following_feed(next_href.as_deref()).await {
                Ok(page) => {
                    let _ = tx.send(AppEvent::FeedLoaded {
                        gen,
                        append: load_more,
                        page,
                    });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::FeedFailed { gen, error });
                }
            }
            wake();
        });
    }

    fn trigger_discover(&mut self) {
        if !self.config.enable_discover {
            return;
        }
        self.discover_busy = true;
        self.discover_error = None;
        self.discover_gen = self.discover_gen.wrapping_add(1);
        let gen = self.discover_gen;
        let client = self.client.clone();
        let kind = self.discover_kind.clone();
        let genre = self.discover_genre.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let (tracks_res, pls_res) = tokio::join!(
                client.fetch_discover_charts(&kind, &genre, 35),
                client.fetch_discover_playlists(&genre, 12),
            );
            match tracks_res {
                Ok(tracks) => {
                    let playlists = pls_res.unwrap_or_default();
                    let _ = tx.send(AppEvent::DiscoverLoaded {
                        gen,
                        tracks,
                        playlists,
                    });
                }
                Err(error) => {
                    let playlists = pls_res.unwrap_or_default();
                    if !playlists.is_empty() {
                        let _ = tx.send(AppEvent::DiscoverLoaded {
                            gen,
                            tracks: Vec::new(),
                            playlists,
                        });
                    } else {
                        let _ = tx.send(AppEvent::DiscoverFailed { gen, error });
                    }
                }
            }
            wake();
        });
    }

    fn trigger_lyrics(&mut self) {
        if !self.config.enable_lyrics {
            return;
        }
        let Some(track) = self.current_track().cloned() else {
            return;
        };
        if self.lyrics.as_ref().is_some_and(|l| l.track_id == track.id) {
            return;
        }
        self.lyrics_busy = true;
        self.lyrics_error = None;
        self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
        let gen = self.lyrics_gen;
        let http = self.client.media_http_client();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let dur_secs = track.duration_ms as f64 / 1000.0;
            match fetch_lyrics_for_track(&http, track.id, &track.title, &track.artist, dur_secs)
                .await
            {
                Ok(lyrics) => {
                    let _ = tx.send(AppEvent::LyricsLoaded { gen, lyrics });
                }
                Err(error) => {
                    let _ = tx.send(AppEvent::LyricsFailed {
                        gen,
                        track_id: track.id,
                        error,
                    });
                }
            }
            wake();
        });
    }

    fn trigger_import_playlist(&mut self, input: String, custom_name: String) {
        if !self.config.enable_playlist_import {
            return;
        }
        self.import_cancel.store(true, Ordering::Release);
        let cancel = Arc::new(AtomicBool::new(false));
        self.import_cancel = cancel.clone();
        self.import_gen = self.import_gen.wrapping_add(1);
        let import_gen = self.import_gen;
        self.import_busy = true;
        self.import_progress = None;
        self.import_error = None;
        let auth_gen = self.auth_session_gen;
        let no_matches_msg = tr(self.config.language).import_no_matches.to_string();
        let client = self.client.clone();
        let no_redirect_http = client.no_redirect_http_client();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let custom = (!custom_name.trim().is_empty()).then_some(custom_name.as_str());
            match extract_playlist_seeds(&no_redirect_http, &input, custom).await {
                Ok(extracted) => {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    let tx_prog = tx.clone();
                    let wake_prog = wake.clone();
                    let pl =
                        match_seeds_on_soundcloud(&client, extracted, &cancel, move |current, total| {
                            let _ = tx_prog.send(AppEvent::ImportProgress {
                                import_gen,
                                current,
                                total,
                            });
                            wake_prog();
                        })
                        .await;
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    if pl.tracks.is_empty() {
                        let _ = tx.send(AppEvent::ImportFailed {
                            auth_gen,
                            import_gen,
                            error: no_matches_msg,
                        });
                    } else {
                        let _ = tx.send(AppEvent::ImportCompleted {
                            auth_gen,
                            import_gen,
                            playlist: pl,
                        });
                    }
                }
                Err(error) => {
                    if !cancel.load(Ordering::Acquire) {
                        let _ = tx.send(AppEvent::ImportFailed {
                            auth_gen,
                            import_gen,
                            error,
                        });
                    }
                }
            }
            wake();
        });
    }

    fn toggle_miniplayer(&mut self, ctx: &egui::Context) {
        if !self.miniplayer_mode && !self.config.enable_miniplayer {
            return;
        }
        self.miniplayer_mode = !self.miniplayer_mode;
        if self.miniplayer_mode {
            let cur = ctx.content_rect().size();
            if cur.x >= 600.0 && cur.y >= 400.0 {
                self.prev_window_size = [cur.x, cur.y];
            }
            let (min_sz, def_sz) = self.miniplayer_layout.window_sizes();
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            if !self.frameless {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min_sz));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(def_sz));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::Normal,
            ));
            if !self.frameless {
                ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                MiniplayerLayout::FULL_MIN_SIZE[0],
                MiniplayerLayout::FULL_MIN_SIZE[1],
            )));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                self.prev_window_size[0],
                self.prev_window_size[1],
            )));
        }
        ctx.clear_animations();
    }

    fn toggle_miniplayer_shade(&mut self, ctx: &egui::Context) {
        if !self.miniplayer_mode {
            return;
        }
        self.miniplayer_layout = self.miniplayer_layout.toggled();
        let (min_sz, def_sz) = self.miniplayer_layout.window_sizes();
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min_sz));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(def_sz));
        ctx.clear_animations();
    }

    fn play_next(&mut self, from_ended: bool) {
        if self.queue.is_empty() {
            return;
        }
        if from_ended {
            let snap = self.audio.snapshot();
            self.persist_current_progress(snap.duration_secs, snap.duration_secs, true, false, true);
            if self.repeat == RepeatMode::One {
                if let Some(cur) = self.queue_index {
                    self.play_queue_at_opts(cur, false);
                    return;
                }
            }
        }
        let next_idx = match self.queue_index {
            Some(i) if i + 1 < self.queue.len() => Some(i + 1),
            _ if !from_ended || self.repeat == RepeatMode::All => Some(0),
            _ => None,
        };
        if let Some(idx) = next_idx {
            self.play_queue_at_opts(idx, false);
        } else if from_ended && !self.audio.snapshot().is_playing {
            self.sync_presence_explicit(None, false, 0.0, false);
        }
    }

    fn play_prev(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let snap = self.audio.snapshot();
        if snap.position_secs > 3.0 {
            self.seek_to(0.0, snap.is_playing);
            return;
        }
        let prev_idx = match self.queue_index {
            Some(i) if i > 0 => i - 1,
            _ => self.queue.len() - 1,
        };
        self.play_queue_at_opts(prev_idx, false);
    }

    fn toggle_play_or_start(&mut self) {
        let snap = self.audio.snapshot();
        if snap.has_track {
            let now_playing = self.audio.toggle_pause();
            self.media.set_playback(now_playing, snap.position_secs);
            self.last_media_playing = Some(now_playing);
            let track = self.current_track().cloned();
            let is_preview = self.current_quality == Some(StreamQuality::Preview);
            self.sync_presence_explicit(track.as_ref(), now_playing, snap.position_secs, is_preview);
            if !now_playing {
                self.persist_current_progress(snap.position_secs, snap.duration_secs, false, false, true);
            }
        } else if !self.queue.is_empty() {
            let idx = self.queue_index.unwrap_or(0);
            self.play_queue_at_opts(idx, true);
        }
    }

    fn toggle_like(&mut self, ctx: &egui::Context, track_id: u64, now_liked: bool) {
        let Some(uid) = self.user.as_ref().map(|u| u.id) else {
            self.enter_settings(SettingsTab::Account);
            let msg = tr(self.config.language).toast_signin_to_like;
            self.show_toast(ctx, ToastKind::Info, msg);
            return;
        };
        self.apply_like_state(track_id, now_liked);

        let client = self.client.clone();
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            if let Err(e) = client.set_track_liked(uid, track_id, now_liked).await {
                let _ = tx.send(AppEvent::LikeToggleFailed {
                    track_id,
                    revert_to: !now_liked,
                    error: e,
                });
                wake();
            }
        });
    }

    fn apply_like_state(&mut self, track_id: u64, liked: bool) {
        for list in [
            &mut self.discover_tracks,
            &mut self.search_results,
            &mut self.likes_tracks,
            &mut self.queue,
            &mut self.recent_history,
            &mut self.profile_popular,
            &mut self.profile_tracks,
            &mut self.profile_likes,
        ] {
            for t in list.iter_mut() {
                if t.id == track_id {
                    t.liked = liked;
                }
            }
        }
        for item in &mut self.feed_items {
            if item.track.id == track_id {
                item.track.liked = liked;
            }
        }
        for pl in self
            .playlists
            .iter_mut()
            .chain(self.imported_playlists.iter_mut())
            .chain(self.discover_playlists.iter_mut())
            .chain(self.selected_discover_playlist.iter_mut())
            .chain(self.profile_playlists.iter_mut())
            .chain(self.profile_selected_playlist.iter_mut())
        {
            for t in &mut pl.tracks {
                if t.id == track_id {
                    t.liked = liked;
                }
            }
        }
        self.likes_rev = self.likes_rev.wrapping_add(1);
        self.likes_filtered_cache = None;
        self.persist_library_cache();
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        if let Some(synced) = self.headless.take_ui_sync() {
            let prev_idx = self.queue_index;
            self.queue_index = synced.queue_index;
            self.active_load_gen = synced.active_load_gen;
            self.is_buffering = synced.is_buffering;
            if let Some(q) = synced.quality {
                self.current_quality = Some(q);
            }
            if synced.queue_index != prev_idx {
                self.restored_resume_secs = None;
                if let Some(track) = synced
                    .queue_index
                    .and_then(|idx| self.queue.get(idx))
                    .cloned()
                {
                    self.active_track_meta =
                        Some((track.id, track.duration_ms as f64 / 1000.0));
                    self.last_progress_checkpoint = Instant::now();
                    self.last_checkpoint_pos_secs = 0.0;
                    self.record_history(track);
                }
            }
            self.sync_headless();
        }

        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                AppEvent::AuthVerified {
                    auth_gen,
                    user,
                    client_id,
                } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.auth_busy = false;
                    self.auth_error = None;
                    if let Some(cid) = client_id {
                        if self.config.client_id.as_deref() != Some(cid.as_str()) {
                            self.config.client_id = Some(cid);
                            self.save_config();
                        }
                    }
                    if self.token_pending_persist {
                        // Token verified: safe to persist now.
                        self.token_pending_persist = false;
                        self.save_config();
                    }
                    let welcome = signed_in_toast(self.config.language, &user.username);
                    if self
                        .user
                        .as_ref()
                        .is_some_and(|prev| prev.id != user.id)
                    {
                        self.likes_tracks.clear();
                        self.playlists = self.imported_playlists.clone();
                        clear_library_cache(&self.cfg_path);
                    }
                    self.user = Some(user);
                    self.persist_library_cache();
                    self.show_toast(ctx, ToastKind::Success, welcome);
                    self.trigger_likes(false);
                    self.trigger_playlists();
                }
                AppEvent::AuthFailed { auth_gen, error } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.auth_busy = false;
                    self.oauth_waiting_url = None;
                    self.oauth_waiting_host = None;
                    if self.token_pending_persist {
                        // The manually entered token is invalid: drop it
                        // from config, client and disk so the next start
                        // does not auto-login with a dead token.
                        self.token_pending_persist = false;
                        self.config.oauth_token = None;
                        self.config.oauth_session_id = None;
                        self.config.oauth_api_host = None;
                        self.save_config();
                        let client = self.client.clone();
                        self.rt.block_on(async {
                            client.set_oauth_token(None).await;
                            client.set_oauth_session_id(None).await;
                            client.set_oauth_api_host(None).await;
                        });
                        self.auth_error = Some(error.clone());
                        self.show_toast(ctx, ToastKind::Error, error);
                    } else if is_unauthorized_auth_error(&error) {
                        // Saved credentials were definitively rejected (HTTP 401):
                        // clear them and the cached account snapshot once so the app
                        // does not repeat 401 on every relaunch while looking signed in.
                        // Transient errors (offline / 5xx / timeout) preserve saved auth.
                        self.clear_expired_auth_session();
                        let msg = tr(self.config.language).toast_session_expired.to_string();
                        self.auth_error = Some(msg.clone());
                        self.show_toast(ctx, ToastKind::Error, msg);
                    } else {
                        self.auth_error = Some(error.clone());
                        self.show_toast(ctx, ToastKind::Error, error);
                    }
                }
                AppEvent::OAuthLoginUrlReady {
                    auth_url,
                    api_host,
                    flow_gen,
                } => {
                    if flow_gen == self.oauth_flow_gen {
                        self.oauth_waiting_url = Some(auth_url);
                        self.oauth_waiting_host = Some(api_host);
                    }
                }
                AppEvent::OAuthSessionCompleted {
                    session_id,
                    api_host,
                    user,
                    flow_gen,
                } => {
                    if flow_gen == self.oauth_flow_gen {
                        self.auth_session_gen = self.auth_session_gen.wrapping_add(1);
                        self.auth_busy = false;
                        self.oauth_waiting_url = None;
                        self.oauth_waiting_host = None;
                        self.auth_error = None;
                        self.has_session_auth = true;
                        self.config.oauth_token = None;
                        self.config.oauth_session_id = Some(session_id.clone());
                        self.config.oauth_api_host = Some(api_host.clone());
                        self.save_config();
                        let client = self.client.clone();
                        let host_owned = api_host.clone();
                        self.rt.block_on(async {
                            client.set_oauth_token(None).await;
                            client.set_oauth_api_host(Some(host_owned)).await;
                            client.set_oauth_session_id(Some(session_id)).await;
                        });
                        let welcome = signed_in_oauth_toast(
                            self.config.language,
                            &user.username,
                            api_host == MOTLY_AUTH_API_HOST,
                        );
                        self.user = Some(user);
                        self.persist_library_cache();
                        self.show_toast(ctx, ToastKind::Success, welcome);
                        self.trigger_likes(false);
                        self.trigger_playlists();
                    }
                }
                AppEvent::SearchResults {
                    gen,
                    query,
                    tracks,
                    has_more,
                    append,
                } => {
                    if gen != self.search_gen {
                        continue;
                    }
                    self.search_busy = false;
                    self.search_tracks_query = query;
                    self.search_has_more = has_more;
                    self.scan_tracks_scripts(&tracks);
                    if append {
                        self.search_results.extend(tracks);
                    } else {
                        self.search_results = tracks;
                    }
                }
                AppEvent::SearchFailed { gen, error } => {
                    if gen != self.search_gen {
                        continue;
                    }
                    self.search_busy = false;
                    self.search_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::UserSearchResults {
                    gen,
                    query,
                    users,
                    has_more,
                    append,
                } => {
                    if gen != self.search_gen {
                        continue;
                    }
                    self.search_busy = false;
                    self.search_users_query = query;
                    self.search_users_has_more = has_more;
                    if self.config.enable_cjk_fonts {
                        let mut mask = 0u8;
                        for u in &users {
                            mask |=
                                detect_script_mask(&u.username) | detect_script_mask(&u.full_name);
                        }
                        ensure_script_fonts(
                            &self.egui_ctx,
                            &mut self.loaded_script_fonts,
                            mask,
                            self.config.language.prefers_chinese_font(),
                        );
                    }
                    if append {
                        self.search_users.extend(users);
                    } else {
                        self.search_users = users;
                    }
                }
                AppEvent::UserSearchFailed { gen, error } => {
                    if gen != self.search_gen {
                        continue;
                    }
                    self.search_busy = false;
                    self.search_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::CookieImported(tok) => {
                    let s = tr(self.config.language);
                    if let Some(tok) = tok {
                        self.show_toast(ctx, ToastKind::Info, s.toast_cookie_imported);
                        self.sign_in_with_token(&tok);
                    } else {
                        self.show_toast(ctx, ToastKind::Info, s.toast_cookie_not_found);
                    }
                }
                AppEvent::ProfileLoaded {
                    gen,
                    profile,
                    popular,
                    tracks,
                    tracks_next,
                    playlists,
                } => {
                    if gen == self.profile_load_gen {
                        self.scan_tracks_scripts(&popular);
                        self.scan_tracks_scripts(&tracks);
                        self.scan_playlists_scripts(&playlists);
                        self.profile_busy = false;
                        self.profile_error = None;
                        self.active_profile = Some(*profile);
                        self.profile_popular = popular;
                        self.profile_tracks = tracks;
                        self.profile_tracks_next = tracks_next;
                        self.profile_playlists = playlists;
                    }
                }
                AppEvent::ProfileFailed {
                    gen,
                    error,
                } => {
                    if gen == self.profile_load_gen {
                        self.profile_busy = false;
                        self.profile_error = Some(error.clone());
                        self.show_toast(ctx, ToastKind::Error, error);
                    }
                }
                AppEvent::ProfileTracksPage {
                    gen,
                    tracks,
                    next_href,
                } => {
                    if gen == self.profile_load_gen {
                        self.scan_tracks_scripts(&tracks);
                        self.profile_tracks_busy = false;
                        self.profile_tracks.extend(tracks);
                        self.profile_tracks_next = next_href;
                    }
                }
                AppEvent::ProfileTracksFailed {
                    gen,
                    error,
                } => {
                    if gen == self.profile_load_gen {
                        self.profile_tracks_busy = false;
                        self.show_toast(ctx, ToastKind::Error, error);
                    }
                }
                AppEvent::ProfileLikesPage {
                    gen,
                    user_id,
                    tracks,
                    next_href,
                    append,
                } => {
                    if gen == self.profile_load_gen
                        && self
                            .active_profile
                            .as_ref()
                            .is_some_and(|p| p.id == user_id)
                    {
                        self.scan_tracks_scripts(&tracks);
                        self.profile_likes_busy = false;
                        if append {
                            self.profile_likes.extend(tracks);
                        } else {
                            self.profile_likes = tracks;
                        }
                        self.profile_likes_next = next_href;
                    }
                }
                AppEvent::FollowToggleResult {
                    user_id,
                    is_following,
                    error,
                } => {
                    self.profile_follow_busy = false;
                    if let Some(err) = error {
                        if let Some(ref mut prof) = self.active_profile {
                            if prof.id == user_id {
                                prof.is_following = !is_following;
                                if !is_following {
                                    prof.followers_count = prof.followers_count.saturating_add(1);
                                } else {
                                    prof.followers_count = prof.followers_count.saturating_sub(1);
                                }
                            }
                        }
                        self.show_toast(ctx, ToastKind::Error, err);
                    }
                }
                AppEvent::LikesLoaded {
                    auth_gen,
                    tracks,
                    next_href,
                    append,
                } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.likes_busy = false;
                    self.likes_next_href = next_href;
                    self.scan_tracks_scripts(&tracks);
                    self.likes_rev = self.likes_rev.wrapping_add(1);
                    self.likes_filtered_cache = None;
                    if append {
                        self.likes_tracks.extend(tracks);
                    } else {
                        self.likes_tracks = tracks;
                    }
                    self.persist_library_cache();
                }
                AppEvent::LikesFailed { auth_gen, error } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.likes_busy = false;
                    self.likes_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::PlaylistsLoaded {
                    auth_gen,
                    playlists,
                } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.playlists_busy = false;
                    self.scan_playlists_scripts(&playlists);
                    let mut merged = self.imported_playlists.clone();
                    merged.extend(playlists);
                    self.playlists = merged;
                    self.persist_library_cache();
                }
                AppEvent::PlaylistsFailed { auth_gen, error } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.playlists_busy = false;
                    self.playlists_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::PlaylistTracksLoaded {
                    auth_gen,
                    playlist_id,
                    tracks,
                } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.playlists_busy = false;
                    self.profile_busy = false;
                    self.scan_tracks_scripts(&tracks);
                    for pl in self
                        .playlists
                        .iter_mut()
                        .chain(self.discover_playlists.iter_mut())
                        .chain(self.selected_discover_playlist.iter_mut())
                        .chain(self.profile_playlists.iter_mut())
                        .chain(self.profile_selected_playlist.iter_mut())
                    {
                        if pl.id == playlist_id {
                            pl.tracks = tracks.clone();
                        }
                    }
                    self.persist_library_cache();
                    if self.pending_play_playlist_id == Some(playlist_id) {
                        self.pending_play_playlist_id = None;
                        if !tracks.is_empty() {
                            self.queue = tracks;
                            self.play_queue_at_opts(0, false);
                        }
                    }
                }
                AppEvent::PlaylistTracksFailed { auth_gen, error } => {
                    if auth_gen != self.auth_session_gen {
                        continue;
                    }
                    self.playlists_busy = false;
                    self.pending_play_playlist_id = None;
                    self.playlists_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::LikeToggleFailed {
                    track_id,
                    revert_to,
                    error,
                } => {
                    self.apply_like_state(track_id, revert_to);
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::TrackBuffering {
                    generation,
                    buffering,
                } => {
                    if generation >= self.active_load_gen {
                        self.active_load_gen = generation;
                        self.is_buffering = buffering;
                    }
                }
                AppEvent::TrackLoadReady {
                    generation,
                    quality,
                } => {
                    if generation == self.active_load_gen {
                        let entered_preview = quality.is_preview()
                            && self.current_quality != Some(StreamQuality::Preview);
                        self.is_buffering = false;
                        self.current_quality = Some(quality);
                        let (b, c) = self.audio.cache_stats();
                        self.cache_bytes = b;
                        self.cache_tracks = c;
                        if let Some(track) = self.current_track().cloned() {
                            let snap = self.audio.snapshot();
                            if entered_preview {
                                self.media.set_metadata(
                                    &track.title,
                                    &track.artist,
                                    snap.duration_secs,
                                    track.artwork_url.as_deref(),
                                );
                                self.media.set_playback(snap.is_playing, snap.position_secs);
                                self.show_toast(
                                    ctx,
                                    ToastKind::Info,
                                    tr(self.config.language).preview_toast,
                                );
                            }
                            self.sync_presence_explicit(
                                Some(&track),
                                snap.is_playing,
                                snap.position_secs,
                                quality.is_preview(),
                            );
                        }
                        if entered_preview {
                            self.sync_headless();
                        }
                    }
                }
                AppEvent::TrackLoadFailed { generation, error } => {
                    if generation == self.active_load_gen {
                        self.is_buffering = false;
                        if !self.audio.snapshot().has_track {
                            self.sync_presence_explicit(None, false, 0.0, false);
                        }
                        let msg = playback_failed_toast(self.config.language, &error);
                        self.show_toast(ctx, ToastKind::Error, msg);
                    }
                }
                AppEvent::DiscoverLoaded {
                    gen,
                    tracks,
                    playlists,
                } => {
                    if gen != self.discover_gen || !self.config.enable_discover {
                        continue;
                    }
                    self.discover_busy = false;
                    self.discover_error = None;
                    self.scan_tracks_scripts(&tracks);
                    self.scan_playlists_scripts(&playlists);
                    self.discover_tracks = tracks;
                    self.discover_playlists = playlists;
                }
                AppEvent::DiscoverFailed { gen, error } => {
                    if gen != self.discover_gen || !self.config.enable_discover {
                        continue;
                    }
                    self.discover_busy = false;
                    self.discover_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::FeedLoaded { gen, append, mut page } => {
                    if gen != self.feed_gen
                        || !self.config.enable_following_feed
                        || self.user.is_none()
                    {
                        continue;
                    }
                    self.feed_busy = false;
                    self.feed_error = None;
                    for item in &mut page.items {
                        if self.likes_tracks.iter().any(|lt| lt.id == item.track.id) {
                            item.track.liked = true;
                        }
                    }
                    let new_tracks: Vec<Track> =
                        page.items.iter().map(|it| it.track.clone()).collect();
                    self.scan_tracks_scripts(&new_tracks);
                    if !append {
                        self.feed_items.clear();
                    }
                    let capped = append_dedup_capped(&mut self.feed_items, page.items, MAX_FEED_ITEMS);
                    self.feed_next_href = if capped { None } else { page.next_href };
                }
                AppEvent::FeedFailed { gen, error } => {
                    if gen != self.feed_gen || !self.config.enable_following_feed {
                        continue;
                    }
                    self.feed_busy = false;
                    self.feed_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::RelatedTracksLoaded {
                    gen,
                    seed_track_id,
                    tracks,
                } => {
                    if gen != self.radio_gen || !self.config.enable_radio {
                        continue;
                    }
                    self.radio_busy = false;
                    if tracks.is_empty() {
                        let msg = tr(self.config.language).radio_empty;
                        self.show_toast(ctx, ToastKind::Info, msg);
                    } else if self.current_track().is_some_and(|t| t.id == seed_track_id) {
                        self.scan_tracks_scripts(&tracks);
                        let mut existing: std::collections::HashSet<u64> =
                            self.queue.iter().map(|t| t.id).collect();
                        for t in tracks {
                            if existing.insert(t.id) {
                                self.queue.push(t);
                            }
                        }
                        self.sync_headless();
                    }
                }
                AppEvent::RelatedTracksFailed {
                    gen,
                    seed_track_id,
                    error,
                } => {
                    if gen != self.radio_gen || !self.config.enable_radio {
                        continue;
                    }
                    self.radio_busy = false;
                    if self.current_track().is_some_and(|t| t.id == seed_track_id) {
                        self.show_toast(ctx, ToastKind::Error, error);
                    }
                }
                AppEvent::LyricsLoaded { gen, lyrics } => {
                    if gen != self.lyrics_gen || !self.config.enable_lyrics {
                        continue;
                    }
                    if self.current_track().is_some_and(|t| t.id == lyrics.track_id) {
                        self.lyrics_busy = false;
                        self.lyrics_error = None;
                        self.scan_lyrics_scripts(&lyrics);
                        self.lyrics = Some(lyrics);
                    }
                }
                AppEvent::LyricsFailed {
                    gen,
                    track_id,
                    error,
                } => {
                    if gen != self.lyrics_gen || !self.config.enable_lyrics {
                        continue;
                    }
                    if self.current_track().is_some_and(|t| t.id == track_id) {
                        self.lyrics_busy = false;
                        self.lyrics_error = Some(error);
                    }
                }
                AppEvent::ImportProgress {
                    import_gen,
                    current,
                    total,
                } => {
                    if import_gen != self.import_gen || !self.config.enable_playlist_import {
                        continue;
                    }
                    self.import_progress = Some((current, total));
                }
                AppEvent::ImportCompleted {
                    auth_gen,
                    import_gen,
                    playlist,
                } => {
                    if auth_gen != self.auth_session_gen
                        || import_gen != self.import_gen
                        || !self.config.enable_playlist_import
                    {
                        continue;
                    }
                    self.import_busy = false;
                    self.import_progress = None;
                    self.import_error = None;
                    self.import_open = false;
                    self.import_input.clear();
                    self.import_input.shrink_to_fit();
                    self.import_name.clear();
                    self.import_name.shrink_to_fit();
                    self.scan_playlists_scripts(std::slice::from_ref(&playlist));
                    let msg = imported_playlist_toast(
                        self.config.language,
                        &playlist.title,
                        playlist.tracks.len(),
                    );
                    self.imported_playlists.insert(0, playlist.clone());
                    if let Err(e) =
                        save_imported_playlists(&self.cfg_path, &self.imported_playlists)
                    {
                        let warn = format!(
                            "{} ({e})",
                            tr(self.config.language).toast_import_save_failed
                        );
                        self.show_toast(ctx, ToastKind::Error, warn);
                    } else {
                        self.show_toast(ctx, ToastKind::Success, msg);
                    }
                    self.playlists.insert(0, playlist);
                }
                AppEvent::ImportFailed {
                    auth_gen,
                    import_gen,
                    error,
                } => {
                    if auth_gen != self.auth_session_gen
                        || import_gen != self.import_gen
                        || !self.config.enable_playlist_import
                    {
                        continue;
                    }
                    self.import_busy = false;
                    self.import_progress = None;
                    self.import_error = Some(error.clone());
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::TrackCrossfaded {
                    queue_index,
                    track_id,
                    generation,
                    quality,
                } => {
                    let resolved_idx = if self
                        .queue
                        .get(queue_index)
                        .is_some_and(|t| t.id == track_id)
                    {
                        Some(queue_index)
                    } else {
                        self.queue.iter().position(|t| t.id == track_id)
                    };
                    if let Some(idx) = resolved_idx {
                        let track = self.queue[idx].clone();
                        let prev_active_meta = self.active_track_meta;
                        self.queue_index = Some(idx);
                        self.active_track_meta =
                            Some((track.id, track.duration_ms as f64 / 1000.0));
                        self.restored_resume_secs = None;
                        self.last_progress_checkpoint = Instant::now();
                        self.last_checkpoint_pos_secs = 0.0;
                        self.active_load_gen = generation;
                        self.is_buffering = false;
                        self.current_quality = Some(quality);
                        self.drag_seek_secs = None;
                        self.last_media_playing = Some(true);

                        if self.config.enable_playback_progress {
                            let bytes = {
                                let mut store =
                                    self.progress.lock().unwrap_or_else(|e| e.into_inner());
                                if let Some((old_id, old_dur)) = prev_active_meta {
                                    if old_id != track.id {
                                        store.mark_completed(old_id, old_dur);
                                    }
                                }
                                store.set_last_session(Some(track.clone()), 0.0);
                                store.serialize_bytes().ok()
                            };
                            if let Some(bytes) = bytes {
                                self.progress_saver.schedule(
                                    &self.rt,
                                    self.cfg_path.clone(),
                                    bytes,
                                    false,
                                );
                            }
                        }

                        self.media.set_metadata(
                            &track.title,
                            &track.artist,
                            track.duration_ms as f64 / 1000.0,
                            track.artwork_url.as_deref(),
                        );
                        self.media.set_playback(true, 0.0);

                        if self.config.enable_cjk_fonts {
                            let mask = detect_script_mask(&track.title)
                                | detect_script_mask(&track.artist);
                            ensure_script_fonts(
                                &self.egui_ctx,
                                &mut self.loaded_script_fonts,
                                mask,
                                self.config.language.prefers_chinese_font(),
                            );
                        }

                        self.lyrics = None;
                        self.lyrics_error = None;
                        self.lyrics_busy = false;
                        self.lyrics_gen = self.lyrics_gen.wrapping_add(1);
                        if self.config.enable_lyrics && self.show_lyrics {
                            self.trigger_lyrics();
                        }
                        self.record_history(track.clone());
                        self.sync_presence_explicit(
                            Some(&track),
                            true,
                            0.0,
                            quality.is_preview(),
                        );
                        self.sync_headless();
                    }
                }
                AppEvent::UrlResolved(res) => {
                    self.url_resolve_busy = false;
                    match res {
                        ResolvedSoundCloudUrl::Track(t) => {
                            let seed_id = t.id;
                            self.queue = vec![t];
                            self.play_queue_at(0);
                            self.trigger_related_radio(seed_id);
                        }
                        ResolvedSoundCloudUrl::Playlist(pl) => {
                            if self.config.enable_discover {
                                let pid = pl.id;
                                let need_fetch = pl.tracks.is_empty();
                                self.active_tab = NavTab::Discover;
                                self.profile_view_open = false;
                                self.now_playing_open = false;
                                self.selected_discover_playlist = Some(pl);
                                if need_fetch {
                                    self.playlists_busy = true;
                                    self.trigger_playlist_tracks(pid, false);
                                }
                            } else if !pl.tracks.is_empty() {
                                self.queue = pl.tracks;
                                self.play_queue_at(0);
                            }
                        }
                        ResolvedSoundCloudUrl::User(u) => {
                            self.open_profile(u.id, false);
                        }
                    }
                }
                AppEvent::UrlResolveFailed(error) => {
                    self.url_resolve_busy = false;
                    self.show_toast(ctx, ToastKind::Error, error);
                }
                AppEvent::SleepTimerTriggered => {
                    self.last_media_playing = Some(false);
                    let snap = self.audio.snapshot();
                    let pos = snap.position_secs;
                    self.media.set_playback(false, pos);
                    let track = self.current_track().cloned();
                    let is_preview = self.current_quality == Some(StreamQuality::Preview);
                    self.sync_presence_explicit(track.as_ref(), false, pos, is_preview);
                    self.persist_current_progress(pos, snap.duration_secs, false, false, true);
                    self.sync_headless();
                    let msg = tr(self.config.language).sleep_triggered_toast;
                    self.show_toast(ctx, ToastKind::Info, msg);
                }
                AppEvent::UpdateCheckFinished { manual, result } => {
                    self.update_check_busy = false;
                    match result {
                        Ok(Some(info)) => {
                            let tag = info.tag.clone();
                            self.available_update = Some(info);
                            self.update_status_msg = None;
                            if manual {
                                if self.config.dismissed_update_tag.as_deref() == Some(tag.as_str()) {
                                    self.config.dismissed_update_tag = None;
                                    self.save_config();
                                }
                                let msg = update_available_label(self.config.language, &tag);
                                self.show_toast(ctx, ToastKind::Info, msg);
                            }
                        }
                        Ok(None) => {
                            self.available_update = None;
                            if manual {
                                self.update_status_msg =
                                    Some(tr(self.config.language).update_up_to_date.to_string());
                            }
                        }
                        Err(_) => {
                            if manual {
                                self.update_status_msg = Some(
                                    tr(self.config.language).update_check_failed.to_string(),
                                );
                            }
                        }
                    }
                }
                AppEvent::CastDevicesDiscovered { scan_gen, devices } => {
                    if scan_gen == self.cast_scan_gen && self.config.enable_wifi_cast {
                        self.cast_scan_busy = false;
                        if self.cast_popover_open || self.audio.is_casting() {
                            self.cast_devices = devices;
                        }
                    }
                }
                AppEvent::CastConnected(dev) => {
                    let msg = cast_connected_toast(self.config.language, &dev.name);
                    self.show_toast(ctx, ToastKind::Success, msg);
                }
                AppEvent::CastConnectFailed { device_name, error } => {
                    let msg = cast_connect_failed_toast(self.config.language, &device_name, &error);
                    self.show_toast(ctx, ToastKind::Error, msg);
                }
                AppEvent::CastDisconnected { reason } => {
                    if !self.cast_popover_open {
                        self.cast_devices.clear();
                        self.cast_devices.shrink_to_fit();
                    }
                    if let Some(r) = reason {
                        self.show_toast(ctx, ToastKind::Info, r);
                    }
                }
                AppEvent::CastFirewallHint => {
                    let msg = tr(self.config.language).cast_firewall_toast;
                    self.show_toast(ctx, ToastKind::Info, msg);
                }
                AppEvent::AudioEnded => {
                    self.play_next(true);
                }
            }
        }

        while let Ok(action) = self.media_rx.try_recv() {
            match action {
                MediaAction::Play => {
                    if self.audio.snapshot().has_track {
                        self.audio.play();
                        self.sync_presence();
                    } else if !self.queue.is_empty() {
                        let idx = self.queue_index.unwrap_or(0);
                        self.play_queue_at_opts(idx, true);
                    }
                }
                MediaAction::Pause => {
                    self.audio.pause();
                    let snap = self.audio.snapshot();
                    if snap.has_track {
                        self.persist_current_progress(
                            snap.position_secs,
                            snap.duration_secs,
                            false,
                            false,
                            true,
                        );
                    }
                    self.sync_presence();
                }
                MediaAction::Toggle => self.toggle_play_or_start(),
                MediaAction::Next => self.play_next(false),
                MediaAction::Previous => self.play_prev(),
                MediaAction::SeekTo(secs) => {
                    let playing = self.audio.snapshot().is_playing;
                    self.seek_to(secs, playing);
                }
                MediaAction::SeekRelative(delta) => {
                    let snap = self.audio.snapshot();
                    self.seek_to((snap.position_secs + delta).max(0.0), snap.is_playing);
                }
            }
        }

        while let Ok(action) = self.tray_rx.try_recv() {
            match action {
                TrayAction::HideRequested => {
                    if self.tray.is_some() {
                        self.hide_requested = true;
                    }
                }
                TrayAction::ShowRequested => {
                    if let Some(ref tray) = self.tray {
                        tray.mark_shown();
                    }
                }
                TrayAction::PlayPause => self.toggle_play_or_start(),
                TrayAction::Next => self.play_next(false),
                TrayAction::Previous => self.play_prev(),
                TrayAction::Quit => {
                    self.explicit_quit = true;
                    self.flush_progress_sync_on_exit();
                    self.presence.shutdown();
                    self.audio.disconnect_cast(None, None);
                    self.audio.stop();
                }
            }
        }
    }

    fn paint_backdrop(
        &mut self,
        ctx: &egui::Context,
        now: f64,
        is_playing: bool,
        window_focused: bool,
        current_art_url: Option<&str>,
        now_playing_t: f32,
    ) -> bool {
        if !self.config.enable_backdrop_effects {
            self.backdrop.release_texture();
            self.last_frame_time = now;
            let screen = ctx.content_rect();
            let bg_painter = ctx.layer_painter(egui::LayerId::background());
            let bg_col = if self.config.backdrop_style == BackdropStyle::Oled {
                egui::Color32::BLACK
            } else {
                BG_BASE
            };
            bg_painter.rect_filled(screen, 0.0, bg_col);
            return false;
        }
        let dt = (now - self.last_frame_time).clamp(0.0, 0.1);
        self.last_frame_time = now;

        let animated = self.config.backdrop_style == BackdropStyle::Kawarp
            && is_playing
            && window_focused;
        if animated {
            self.bg_time += dt;
        }

        let palette = self
            .artwork
            .palette_for(current_art_url)
            .unwrap_or_else(ArtworkPalette::idle);

        let screen = ctx.content_rect();
        let bg_painter = ctx.layer_painter(egui::LayerId::background());
        let brightness = self.config.bg_brightness;

        match self.config.backdrop_style {
            BackdropStyle::Kawarp | BackdropStyle::StaticCover => {
                let is_anim = animated;
                self.backdrop.paint(
                    ctx,
                    &bg_painter,
                    screen,
                    palette,
                    self.bg_time,
                    dt,
                    now,
                    is_anim,
                    brightness,
                    now_playing_t,
                )
            }
            BackdropStyle::AmbientGlow => {
                self.backdrop.release_texture();
                ambient_backdrop(&bg_painter, screen, self.accent_color, brightness);
                false
            }
            BackdropStyle::SolidDark => {
                self.backdrop.release_texture();
                bg_painter.rect_filled(screen, 0.0, BG_BASE);
                false
            }
            BackdropStyle::Oled => {
                self.backdrop.release_texture();
                bg_painter.rect_filled(screen, 0.0, egui::Color32::BLACK);
                false
            }
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context, now: f64) -> bool {
        let Some(ref toast) = self.toast else {
            return false;
        };
        let age = now - toast.created_at;
        if age >= TOAST_LIFETIME_SECS {
            self.toast = None;
            return false;
        }
        let fade_in = (age / 0.16).clamp(0.0, 1.0) as f32;
        let fade_out = ((TOAST_LIFETIME_SECS - age) / 0.32).clamp(0.0, 1.0) as f32;
        let alpha = fade_in.min(fade_out);

        let dot_col = match toast.kind {
            ToastKind::Info => self.accent_color,
            ToastKind::Success => GREEN_GO,
            ToastKind::Error => ERROR_RED,
        };

        let screen = ctx.content_rect();
        let over = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("motly_toast"),
        ));
        let max_w = (screen.width() * 0.45).clamp(200.0, 420.0);
        let text_width = max_w - 34.0;
        let font = semibold(12.5);
        let text = display_text::wrapped_display_text(ctx, &toast.message, &font, text_width);
        let mut job = egui::text::LayoutJob::single_section(
            text,
            egui::text::TextFormat::simple(font, with_alpha(TEXT_PRIMARY, alpha)),
        );
        job.wrap.max_width = text_width;
        let galley = ctx.fonts_mut(|f| f.layout_job(job));
        let box_size = galley.size() + egui::vec2(34.0, 18.0);
        let rect = egui::Rect::from_min_size(
            egui::pos2(
                screen.right() - box_size.x - 18.0,
                screen.bottom() - 104.0 - box_size.y,
            ),
            box_size,
        );

        soft_shadow(&over, rect, 12.0, 18.0, 0.45 * alpha);
        over.rect_filled(
            rect,
            egui::CornerRadius::same(12),
            with_alpha(GLASS_MODAL, 0.94 * alpha),
        );
        over.rect_stroke(
            rect,
            egui::CornerRadius::same(12),
            egui::Stroke::new(1.0_f32, with_alpha(dot_col, 0.44 * alpha)),
            egui::StrokeKind::Inside,
        );
        over.circle_filled(
            egui::pos2(rect.left() + 14.0, rect.center().y),
            3.8,
            with_alpha(dot_col, alpha),
        );
        over.galley(
            egui::pos2(rect.left() + 24.0, rect.top() + 9.0),
            galley,
            with_alpha(TEXT_PRIMARY, alpha),
        );

        true
    }
}

impl NativeApp for MotlyApp {
    fn take_hide_request(&mut self) -> bool {
        std::mem::take(&mut self.hide_requested)
    }

    fn should_close_to_tray(&self) -> bool {
        self.config.close_to_tray && self.tray.is_some()
    }

    fn explicit_quit_requested(&self) -> bool {
        self.explicit_quit || self.tray.as_ref().is_some_and(|t| t.quit_requested())
    }

    fn on_hide_to_tray(&mut self, ctx: &egui::Context, _window: &Window) {
        let snap = self.audio.snapshot();
        if snap.has_track {
            self.persist_current_progress(snap.position_secs, snap.duration_secs, false, false, false);
        }
        self.release_idle_ui_resources(ctx);
        if let Some(ref tray) = self.tray {
            tray.hide_now();
        }
    }

    fn on_restore_from_tray(&mut self) {
        if let Some(ref tray) = self.tray {
            tray.mark_shown();
        }
        restore_ui_fonts(
            &self.egui_ctx,
            self.loaded_script_fonts,
            self.config.language.prefers_chinese_font(),
        );
        self.scan_loaded_scripts();
        if let Some(art_url) = self
            .current_track()
            .and_then(|t| t.artwork_url.as_deref().or(t.artist_avatar_url.as_deref()))
            .map(str::to_string)
        {
            self.artwork.prefetch_active_on_restore(
                &self.egui_ctx,
                &art_url,
                self.now_playing_open,
            );
        }
    }

    fn on_minimize_to_taskbar(&mut self, ctx: &egui::Context) {
        self.release_idle_ui_resources(ctx);
        if let Some(ref tray) = self.tray {
            tray.mark_minimized();
        }
    }

    fn on_restore_from_minimize(&mut self) {
        if let Some(ref tray) = self.tray {
            tray.mark_shown();
        }
        restore_ui_fonts(
            &self.egui_ctx,
            self.loaded_script_fonts,
            self.config.language.prefers_chinese_font(),
        );
        self.scan_loaded_scripts();
        if let Some(art_url) = self
            .current_track()
            .and_then(|t| t.artwork_url.as_deref().or(t.artist_avatar_url.as_deref()))
            .map(str::to_string)
        {
            self.artwork.prefetch_active_on_restore(
                &self.egui_ctx,
                &art_url,
                self.now_playing_open,
            );
        }
    }

    fn on_headless_tray_sync(&mut self, track: Option<(&str, &str)>, playing: bool) {
        self.last_media_playing = Some(playing);
        if let Some(ref tray) = self.tray {
            tray.update_now_playing(track, playing);
        }
    }

    fn on_exit(&mut self) {
        self.flush_progress_sync_on_exit();
        self.presence.shutdown();
        self.audio.stop();
        #[cfg(target_os = "macos")]
        crate::platform::macos_app::set_playback_activity(false);
    }

    fn update(&mut self, ctx: &egui::Context, _window: &Window) {
        if self.window_hidden.load(Ordering::Acquire) {
            return;
        }

        // macOS: AppKit throws if the main menu is replaced while it is still
        // inside `applicationDidFinishLaunching`, so the Window menu is added on
        // the first painted frame instead of from the constructor.
        #[cfg(target_os = "macos")]
        if !self.macos_menu_installed {
            self.macos_menu_installed = true;
            crate::platform::macos_app::install_window_menu();
        }

        let now = ctx.input(|i| i.time);
        let window_focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        self.drain_events(ctx);
        if self.hide_requested || self.explicit_quit_requested() {
            return;
        }
        self.artwork.drain_ready(ctx);

        let mut snap = self.audio.snapshot();
        #[cfg(feature = "demo-capture")]
        if let Some(d_snap) = demo::demo_snap_fields() {
            if !snap.has_track {
                snap.has_track = true;
                snap.is_playing = true;
                snap.position_secs = d_snap.position_secs;
                snap.duration_secs = d_snap.duration_secs;
                snap.automix_badge = d_snap.automix_badge;
                snap.ab_loop = d_snap.ab_loop;
                snap.sleep_timer = d_snap.sleep_timer;
            }
        }
        let current_track_cloned = self.current_track().cloned();
        if !snap.has_track {
            if let (Some(resume_s), Some(tr)) = (self.restored_resume_secs, &current_track_cloned) {
                snap.position_secs = resume_s;
                snap.duration_secs = tr.duration_ms as f64 / 1000.0;
            }
        } else if self.config.enable_playback_progress
            && snap.is_playing
            && self.last_progress_checkpoint.elapsed()
                >= Duration::from_secs(PERIODIC_CHECKPOINT_SECS)
        {
            self.last_progress_checkpoint = Instant::now();
            if (snap.position_secs - self.last_checkpoint_pos_secs).abs()
                >= PERIODIC_CHECKPOINT_MIN_DELTA_SECS
            {
                self.last_checkpoint_pos_secs = snap.position_secs;
                self.persist_current_progress(
                    snap.position_secs,
                    snap.duration_secs,
                    false,
                    false,
                    false,
                );
            }
        }
        let _frame_progress_guard = FrameProgressGuard::enter(
            self.config
                .enable_playback_progress
                .then(|| self.progress.clone()),
        );

        if snap.has_track && self.last_media_playing != Some(snap.is_playing) {
            self.last_media_playing = Some(snap.is_playing);
            self.media.set_playback(snap.is_playing, snap.position_secs);
        }
        if let Some(ref tray) = self.tray {
            let cur_id = current_track_cloned.as_ref().map(|t| t.id);
            if self.last_tray_state != Some((cur_id, snap.is_playing)) {
                self.last_tray_state = Some((cur_id, snap.is_playing));
                let meta = current_track_cloned
                    .as_ref()
                    .map(|t| (t.title.as_str(), t.artist.as_str()));
                tray.update_now_playing(meta, snap.is_playing);
            }
        }

        // Smooth converging cover-art accent & glass tint
        let art_url = current_track_cloned
            .as_ref()
            .and_then(|t| t.artwork_url.as_deref());
        let extracted = self.artwork.accent_for(art_url);
        let target_accent = resolve_accent(self.config.accent_mode, extracted);
        let accent_shifting = self.accent_color != target_accent;
        if accent_shifting {
            self.accent_color = lerp_color(self.accent_color, target_accent, 0.14);
        }
        let target_dom = self
            .artwork
            .palette_for(art_url)
            .map(|p| p.dominant)
            .unwrap_or(self.accent_color);
        if self.dominant_tint != target_dom {
            if !self.config.enable_backdrop_effects {
                self.dominant_tint = target_dom;
            } else {
                self.dominant_tint = lerp_color(self.dominant_tint, target_dom, 0.14);
            }
        }

        // Global keyboard shortcuts when no text input holds focus.
        //
        // `Modifiers::command` is the platform-idiomatic primary modifier: Control on
        // Windows/Linux, Command on macOS. Using it keeps the Windows/Linux bindings
        // byte-for-byte identical while making every shortcut a ⌘-shortcut on macOS.
        set_active_theme(self.config.theme_preset);
        set_backdrop_effects_enabled(self.config.enable_backdrop_effects);
        // `⌘M` belongs to the standard Window ▸ Minimize item on macOS, so the
        // floating miniplayer uses `⇧⌘M` there to avoid an AppKit key-equivalent clash.
        let miniplayer_chord = |m: &egui::Modifiers| {
            m.command && if cfg!(target_os = "macos") { m.shift } else { true }
        };
        if !ctx.wants_keyboard_input() {
            if (self.config.enable_miniplayer
                && ctx.input(|i| miniplayer_chord(&i.modifiers) && i.key_pressed(egui::Key::M)))
                || (self.miniplayer_mode && ctx.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                self.toggle_miniplayer(ctx);
            } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if self.shortcuts_open {
                    self.shortcuts_open = false;
                } else if self.cast_popover_open {
                    self.close_cast_popover();
                } else if self.quick_audio_open {
                    self.quick_audio_open = false;
                } else if self.queue_drawer_open {
                    self.queue_drawer_open = false;
                } else if self.now_playing_open {
                    self.now_playing_open = false;
                }
            } else if ctx.input(|i| {
                i.key_pressed(egui::Key::Questionmark)
                    || (i.modifiers.command && i.key_pressed(egui::Key::Slash))
            }) {
                self.shortcuts_open = !self.shortcuts_open;
            } else if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.toggle_play_or_start();
            } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::ArrowRight)) {
                self.play_next(false);
            } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::ArrowLeft)) {
                self.play_prev();
            } else if ctx.input(|i| {
                (!i.modifiers.command && !i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight))
                    || (!i.modifiers.any() && i.key_pressed(egui::Key::L))
            }) {
                let dur = current_track_cloned
                    .as_ref()
                    .map(|t| t.duration_ms as f64 / 1000.0)
                    .unwrap_or(snap.duration_secs)
                    .max(snap.duration_secs);
                if snap.has_track && dur > 0.0 {
                    let target = (snap.position_secs + 5.0).clamp(0.0, dur);
                    self.seek_to(target, snap.is_playing);
                }
            } else if ctx.input(|i| {
                (!i.modifiers.command && !i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft))
                    || (!i.modifiers.any() && i.key_pressed(egui::Key::J))
            }) {
                if snap.has_track {
                    let target = (snap.position_secs - 5.0).max(0.0);
                    self.seek_to(target, snap.is_playing);
                }
            } else if ctx.input(|i| !i.modifiers.any() && i.key_pressed(egui::Key::M)) {
                if self.config.volume > 0.001 {
                    self.muted_restore = Some(self.config.volume);
                    self.config.volume = 0.0;
                } else {
                    self.config.volume = self.muted_restore.take().unwrap_or(0.8);
                }
                self.audio.set_volume(self.config.volume);
                self.save_config();
            } else if ctx.input(|i| {
                i.modifiers.command && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
            }) {
                self.ui_zoom = (self.ui_zoom + 0.1).clamp(0.75, 1.5);
                ctx.set_zoom_factor(self.ui_zoom);
            } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Minus)) {
                self.ui_zoom = (self.ui_zoom - 0.1).clamp(0.75, 1.5);
                ctx.set_zoom_factor(self.ui_zoom);
            } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Num0)) {
                self.ui_zoom = 1.0;
                ctx.set_zoom_factor(1.0);
            }

            if let Some(pasted_url) = ctx.input(|i| {
                i.events.iter().find_map(|ev| match ev {
                    egui::Event::Paste(s) if is_soundcloud_url(s) => Some(s.trim().to_string()),
                    _ => None,
                })
            }) {
                self.resolve_and_open_url(ctx, pasted_url);
            }
        }

        // Compact Floating Miniplayer Mode (Card + Winamp Windowshade strip)
        if self.miniplayer_mode {
            let _ = self.paint_backdrop(ctx, now, snap.is_playing, window_focused, art_url, 0.0);
            let mini_action = render_miniplayer(
                ctx,
                MiniplayerProps {
                    artwork: &mut self.artwork,
                    current_track: current_track_cloned.as_ref(),
                    snap: &snap,
                    volume: self.config.volume,
                    layout: self.miniplayer_layout,
                    accent: self.accent_color,
                    dominant_tint: self.dominant_tint,
                    lang: self.config.language,
                },
            );
            if mini_action.toggle_play {
                self.toggle_play_or_start();
            }
            if mini_action.next {
                self.play_next(false);
            }
            if mini_action.prev {
                self.play_prev();
            }
            if let Some(secs) = mini_action.seek_secs {
                self.seek_to(secs, snap.is_playing);
            }
            if let Some(vol) = mini_action.volume_changed {
                self.config.volume = vol;
                if vol > 0.0 {
                    self.muted_restore = None;
                }
                self.audio.set_volume(vol);
                self.save_config();
            }
            if let Some((tid, liked)) = mini_action.toggle_like {
                self.toggle_like(ctx, tid, liked);
            }
            if mini_action.toggle_shade {
                self.toggle_miniplayer_shade(ctx);
            }
            if mini_action.exit_miniplayer {
                self.toggle_miniplayer(ctx);
            }
            if snap.is_playing {
                ctx.request_repaint_after(Duration::from_millis(if window_focused {
                    250
                } else {
                    1000
                }));
            }
            return;
        }

        // Frameless 8-way resize edges
        handle_resize_edges(ctx, self.frameless);

        // Animated slide-up Now Playing sheet progress (0.0 -> 1.0 over 260ms)
        let now_playing_t = ease_out_cubic(anim_bool(
            ctx,
            egui::Id::new("motly_np_sheet"),
            self.now_playing_open,
            0.26,
        ));
        let sheet_animating = now_playing_t > 0.01 && now_playing_t < 0.99;

        // ── 1. Moving Cover-Color Backdrop (64×48 CPU plasma, zero GLSL bloat) ─
        let crossfading = self.paint_backdrop(
            ctx,
            now,
            snap.is_playing,
            window_focused,
            art_url,
            now_playing_t,
        );

        // ── 2. Floating Pill Liquid Glass Player Dock (Bottom) ───────────────
        let eq_or_speed = (self.config.enable_eq && self.audio.eq_active())
            || (self.config.enable_normalization && self.config.normalize_volume)
            || (self.config.enable_speed_pitch
                && ((self.config.playback_speed - 1.0).abs() > 0.01
                    || self.config.playback_pitch.abs() > 0.05));
        let cast_state = self.audio.cast_state();
        let cast_connected_name = match &cast_state {
            CastConnectionState::Connected { device } => Some(device.name.clone()),
            CastConnectionState::Connecting { device_name, .. } => Some(device_name.clone()),
            CastConnectionState::Disconnected => None,
        };
        let bar_action = render_player_bar(
            ctx,
            PlayerBarProps {
                artwork: &mut self.artwork,
                current_track: current_track_cloned.as_ref(),
                snap: &snap,
                quality: self.current_quality,
                buffering: self.is_buffering,
                shuffle: self.shuffle,
                repeat: self.repeat,
                eq_or_speed_active: eq_or_speed,
                now_playing_open: self.now_playing_open,
                lyrics_open: self.now_playing_open && self.show_lyrics,
                queue_open: !self.now_playing_open && self.active_tab == NavTab::Queue,
                quick_audio_open: self.quick_audio_open,
                queue_drawer_open: self.queue_drawer_open,
                cast_popover_open: self.cast_popover_open,
                cast_connected_name: cast_connected_name.as_deref(),
                sleep_timer_active: snap.sleep_timer.is_some(),
                show_remaining_time: &mut self.config.show_remaining_time,
                enable_lyrics: self.config.enable_lyrics,
                enable_miniplayer: self.config.enable_miniplayer,
                enable_wifi_cast: self.config.enable_wifi_cast,
                drag_seek: &mut self.drag_seek_secs,
                volume: &mut self.config.volume,
                muted_restore: &mut self.muted_restore,
                accent: self.accent_color,
                dominant_tint: self.dominant_tint,
                time: now,
                lang: self.config.language,
            },
        );

        if bar_action.toggle_play {
            self.toggle_play_or_start();
        }
        if bar_action.next {
            self.play_next(false);
        }
        if bar_action.prev {
            self.play_prev();
        }
        if bar_action.toggle_shuffle {
            self.shuffle = !self.shuffle;
            if self.shuffle {
                self.shuffle_upcoming_queue();
                let msg = tr(self.config.language).toast_queue_shuffled;
                self.show_toast(ctx, ToastKind::Info, msg);
            }
        }
        if bar_action.cycle_repeat {
            self.repeat = self.repeat.next();
            self.sync_headless();
            let lbl = self.repeat.label(self.config.language);
            self.show_toast(ctx, ToastKind::Info, lbl);
        }
        if let Some(secs) = bar_action.seek_secs {
            self.seek_to(secs, snap.is_playing);
        }
        if let Some(vol) = bar_action.volume_changed {
            self.audio.set_volume(vol);
        }
        if bar_action.volume_committed.is_some() {
            self.save_config();
        }
        if let Some((tid, liked)) = bar_action.toggle_like {
            self.toggle_like(ctx, tid, liked);
        }
        if bar_action.toggle_now_playing {
            self.now_playing_open = !self.now_playing_open;
        }
        if bar_action.toggle_lyrics && self.config.enable_lyrics {
            if self.now_playing_open && self.show_lyrics {
                self.now_playing_open = false;
            } else {
                self.now_playing_open = true;
                self.show_lyrics = true;
                self.trigger_lyrics();
            }
        }
        if bar_action.toggle_miniplayer {
            self.toggle_miniplayer(ctx);
        }
        if bar_action.toggle_queue_drawer {
            self.queue_drawer_open = !self.queue_drawer_open;
            if self.queue_drawer_open {
                self.quick_audio_open = false;
                self.close_cast_popover();
            }
        }
        if bar_action.toggle_quick_audio {
            self.quick_audio_open = !self.quick_audio_open;
            if self.quick_audio_open {
                self.queue_drawer_open = false;
                self.close_cast_popover();
            }
        }
        if bar_action.toggle_cast_popover && self.config.enable_wifi_cast {
            if self.cast_popover_open {
                self.close_cast_popover();
            } else {
                self.cast_popover_open = true;
                self.quick_audio_open = false;
                self.queue_drawer_open = false;
                if self.cast_devices.is_empty() || !self.cast_scan_busy {
                    self.start_cast_scan();
                }
            }
        }
        if bar_action.time_mode_toggled {
            self.save_config();
        }
        if let Some(aid) = bar_action.open_artist {
            self.open_profile(aid, false);
        }

        // ── 3. Floating Rounded Liquid Glass Sidebar ─────────────────────────
        let sidebar_hidden = now_playing_t >= 0.98;
        if !sidebar_hidden {
            let page_before_sidebar = ReturnPage {
                tab: self.active_tab,
                now_playing_open: self.now_playing_open,
                profile_view_open: self.profile_view_open,
            };
            let sidebar_update = self.available_update.as_ref().filter(|u| {
                self.config.dismissed_update_tag.as_deref() != Some(u.tag.as_str())
            });
            let side_action = render_sidebar(
                ctx,
                SidebarProps {
                    active_tab: &mut self.active_tab,
                    now_playing_open: self.now_playing_open,
                    collapsed: &mut self.config.sidebar_collapsed,
                    artwork: &mut self.artwork,
                    playlists: &self.playlists,
                    selected_playlist_id: self.selected_playlist_id,
                    likes_count: self.likes_tracks.len(),
                    queue_count: self.queue.len(),
                    accent: self.accent_color,
                    dominant_tint: self.dominant_tint,
                    opacity_mul: 1.0 - now_playing_t,
                    frameless: self.frameless,
                    enable_discover: self.config.enable_discover,
                    enable_following_feed: self.config.enable_following_feed,
                    available_update: sidebar_update,
                    lang: self.config.language,
                },
            );
            if let Some(tab) = side_action.tab_clicked {
                if tab == NavTab::Settings && page_before_sidebar.tab != NavTab::Settings {
                    self.return_page = Some(page_before_sidebar);
                } else if tab != NavTab::Settings {
                    self.return_page = None;
                }
                self.now_playing_open = false;
                let was_profile = self.profile_view_open;
                self.profile_view_open = false;
                if tab != NavTab::Settings {
                    self.clear_profile_state();
                }
                let left_discover =
                    page_before_sidebar.tab == NavTab::Discover && tab != NavTab::Discover;
                let left_following =
                    page_before_sidebar.tab == NavTab::Following && tab != NavTab::Following;
                if left_discover {
                    self.discover_tracks.clear();
                    self.discover_tracks.shrink_to_fit();
                    self.discover_playlists.clear();
                    self.discover_playlists.shrink_to_fit();
                    self.selected_discover_playlist = None;
                }
                if left_following {
                    self.clear_feed_state();
                }
                if was_profile || left_discover || left_following {
                    #[cfg(not(target_os = "windows"))]
                    crate::platform::trim_process_memory();
                }
                if tab == NavTab::Discover
                    && self.discover_tracks.is_empty()
                    && !self.discover_busy
                {
                    self.trigger_discover();
                } else if tab == NavTab::Following
                    && self.config.enable_following_feed
                    && self.user.is_some()
                    && self.feed_items.is_empty()
                    && !self.feed_busy
                {
                    self.trigger_following_feed(false);
                } else if tab == NavTab::Search
                    && self.search_results.is_empty()
                    && self.search_users.is_empty()
                    && !self.search_query.trim().is_empty()
                    && !self.search_busy
                {
                    self.trigger_search(self.search_query.clone(), false);
                } else if tab == NavTab::Playlists {
                    self.selected_playlist_id = None;
                } else if tab == NavTab::Settings {
                    self.output_devices = list_output_devices();
                    let (b, c) = self.audio.cache_stats();
                    self.cache_bytes = b;
                    self.cache_tracks = c;
                }
            }
            if let Some(pid) = side_action.open_playlist {
                self.profile_view_open = false;
                self.clear_profile_state();
                if self.active_tab == NavTab::Following {
                    self.clear_feed_state();
                }
                self.trigger_playlist_tracks(pid, true);
            }
            if side_action.collapsed_changed {
                self.save_config();
            }
            if let Some(url) = side_action.open_update_url {
                let _ = webbrowser::open(&url);
            }
            if let Some(tag) = side_action.dismiss_update_tag {
                self.config.dismissed_update_tag = Some(tag);
                self.save_config();
            }
        }

        // ── 4. Floating Rounded Liquid Glass Main Stage / Now Playing ────────
        let selected_pl = self
            .selected_playlist_id
            .and_then(|id| self.playlists.iter().find(|p| p.id == id));
        let can_delete_selected_playlist = self
            .selected_playlist_id
            .is_some_and(|id| self.imported_playlists.iter().any(|p| p.id == id));

        let main_action = render_main_view(
            ctx,
            MainViewProps {
                active_tab: self.active_tab,
                settings_tab: &mut self.settings_tab,
                browser_tab: &mut self.login_browser_tab,
                show_token: &mut self.show_token_plain,
                now_playing_open: self.now_playing_open,
                config: &mut self.config,
                artwork: &mut self.artwork,
                user: self.user.as_ref(),
                token_input: &mut self.token_input,
                eq_preset_name: &mut self.eq_preset_name,
                auth_busy: self.auth_busy,
                auth_error: self.auth_error.as_deref(),
                oauth_waiting_url: self.oauth_waiting_url.as_deref(),
                oauth_waiting_host: self.oauth_waiting_host.as_deref(),
                has_session_auth: self.has_session_auth,
                discord_id_input: &mut self.discord_id_input,
                output_devices: &self.output_devices,
                cache_bytes: self.cache_bytes,
                cache_tracks: self.cache_tracks,
                cfg_path: &self.cfg_path_str,
                cache_path: &self.cache_dir_str,
                crash_log_path: &self.crash_log_path_str,
                current_track: current_track_cloned.as_ref(),
                current_quality: self.current_quality,
                is_playing: snap.is_playing,
                position_secs: snap.position_secs,
                show_lyrics: &mut self.show_lyrics,
                lyrics: self.lyrics.as_ref(),
                lyrics_busy: self.lyrics_busy,
                lyrics_error: self.lyrics_error.as_deref(),
                discover_kind: &mut self.discover_kind,
                discover_genre: &mut self.discover_genre,
                discover_tracks: &self.discover_tracks,
                discover_playlists: &self.discover_playlists,
                selected_discover_playlist: self.selected_discover_playlist.as_ref(),
                discover_busy: self.discover_busy,
                discover_error: self.discover_error.as_deref(),
                feed_items: &self.feed_items,
                feed_filter: &mut self.feed_filter,
                feed_has_more: self.feed_next_href.is_some()
                    && self.feed_items.len() < MAX_FEED_ITEMS,
                feed_busy: self.feed_busy,
                feed_error: self.feed_error.as_deref(),
                import_open: &mut self.import_open,
                import_input: &mut self.import_input,
                import_name: &mut self.import_name,
                import_busy: self.import_busy,
                import_progress: self.import_progress,
                import_error: self.import_error.as_deref(),
                search_query: &mut self.search_query,
                search_mode: &mut self.search_mode,
                search_results: &self.search_results,
                search_has_more: self.search_has_more,
                search_users: &self.search_users,
                search_users_has_more: self.search_users_has_more,
                search_busy: self.search_busy,
                search_error: self.search_error.as_deref(),
                profile_view_open: self.profile_view_open,
                active_profile: self.active_profile.as_ref(),
                profile_tab: &mut self.profile_tab,
                profile_popular: &self.profile_popular,
                profile_tracks: &self.profile_tracks,
                profile_tracks_has_more: self.profile_tracks_next.is_some(),
                profile_tracks_busy: self.profile_tracks_busy,
                profile_playlists: &self.profile_playlists,
                profile_selected_playlist: self.profile_selected_playlist.as_ref(),
                profile_likes: &self.profile_likes,
                profile_likes_has_more: self.profile_likes_next.is_some(),
                profile_likes_busy: self.profile_likes_busy,
                profile_busy: self.profile_busy,
                profile_follow_busy: self.profile_follow_busy,
                profile_error: self.profile_error.as_deref(),
                likes_tracks: &self.likes_tracks,
                likes_rev: self.likes_rev,
                likes_filter: &mut self.likes_filter,
                likes_filtered_cache: &mut self.likes_filtered_cache,
                likes_has_more: self.likes_next_href.is_some(),
                likes_busy: self.likes_busy,
                likes_error: self.likes_error.as_deref(),
                playlists: &self.playlists,
                selected_playlist: selected_pl,
                can_delete_selected_playlist,
                playlists_busy: self.playlists_busy,
                playlists_error: self.playlists_error.as_deref(),
                queue: &self.queue,
                queue_index: self.queue_index,
                recent_history: &self.recent_history,
                queue_page_recent: &mut self.queue_page_recent_tab,
                available_update: self.available_update.as_ref(),
                update_check_busy: self.update_check_busy,
                update_status_msg: self.update_status_msg.as_deref(),
                accent: self.accent_color,
                dominant_tint: self.dominant_tint,
                now_playing_t,
                sidebar_hidden,
                time: now,
                frameless: self.frameless,
            },
        );

        // Handle main view actions
        if main_action.refresh_discover {
            self.trigger_discover();
        }
        if main_action.refresh_feed {
            self.trigger_following_feed(false);
        }
        if main_action.load_more_feed {
            self.trigger_following_feed(true);
        }
        if let Some(pl) = main_action.open_discover_playlist {
            let pid = pl.id;
            let need_fetch = pl.tracks.len() < pl.track_count || pl.tracks.is_empty();
            self.selected_discover_playlist = Some(pl);
            if need_fetch {
                self.playlists_busy = true;
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if let Some(pl) = main_action.play_discover_playlist {
            if !pl.tracks.is_empty() && pl.tracks.len() >= pl.track_count.min(10) {
                self.queue = pl.tracks;
                self.play_queue_at(0);
            } else {
                let pid = pl.id;
                self.pending_play_playlist_id = Some(pid);
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if main_action.close_discover_playlist {
            self.selected_discover_playlist = None;
        }
        if let Some((raw_input, custom_name)) = main_action.start_import_playlist {
            self.trigger_import_playlist(raw_input, custom_name);
        }
        if let Some(q) = main_action.submit_search {
            self.trigger_search(q, false);
        }
        if main_action.clear_search {
            self.clear_search_state();
        }
        if main_action.search_mode_changed {
            let typed = self.search_query.trim().to_string();
            let q = if !typed.is_empty() {
                typed
            } else {
                match self.search_mode {
                    SearchMode::Tracks => self.search_users_query.clone(),
                    SearchMode::Users => self.search_tracks_query.clone(),
                }
            };
            let loaded_for_target = match self.search_mode {
                SearchMode::Tracks => &self.search_tracks_query,
                SearchMode::Users => &self.search_users_query,
            };
            if should_fetch_search_tab(&q, loaded_for_target) {
                self.trigger_search(q, false);
            }
        }
        if main_action.load_more_search {
            let committed = match self.search_mode {
                SearchMode::Tracks => &self.search_tracks_query,
                SearchMode::Users => &self.search_users_query,
            };
            let q = if !committed.trim().is_empty() {
                committed.clone()
            } else {
                self.search_query.clone()
            };
            self.trigger_search(q, true);
        }
        if let Some((idx, list)) = main_action
            .play_track_in_list
            .or(main_action.profile.play_track_in_list)
        {
            // When picking a single song from Search results, queue only that song and
            // auto-populate SoundCloud Related Tracks ("Track Radio") instead of 25 search duplicates.
            // When playing from the Search landing Recently Played list (`search_results.is_empty()`),
            // queue the full Recently Played list normally.
            if !self.profile_view_open
                && self.active_tab == NavTab::Search
                && !self.search_results.is_empty()
            {
                if let Some(track) = list.get(idx).cloned() {
                    let seed_id = track.id;
                    self.queue = vec![track];
                    self.play_queue_at(0);
                    self.trigger_related_radio(seed_id);
                }
            } else {
                self.queue = list;
                self.play_queue_at(idx);
            }
        }
        if let Some(list) = main_action.play_all_list {
            if !list.is_empty() {
                self.queue = list;
                self.play_queue_at_opts(0, false);
            }
        }
        if let Some(list) = main_action
            .play_shuffled_list
            .or(main_action.profile.play_shuffled_list)
        {
            if !list.is_empty() {
                self.queue = list;
                self.queue_index = None;
                self.shuffle = true;
                self.shuffle_upcoming_queue();
                self.play_queue_at_opts(0, false);
            }
        }
        if let Some(idx) = main_action
            .play_queue_index
            .or(main_action.now_playing.play_queue_index)
        {
            self.play_queue_at(idx);
        }
        if let Some(idx) = main_action
            .remove_queue_index
            .or(main_action.now_playing.remove_queue_index)
        {
            self.remove_queue_at(idx);
        }
        if let Some((idx, delta)) = main_action
            .move_queue_item
            .or(main_action.now_playing.move_queue_item)
        {
            self.move_queue_item(idx, delta);
        }
        if main_action.shuffle_queue || main_action.now_playing.shuffle_queue {
            self.shuffle = true;
            self.shuffle_upcoming_queue();
            let msg = tr(self.config.language).toast_queue_shuffled;
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if main_action.clear_queue || main_action.now_playing.clear_queue {
            self.clear_queue_and_stop();
        }
        if main_action.clear_recent_history {
            self.recent_history.clear();
            let _ = save_recent_history(&self.cfg_path, &self.recent_history);
        }
        if let Some(track) = main_action
            .play_next_track
            .or(main_action.now_playing.play_next_track)
            .or(main_action.profile.play_next_track)
        {
            self.play_next_in_queue(ctx, track);
        }
        if let Some(track) = main_action
            .enqueue_track
            .or(main_action.profile.enqueue_track)
        {
            self.enqueue_track_with_toast(ctx, track);
        }
        if let Some((tid, liked)) = main_action
            .toggle_like
            .or(main_action.now_playing.toggle_like)
            .or(main_action.profile.toggle_like)
        {
            self.toggle_like(ctx, tid, liked);
        }
        if main_action.load_more_likes {
            self.trigger_likes(true);
        }
        if main_action.refresh_likes {
            self.trigger_likes(false);
        }
        if let Some(pid) = main_action.open_playlist {
            self.trigger_playlist_tracks(pid, true);
        }
        if let Some(pid) = main_action.play_playlist {
            let loaded = self
                .playlists
                .iter()
                .find(|p| p.id == pid)
                .map(|p| p.tracks.clone())
                .unwrap_or_default();
            if !loaded.is_empty() {
                self.queue = loaded;
                self.play_queue_at_opts(0, false);
            } else {
                self.pending_play_playlist_id = Some(pid);
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if let Some(pid) = main_action.delete_imported_playlist {
            self.imported_playlists.retain(|p| p.id != pid);
            self.playlists.retain(|p| p.id != pid);
            if self.selected_playlist_id == Some(pid) {
                self.selected_playlist_id = None;
            }
            if let Err(e) = save_imported_playlists(&self.cfg_path, &self.imported_playlists) {
                let warn = format!(
                    "{} ({e})",
                    tr(self.config.language).toast_import_save_failed
                );
                self.show_toast(ctx, ToastKind::Error, warn);
            } else {
                let msg = tr(self.config.language).toast_playlist_deleted;
                self.show_toast(ctx, ToastKind::Info, msg);
            }
        }
        if main_action.close_playlist {
            self.selected_playlist_id = None;
        }
        if main_action.refresh_playlists {
            self.trigger_playlists();
        }
        if main_action.open_account_settings {
            self.toggle_settings(SettingsTab::Account);
        }
        if main_action.toggle_miniplayer {
            self.toggle_miniplayer(ctx);
        }
        if main_action.start_browser_oauth {
            self.enter_settings(SettingsTab::Account);
            self.login_browser_tab = LoginBrowserTab::ChromiumAndAll;
            self.start_browser_oauth(ctx);
        }
        if let Some(aid) = main_action
            .open_artist
            .or(main_action.now_playing.open_artist)
            .or(main_action.profile.open_artist)
        {
            self.open_profile(aid, false);
        }
        if main_action.profile.back {
            self.profile_view_open = false;
            self.clear_profile_state();
        }
        if main_action.profile.refresh {
            if let Some(uid) = self.active_profile.as_ref().map(|p| p.id) {
                self.open_profile(uid, true);
            }
        }
        if let Some((uid, follow)) = main_action.profile.toggle_follow {
            self.toggle_follow_profile(ctx, uid, follow);
        }
        if main_action.profile.switch_to_likes {
            self.load_profile_likes(false);
        }
        if main_action.profile.load_more_tracks {
            self.load_more_profile_tracks();
        }
        if main_action.profile.load_more_likes {
            self.load_profile_likes(true);
        }
        if let Some(pl) = main_action.profile.open_playlist {
            let pid = pl.id;
            let need_fetch = pl.tracks.is_empty();
            self.profile_selected_playlist = Some(pl);
            if need_fetch {
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if let Some(pl) = main_action.profile.play_playlist {
            if !pl.tracks.is_empty() {
                self.queue = pl.tracks;
                self.play_queue_at(0);
            } else {
                let pid = pl.id;
                self.pending_play_playlist_id = Some(pid);
                self.trigger_playlist_tracks(pid, false);
            }
        }
        if main_action.profile.close_playlist {
            self.profile_selected_playlist = None;
        }
        if let Some(url) = main_action.profile.open_external {
            let _ = webbrowser::open(&url);
        }
        if main_action.now_playing.close {
            self.now_playing_open = false;
        }
        if let Some(secs) = main_action.now_playing.seek_secs {
            self.seek_to(secs, snap.is_playing);
        }
        if main_action.now_playing.fetch_lyrics {
            self.trigger_lyrics();
        }
        if main_action.now_playing.start_radio {
            if let Some(tid) = self.current_track().map(|t| t.id) {
                if !self.radio_busy {
                    self.trigger_related_radio(tid);
                    let msg = tr(self.config.language).radio_loading;
                    self.show_toast(ctx, ToastKind::Info, msg);
                }
            }
        }
        if let Some(url) = main_action
            .copy_track_link
            .or(main_action.now_playing.copy_link)
            .or(main_action.profile.copy_track_link)
        {
            self.copy_track_url(ctx, url);
        }

        // Handle Settings actions
        let st = main_action.settings;
        if st.eq_changed && self.config.enable_eq {
            self.audio.set_eq(
                self.config.eq_enabled,
                &self.config.eq_gains,
                self.config.eq_no_clip,
            );
        }
        if let Some(spd) = st.speed_changed {
            if self.config.enable_speed_pitch {
                self.audio.set_speed(spd);
            }
        }
        if let Some(pitch) = st.pitch_changed {
            if self.config.enable_speed_pitch {
                self.audio.set_pitch_semitones(pitch);
            }
        }
        if st.transition_changed && self.config.enable_transitions {
            self.audio
                .set_transition_config(self.config.transition_mode, self.config.transition_secs);
            self.sync_headless();
        }
        if let Some(norm) = st.normalize_changed {
            self.audio
                .set_normalize_volume(self.config.enable_normalization && norm);
        }
        if let Some(dev) = st.output_device_changed {
            let label = dev
                .as_deref()
                .unwrap_or(tr(self.config.language).system_default)
                .to_string();
            self.audio.set_output_device(dev);
            let msg = audio_output_toast(self.config.language, &label);
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if st.refresh_devices {
            self.output_devices = list_output_devices();
        }
        if st.clear_cache {
            match self.audio.clear_cache() {
                Ok(n) => {
                    let (b, c) = self.audio.cache_stats();
                    self.cache_bytes = b;
                    self.cache_tracks = c;
                    let msg = cleared_cache_toast(self.config.language, n);
                    self.show_toast(ctx, ToastKind::Success, msg);
                }
                Err(e) => self.show_toast(ctx, ToastKind::Error, e),
            }
        }
        if st.cache_limit_changed {
            self.audio.enforce_cache_limit(self.config.audio_cache_limit_mb);
            let (b, c) = self.audio.cache_stats();
            self.cache_bytes = b;
            self.cache_tracks = c;
        }
        if st.refresh_cache_stats {
            let (b, c) = self.audio.cache_stats();
            self.cache_bytes = b;
            self.cache_tracks = c;
        }
        if st.start_browser_oauth {
            self.start_browser_oauth(ctx);
        }
        if st.cancel_browser_oauth {
            self.cancel_browser_oauth(ctx);
        }
        if st.import_browser_cookie {
            self.import_browser_cookie();
        }
        if let Some(url) = st.open_external_url {
            let _ = webbrowser::open(&url);
        }
        if let Some(text) = st.copy_text {
            ctx.copy_text(text);
            let msg = tr(self.config.language).toast_link_copied;
            self.show_toast(ctx, ToastKind::Success, msg);
        }
        if let Some(uid) = st.view_my_profile {
            self.open_profile(uid, false);
        }
        if let Some(tok) = st.sign_in_token {
            self.sign_in_with_token(&tok);
        }
        if st.logout {
            self.logout(ctx);
        }
        if st.refresh_library {
            self.trigger_likes(false);
            self.trigger_playlists();
            let msg = tr(self.config.language).toast_syncing_library;
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if st.language_changed {
            if let Some(ref tray) = self.tray {
                tray.set_language(self.config.language);
            }
            self.sync_language_fonts(ctx);
        }
        if st.eq_preset_saved {
            let s = tr(self.config.language);
            self.show_toast(ctx, ToastKind::Success, s.eq_preset_saved);
        }
        if st.eq_preset_deleted {
            let s = tr(self.config.language);
            self.show_toast(ctx, ToastKind::Info, s.eq_preset_deleted);
        }
        if st.eq_preset_name_taken {
            let s = tr(self.config.language);
            self.show_toast(ctx, ToastKind::Error, s.eq_preset_name_taken);
        }
        if st.features_changed {
            self.apply_feature_flags(ctx, st.trim_ram_now);
        }
        if st.ultra_lite_toast {
            let msg = tr(self.config.language).toast_ultra_lite_on;
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if st.features_restored_toast {
            let msg = tr(self.config.language).toast_features_restored;
            self.show_toast(ctx, ToastKind::Success, msg);
        }
        if st.open_shortcuts {
            self.shortcuts_open = true;
        }
        if st.check_for_updates {
            self.trigger_update_check(true);
        }
        if st.save_discord_id {
            let trimmed = self.discord_id_input.trim();
            if trimmed.is_empty() || trimmed == DEFAULT_DISCORD_APP_ID {
                self.config.discord_client_id = None;
                self.discord_id_input.clear();
                self.save_config();
                self.presence.sync_config(&self.config);
                let msg = tr(self.config.language).discord_id_saved_toast;
                self.show_toast(ctx, ToastKind::Success, msg);
            } else if is_valid_discord_id(trimmed) {
                let norm = normalize_discord_id(Some(trimmed));
                self.config.discord_client_id = Some(norm.clone());
                self.discord_id_input = norm;
                self.save_config();
                self.presence.sync_config(&self.config);
                let msg = tr(self.config.language).discord_id_saved_toast;
                self.show_toast(ctx, ToastKind::Success, msg);
            } else {
                let msg = tr(self.config.language).discord_id_invalid_toast;
                self.show_toast(ctx, ToastKind::Error, msg);
            }
        }
        if st.reset_discord_id {
            self.config.discord_client_id = None;
            self.discord_id_input.clear();
            self.save_config();
            self.presence.sync_config(&self.config);
            let msg = tr(self.config.language).discord_id_saved_toast;
            self.show_toast(ctx, ToastKind::Info, msg);
        }
        if st.config_changed {
            self.save_config();
            self.presence.sync_config(&self.config);
            self.sync_headless();
        }

        if !self.now_playing_open && now_playing_t <= 0.01 {
            self.artwork.release_hero();
        }
        if !self.show_lyrics && self.lyrics.is_some() {
            self.lyrics = None;
            self.lyrics_error = None;
        }

        // ── 4.5 Floating Zero-Texture Liquid Glass Overlays ──────────────────
        if self.quick_audio_open {
            let qa = render_quick_audio_popover(
                ctx,
                QuickAudioProps {
                    config: &mut self.config,
                    sleep_timer: snap.sleep_timer,
                    ab_loop: snap.ab_loop,
                    has_track: snap.has_track,
                    accent: self.accent_color,
                    dominant_tint: self.dominant_tint,
                },
            );
            if qa.eq_changed && self.config.enable_eq {
                self.audio.set_eq(
                    self.config.eq_enabled,
                    &self.config.eq_gains,
                    self.config.eq_no_clip,
                );
            }
            if let Some(spd) = qa.speed_changed {
                if self.config.enable_speed_pitch {
                    self.audio.set_speed(spd);
                }
            }
            if qa.transition_changed && self.config.enable_transitions {
                self.audio
                    .set_transition_config(self.config.transition_mode, self.config.transition_secs);
                self.sync_headless();
            }
            if let Some(norm) = qa.normalize_changed {
                self.audio
                    .set_normalize_volume(self.config.enable_normalization && norm);
            }
            if let Some(mins) = qa.set_sleep_mins {
                if mins == 0 {
                    self.audio.clear_sleep_timer();
                } else {
                    self.audio.set_sleep_timer_mins(mins);
                }
            }
            if qa.set_sleep_end_of_track {
                self.audio.set_sleep_timer_end_of_track();
            }
            if qa.cycle_ab_loop {
                self.audio.cycle_ab_loop(snap.position_secs);
            }
            if qa.clear_ab_loop {
                self.audio.clear_ab_loop();
            }
            if qa.open_full_settings {
                self.quick_audio_open = false;
                let target_tab = if self.config.enable_eq {
                    SettingsTab::Equalizer
                } else {
                    SettingsTab::Audio
                };
                if self.active_tab != NavTab::Settings
                    || self.now_playing_open
                    || self.profile_view_open
                {
                    self.enter_settings(target_tab);
                } else {
                    self.settings_tab = target_tab;
                }
                self.output_devices = list_output_devices();
            }
            if qa.open_shortcuts {
                self.quick_audio_open = false;
                self.shortcuts_open = true;
            }
            if qa.close {
                self.quick_audio_open = false;
            }
            if qa.config_changed {
                self.save_config();
                self.sync_headless();
            }
        }

        if self.queue_drawer_open {
            let qd = render_queue_drawer(
                ctx,
                QueueDrawerProps {
                    queue: &self.queue,
                    queue_index: self.queue_index,
                    recent_history: &self.recent_history,
                    recent_tab: &mut self.queue_drawer_recent_tab,
                    is_playing: snap.is_playing,
                    artwork: &mut self.artwork,
                    accent: self.accent_color,
                    dominant_tint: self.dominant_tint,
                    time: now,
                    lang: self.config.language,
                },
            );
            if let Some(idx) = qd.play_queue_index {
                self.play_queue_at(idx);
            }
            if let Some(idx) = qd.remove_queue_index {
                self.remove_queue_at(idx);
            }
            if let Some((idx, list)) = qd.play_track_in_list {
                self.queue = list;
                self.play_queue_at(idx);
            }
            if let Some(track) = qd.play_next_track {
                self.play_next_in_queue(ctx, track);
            }
            if let Some(track) = qd.enqueue_track {
                self.enqueue_track_with_toast(ctx, track);
            }
            if let Some((idx, delta)) = qd.move_queue_item {
                self.move_queue_item(idx, delta);
            }
            if let Some((tid, liked)) = qd.toggle_like {
                self.toggle_like(ctx, tid, liked);
            }
            if let Some(aid) = qd.open_artist {
                self.queue_drawer_open = false;
                self.open_profile(aid, false);
            }
            if let Some(url) = qd.copy_link {
                self.copy_track_url(ctx, url);
            }
            if qd.shuffle_queue {
                self.shuffle = true;
                self.shuffle_upcoming_queue();
                let msg = tr(self.config.language).toast_queue_shuffled;
                self.show_toast(ctx, ToastKind::Info, msg);
            }
            if qd.clear_queue {
                self.clear_queue_and_stop();
            }
            if qd.clear_recent_history {
                self.recent_history.clear();
                let _ = save_recent_history(&self.cfg_path, &self.recent_history);
            }
            if qd.close {
                self.queue_drawer_open = false;
            }
        }

        if self.config.enable_wifi_cast && self.cast_popover_open {
            let ca = render_cast_popover(
                ctx,
                CastPopoverProps {
                    devices: &self.cast_devices,
                    scanning: self.cast_scan_busy,
                    cast_state: &cast_state,
                    accent: self.accent_color,
                    dominant_tint: self.dominant_tint,
                    time: now,
                    lang: self.config.language,
                },
            );
            if ca.rescan {
                self.start_cast_scan();
            }
            if let Some(dev) = ca.connect_device {
                let cur_req = self.current_play_track_request();
                match self
                    .audio
                    .connect_cast(dev.clone(), self.client.clone(), cur_req)
                {
                    Ok(Some(gen)) => {
                        self.active_load_gen = gen;
                        self.is_buffering = true;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let msg =
                            cast_connect_failed_toast(self.config.language, &dev.name, &err);
                        self.show_toast(ctx, ToastKind::Error, msg);
                    }
                }
            }
            if ca.disconnect {
                let cur_req = self.current_play_track_request();
                if let Some(gen) = self
                    .audio
                    .disconnect_cast(Some(self.client.clone()), cur_req)
                {
                    self.active_load_gen = gen;
                    self.is_buffering = true;
                }
                let msg = tr(self.config.language).cast_disconnected_toast;
                self.show_toast(ctx, ToastKind::Info, msg);
            }
            if ca.close {
                self.close_cast_popover();
            }
        }

        if self.shortcuts_open
            && render_shortcuts_modal(
                ctx,
                self.accent_color,
                self.dominant_tint,
                self.config.language,
            )
        {
            self.shortcuts_open = false;
        }

        // ── 5. Frameless Window Controls + Toast Overlay ─────────────────────
        render_window_controls(ctx, self.frameless, self.config.language);
        let toast_active = self.render_toast(ctx, now);

        // ── 6. Ultra-Low-CPU Frame Pacing ────────────────────────────────────
        // Never uses ControlFlow::Poll; idles at 0.0% CPU when paused or in System Tray.
        let visible_spinner = self.any_visible_spinner();
        let animating_ui = crossfading || accent_shifting || sheet_animating;
        if let Some(delay) = compute_repaint_delay(FramePacingInput {
            window_focused,
            is_playing: snap.is_playing,
            toast_active,
            visible_spinner,
            animating_ui,
            kawarp_backdrop: self.config.enable_backdrop_effects
                && self.config.backdrop_style == BackdropStyle::Kawarp,
            synced_lyrics_active: self.now_playing_open
                && self.show_lyrics
                && self.config.enable_lyrics,
        }) {
            ctx.request_repaint_after(delay);
        }
    }
}

impl MotlyApp {
    fn any_visible_spinner(&self) -> bool {
        self.is_buffering
            || self.url_resolve_busy
            || (!self.now_playing_open && self.search_busy)
            || (!self.now_playing_open
                && !self.profile_view_open
                && self.active_tab == NavTab::Likes
                && self.likes_busy)
            || (!self.now_playing_open
                && !self.profile_view_open
                && self.config.enable_discover
                && self.active_tab == NavTab::Discover
                && self.discover_busy)
            || (!self.now_playing_open
                && !self.profile_view_open
                && self.config.enable_following_feed
                && self.active_tab == NavTab::Following
                && self.feed_busy)
            || (!self.now_playing_open
                && !self.profile_view_open
                && self.active_tab == NavTab::Playlists
                && (self.playlists_busy || (self.config.enable_playlist_import && self.import_busy)))
            || (!self.now_playing_open
                && self.profile_view_open
                && (self.profile_busy || self.profile_tracks_busy || self.profile_likes_busy))
            || (self.now_playing_open
                && ((self.show_lyrics && self.config.enable_lyrics && self.lyrics_busy)
                    || (self.config.enable_radio && self.radio_busy)))
            || (!self.now_playing_open
                && !self.profile_view_open
                && self.active_tab == NavTab::Settings
                && ((self.settings_tab == SettingsTab::Account
                    && (self.auth_busy || self.oauth_waiting_url.is_some()))
                    || (self.settings_tab == SettingsTab::About && self.update_check_busy)))
            || (self.config.enable_wifi_cast && self.cast_popover_open && self.cast_scan_busy)
    }
}

fn should_fetch_search_tab(active_query: &str, loaded_tab_query: &str) -> bool {
    let trimmed = active_query.trim();
    !trimmed.is_empty() && trimmed != loaded_tab_query.trim()
}

#[derive(Debug, Clone, Copy)]
struct FramePacingInput {
    window_focused: bool,
    is_playing: bool,
    toast_active: bool,
    visible_spinner: bool,
    animating_ui: bool,
    kawarp_backdrop: bool,
    synced_lyrics_active: bool,
}

fn compute_repaint_delay(p: FramePacingInput) -> Option<Duration> {
    if !p.window_focused {
        if p.is_playing {
            Some(Duration::from_millis(1000))
        } else if p.toast_active {
            Some(Duration::from_millis(250))
        } else {
            None
        }
    } else if p.visible_spinner {
        Some(Duration::from_millis(16))
    } else if p.animating_ui {
        Some(Duration::from_millis(33))
    } else if p.is_playing {
        if p.kawarp_backdrop {
            Some(Duration::from_millis(120))
        } else if p.synced_lyrics_active {
            Some(Duration::from_millis(250))
        } else {
            Some(Duration::from_millis(500))
        }
    } else if p.toast_active {
        Some(Duration::from_millis(66))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_tab_sync_triggers_refetch_after_second_query_both_directions() {
        // Initial query on Tracks -> switch to Artists triggers fetch
        assert!(should_fetch_search_tab("son tung", ""));
        // Artists already holds "son tung" -> switching back does not refetch
        assert!(!should_fetch_search_tab("son tung", "son tung"));

        // Second query on Tracks invalidates search_users_query back to "" -> switching to Artists refetches!
        assert!(should_fetch_search_tab("den vau", ""));
        assert!(should_fetch_search_tab("den vau", "son tung"));

        // Empty query never triggers fetch
        assert!(!should_fetch_search_tab("   ", ""));
        assert!(!should_fetch_search_tab("", "den vau"));
    }

    #[test]
    fn frame_pacing_runs_60fps_only_when_visible_spinner_is_active() {
        let spinner_delay = compute_repaint_delay(FramePacingInput {
            window_focused: true,
            is_playing: false,
            toast_active: false,
            visible_spinner: true,
            animating_ui: false,
            kawarp_backdrop: false,
            synced_lyrics_active: false,
        });
        assert_eq!(spinner_delay, Some(Duration::from_millis(16)));

        let idle_delay = compute_repaint_delay(FramePacingInput {
            window_focused: true,
            is_playing: false,
            toast_active: false,
            visible_spinner: false,
            animating_ui: false,
            kawarp_backdrop: false,
            synced_lyrics_active: false,
        });
        assert_eq!(idle_delay, None);

        let unfocused_idle = compute_repaint_delay(FramePacingInput {
            window_focused: false,
            is_playing: false,
            toast_active: false,
            visible_spinner: true,
            animating_ui: true,
            kawarp_backdrop: true,
            synced_lyrics_active: true,
        });
        assert_eq!(unfocused_idle, None);
    }
}
