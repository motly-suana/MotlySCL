// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Modular macOS System Settings / Linear-inspired Settings shell routing cleanly to
//! dedicated per-tab submodules with 9-theme adaptive Standard Material surfaces.

pub mod about;
pub mod account;
pub mod appearance;
pub mod audio;
pub mod disclosure;
pub mod equalizer;
pub mod lyrics;
pub mod nav;
pub mod primitives;
pub mod storage;

use egui::{vec2, Color32, ScrollArea, Ui};

use crate::config::AppConfig;
use crate::i18n::tr;
use crate::models::{LoginBrowserTab, SettingsTab, User};
use crate::ui::icons::{
    LUCIDE_AUDIO_LINES, LUCIDE_COMPASS, LUCIDE_LAYOUT_GRID, LUCIDE_MIC, LUCIDE_PLAYLISTS,
    LUCIDE_SLIDERS, LUCIDE_SPEAKER,
};
use crate::ui::performance_view::render_performance_tab;
use crate::updater::{InstallChannel, UpdateInfo};

pub use self::disclosure::{
    disclosure_cluster_body, disclosure_cluster_header, disclosure_inline_toggle,
    ClusterToggleState,
};
pub use self::primitives::{
    accent_ink, contrasting_fg, framed_text_input_opts, measure_settings_button_width, pick_lang,
    render_gpu_fallback_hint, section_card, section_card_with_footer, segmented_control,
    semantic_error, semantic_green, setting_toggle_row, setting_toggle_row_badged, settings_button,
    settings_button_enabled, settings_choice_btn, settings_choice_btn_enabled, with_slider_width,
    RADIUS_CTRL, RADIUS_MICRO, SETTINGS_CTRL_H,
};
#[cfg(target_os = "linux")]
pub use self::primitives::semantic_amber;

use self::about::render_about_tab;
use self::account::render_account_tab;
use self::appearance::render_appearance_tab;
use self::audio::render_audio_tab;
use self::equalizer::render_equalizer_tab;
use self::lyrics::render_lyrics_tab;
use self::nav::{render_settings_compact_tabs, render_settings_sidebar, SettingsCategory};
use self::storage::render_storage_tab;

pub struct SettingsViewProps<'a> {
    pub active_tab: &'a mut SettingsTab,
    pub browser_tab: &'a mut LoginBrowserTab,
    pub show_token: &'a mut bool,
    pub config: &'a mut AppConfig,
    pub output_devices: &'a [String],
    pub cache_bytes: u64,
    pub cache_tracks: usize,
    pub user: Option<&'a User>,
    pub token_input: &'a mut String,
    pub eq_preset_name: &'a mut String,
    pub auth_busy: bool,
    pub auth_error: Option<&'a str>,
    pub oauth_waiting_url: Option<&'a str>,
    pub oauth_waiting_host: Option<&'a str>,
    pub has_session_auth: bool,
    pub web_boost_input: &'a mut String,
    pub web_boost_busy: bool,
    pub web_boost_error: Option<&'a str>,
    pub discord_id_input: &'a mut String,
    pub lyricsplus_mirror_input: &'a mut String,
    pub lyrics_cache_bytes: u64,
    pub lyrics_cache_tracks: usize,
    pub cfg_path: &'a str,
    pub data_dir: &'a str,
    pub cache_path: &'a str,
    pub crash_log_path: &'a str,
    pub storage_mode: crate::paths::StorageMode,
    pub available_update: Option<&'a UpdateInfo>,
    pub install_channel: InstallChannel,
    pub update_check_busy: bool,
    pub update_status_msg: Option<&'a str>,
    pub scroll_to_close_behavior: &'a mut bool,
    pub accent: Color32,
    pub time: f64,
}

#[derive(Default)]
pub struct SettingsAction {
    pub config_changed: bool,
    pub language_changed: bool,
    pub eq_changed: bool,
    pub bass_boost_changed: bool,
    pub space_reverb_changed: bool,
    pub speed_changed: Option<f32>,
    pub pitch_changed: Option<f32>,
    pub transition_changed: bool,
    pub normalize_changed: Option<bool>,
    pub output_device_changed: Option<Option<String>>,
    pub refresh_devices: bool,
    pub eq_preset_saved: bool,
    pub eq_preset_deleted: bool,
    pub eq_preset_name_taken: bool,
    pub clear_cache: bool,
    pub cache_limit_changed: bool,
    pub refresh_cache_stats: bool,
    pub start_browser_oauth: bool,
    pub cancel_browser_oauth: bool,
    pub sign_in_token: Option<String>,
    pub connect_web_discover_token: Option<String>,
    pub disconnect_web_discover_token: bool,
    pub logout: bool,
    pub refresh_library: bool,
    pub open_external_url: Option<String>,
    pub copy_text: Option<String>,
    pub open_shortcuts: bool,
    pub open_changelog: bool,
    pub export_wrapped: bool,
    pub check_for_updates: bool,
    pub view_my_profile: Option<u64>,
    pub features_changed: bool,
    pub trim_ram_now: bool,
    pub ultra_lite_toast: bool,
    pub features_restored_toast: bool,
    pub save_discord_id: bool,
    pub reset_discord_id: bool,
    pub lyrics_source_changed: bool,
    pub save_lyricsplus_mirror: bool,
    pub reset_lyricsplus_mirror: bool,
    pub clear_lyrics_cache: bool,
    pub refresh_lyrics_cache_stats: bool,
    pub open_reset_modal: bool,
    pub test_track_notification: bool,
}

pub fn render_settings_view(ui: &mut Ui, mut props: SettingsViewProps<'_>) -> SettingsAction {
    let mut action = SettingsAction::default();
    let lang = props.config.language;
    let s = tr(lang);

    let any_audio_fx_enabled = props.config.enable_eq
        || props.config.enable_bass_boost
        || props.config.enable_space_reverb;
    if *props.active_tab == SettingsTab::Equalizer && !any_audio_fx_enabled {
        *props.active_tab = SettingsTab::Audio;
    }
    if *props.active_tab == SettingsTab::Lyrics && !props.config.enable_lyrics {
        *props.active_tab = SettingsTab::Audio;
    }

    // Categories shown in the sidebar list (stack-allocated to avoid per-frame Vec heap alloc;
    // Account is surfaced cleanly by the top profile row in split mode and appended in compact).
    let mut category_buf = [SettingsCategory {
        tab: SettingsTab::Audio,
        label: s.tab_audio,
        icon: LUCIDE_SPEAKER,
    }; 7];
    let mut cat_len = 1usize;
    if any_audio_fx_enabled {
        category_buf[cat_len] = SettingsCategory {
            tab: SettingsTab::Equalizer,
            label: s.tab_equalizer,
            icon: LUCIDE_AUDIO_LINES,
        };
        cat_len += 1;
    }
    category_buf[cat_len] = SettingsCategory {
        tab: SettingsTab::Appearance,
        label: s.tab_appearance,
        icon: LUCIDE_LAYOUT_GRID,
    };
    cat_len += 1;
    if props.config.enable_lyrics {
        category_buf[cat_len] = SettingsCategory {
            tab: SettingsTab::Lyrics,
            label: s.lyrics_tab,
            icon: LUCIDE_MIC,
        };
        cat_len += 1;
    }
    category_buf[cat_len] = SettingsCategory {
        tab: SettingsTab::Performance,
        label: s.tab_performance,
        icon: LUCIDE_SLIDERS,
    };
    cat_len += 1;
    category_buf[cat_len] = SettingsCategory {
        tab: SettingsTab::Storage,
        label: s.tab_storage,
        icon: LUCIDE_PLAYLISTS,
    };
    cat_len += 1;
    category_buf[cat_len] = SettingsCategory {
        tab: SettingsTab::About,
        label: s.tab_about,
        icon: LUCIDE_COMPASS,
    };
    cat_len += 1;
    let categories = &category_buf[..cat_len];

    let avail_w = ui.available_width().max(280.0);
    let avail_h = ui.available_height().max(180.0);
    let split_mode = avail_w >= 700.0;
    let shell_w = avail_w.min(960.0);
    let side_pad = ((avail_w - shell_w) * 0.5).max(0.0);

    let apply_tab_selection = |target: SettingsTab,
                               active_tab: &mut SettingsTab,
                               scroll_to_close: &mut bool,
                               act: &mut SettingsAction| {
        if *active_tab != target {
            *scroll_to_close = false;
        }
        *active_tab = target;
        if target == SettingsTab::Audio {
            act.refresh_devices = true;
        } else if target == SettingsTab::Storage {
            act.refresh_cache_stats = true;
        } else if target == SettingsTab::Lyrics {
            act.refresh_lyrics_cache_stats = true;
        }
    };

    if split_mode {
        let nav_w = 212.0_f32;
        let gutter = 20.0_f32;
        let detail_w = (shell_w - nav_w - gutter).clamp(360.0, 728.0);
        let pane_h = (avail_h - crate::ui::player_bar::FLOATING_BAR_CLEARANCE - 6.0).max(120.0);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if side_pad > 0.5 {
                ui.add_space(side_pad);
            }

            if let Some(target) = render_settings_sidebar(
                ui,
                nav_w,
                pane_h,
                s.settings_title,
                s.account_signin_tip,
                props.user,
                categories,
                *props.active_tab,
                props.accent,
            ) {
                apply_tab_selection(
                    target,
                    props.active_tab,
                    props.scroll_to_close_behavior,
                    &mut action,
                );
            }

            ui.add_space(gutter);

            ui.allocate_ui_with_layout(
                vec2(detail_w, pane_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_clip_rect(ui.max_rect());
                    render_settings_detail_scroll(ui, &mut props, &mut action, pane_h);
                },
            );
        });
    } else {
        let pane_h = (avail_h - crate::ui::player_bar::FLOATING_BAR_CLEARANCE - 44.0).max(120.0);
        if let Some(target) = render_settings_compact_tabs(
            ui,
            s.tab_account,
            categories,
            *props.active_tab,
            props.accent,
        ) {
            apply_tab_selection(
                target,
                props.active_tab,
                props.scroll_to_close_behavior,
                &mut action,
            );
        }
        ui.add_space(10.0);
        render_settings_detail_scroll(ui, &mut props, &mut action, pane_h);
    }

    action
}

fn render_settings_detail_scroll(
    ui: &mut Ui,
    props: &mut SettingsViewProps<'_>,
    action: &mut SettingsAction,
    max_h: f32,
) {
    ScrollArea::vertical()
        .id_salt(("motly_settings_scroll", *props.active_tab as u8))
        .max_height(max_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Reserve 10px for vertical scrollbar without pushing controls off-edge.
            let content_w = (ui.available_width() - 10.0).max(220.0);
            ui.set_width(content_w);
            match *props.active_tab {
                SettingsTab::Audio => {
                    render_audio_tab(ui, action, props.config, props.output_devices, props.accent)
                }
                SettingsTab::Equalizer => {
                    if props.config.enable_eq
                        || props.config.enable_bass_boost
                        || props.config.enable_space_reverb
                    {
                        render_equalizer_tab(
                            ui,
                            action,
                            props.config,
                            props.eq_preset_name,
                            props.accent,
                        )
                    }
                }
                SettingsTab::Appearance => render_appearance_tab(
                    ui,
                    action,
                    props.config,
                    props.accent,
                    props.scroll_to_close_behavior,
                ),
                SettingsTab::Lyrics => {
                    if props.config.enable_lyrics {
                        render_lyrics_tab(
                            ui,
                            action,
                            props.config,
                            props.lyricsplus_mirror_input,
                            props.lyrics_cache_bytes,
                            props.lyrics_cache_tracks,
                            props.accent,
                        )
                    }
                }
                SettingsTab::Performance => {
                    render_performance_tab(ui, action, props.config, props.accent)
                }
                SettingsTab::Storage => render_storage_tab(
                    ui,
                    action,
                    props.config,
                    props.cache_bytes,
                    props.cache_tracks,
                    props.data_dir,
                    props.cache_path,
                    props.storage_mode,
                    props.accent,
                ),
                SettingsTab::Account => render_account_tab(
                    ui,
                    action,
                    props.config,
                    props.browser_tab,
                    props.show_token,
                    props.user,
                    props.token_input,
                    props.auth_busy,
                    props.auth_error,
                    props.oauth_waiting_url,
                    props.oauth_waiting_host,
                    props.has_session_auth,
                    props.web_boost_input,
                    props.web_boost_busy,
                    props.web_boost_error,
                    props.discord_id_input,
                    props.accent,
                    props.time,
                ),
                SettingsTab::About => render_about_tab(
                    ui,
                    action,
                    props.config,
                    props.cfg_path,
                    props.data_dir,
                    props.cache_path,
                    props.crash_log_path,
                    props.storage_mode,
                    props.available_update,
                    props.install_channel,
                    props.update_check_busy,
                    props.update_status_msg,
                    props.accent,
                ),
            }
        });
}
