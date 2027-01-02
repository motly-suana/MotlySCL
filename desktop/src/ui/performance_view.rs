// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Apple System Settings / Linear-style Performance & Resource Manager:
//! - Compact 1-row 3-mode Segmented Bar (Ultra-Lite · Balanced · Full) with accurate
//!   21-flag detection and honest artwork/RAM summaries across all 6 locales.
//! - 4 collapsible Feature-Cluster Disclosure Groups (collapsed by default for calm scan;
//!   click chevron/header to reveal indented individual sub-toggles, or flip the cluster's
//!   tri-state Master Toggle to switch the whole group in 1 click).
//! - 100% `AppConfig` compatible (`PERF_FEATURE_COUNT = 21`, 0 B extra persisted state).

use egui::{pos2, vec2, Color32, Sense, Ui};

#[cfg(target_os = "linux")]
use crate::config::LinuxRenderer;
use crate::config::{AppConfig, ArtworkMode, TrackNotificationScope};
use crate::i18n::{perf_custom_status_label, tr, Language};
use crate::ui::icons::{
    paint_lucide, LUCIDE_AUDIO_LINES, LUCIDE_BELL, LUCIDE_COMPASS, LUCIDE_LAYOUT_GRID,
    LUCIDE_SLIDERS,
};
use crate::ui::settings_view::{
    disclosure_cluster_body, disclosure_cluster_header, measure_settings_button_width, pick_lang,
    render_gpu_fallback_hint, section_card, section_card_with_footer, segmented_control,
    setting_toggle_row_badged, settings_button, ClusterToggleState, SettingsAction,
    SETTINGS_CTRL_H,
};
#[cfg(target_os = "linux")]
use crate::ui::settings_view::semantic_amber;
use crate::ui::theme::{regular, semibold, ui_text_muted, ui_text_primary, ui_text_secondary};
use crate::ui::widgets::{card_divider, horizontal_bar_row};

#[allow(clippy::too_many_arguments)]
fn feature_switch_row(
    ui: &mut Ui,
    action: &mut SettingsAction,
    id_salt: &str,
    title: &str,
    subtitle: &str,
    impact_note: &str,
    value: &mut bool,
    accent: Color32,
) {
    let note = if impact_note.is_empty() {
        None
    } else {
        Some((impact_note, ui_text_muted()))
    };
    if setting_toggle_row_badged(ui, id_salt, title, subtitle, note, value, accent) {
        action.features_changed = true;
        action.trim_ram_now = !*value;
        action.config_changed = true;
    }
}

pub(crate) fn apply_balanced_profile(config: &mut AppConfig) {
    config.restore_all_features();
    config.artwork_mode = ArtworkMode::NowPlayingOnly;
    config.enable_backdrop_effects = false;
    config.enable_liquid_glass_shader = false;
    config.enable_cjk_fonts = false;
    config.enable_following_feed = false;
    config.enable_wifi_cast = false;
    config.enable_discord_rpc = false;
}

/// Returns `true` strictly when the exact Ultra-Lite preset (`NowPlayingOnly` artwork,
/// all 21 performance features disabled, and opt-in notifications off) is active so toggling
/// `ArtworkMode::Off` or enabling notifications inside Ultra-Lite lets clicking Ultra-Lite
/// reapply the full Ultra-Lite preset cleanly.
pub(crate) fn is_exact_ultra_lite_profile(config: &AppConfig) -> bool {
    config.is_ultra_lite()
        && config.artwork_mode == ArtworkMode::NowPlayingOnly
        && !config.enable_track_notifications
}

/// Checks ALL 21 performance feature flags so `Balanced` highlights strictly when the exact
/// Balanced profile is active (never falsely when optional audio/interface flags are disabled).
pub(crate) fn is_balanced_profile(config: &AppConfig) -> bool {
    config.artwork_mode == ArtworkMode::NowPlayingOnly
        && !config.enable_backdrop_effects
        && config.enable_animations
        && !config.enable_liquid_glass_shader
        && !config.enable_cjk_fonts
        && !config.enable_following_feed
        && !config.enable_wifi_cast
        && !config.enable_discord_rpc
        && config.enable_transitions
        && config.enable_eq
        && config.enable_bass_boost
        && config.enable_space_reverb
        && config.enable_speed_pitch
        && config.enable_normalization
        && config.enable_discover
        && config.enable_lyrics
        && config.enable_radio
        && config.enable_playlist_import
        && config.enable_playback_progress
        && config.enable_bookmarks
        && config.enable_miniplayer
}

// ── 4 Feature Clusters (5 + 6 + 4 + 6 = 21 = PERF_FEATURE_COUNT) ─────────────

fn visual_cluster_counts(config: &AppConfig) -> (usize, usize) {
    let on = usize::from(config.artwork_mode == ArtworkMode::Full)
        + usize::from(config.enable_cjk_fonts)
        + usize::from(config.enable_liquid_glass_shader)
        + usize::from(config.enable_backdrop_effects)
        + usize::from(config.enable_animations);
    (on, 5)
}

fn set_visual_cluster(config: &mut AppConfig, enabled: bool) {
    if enabled {
        config.artwork_mode = ArtworkMode::Full;
    } else if config.artwork_mode == ArtworkMode::Full {
        config.artwork_mode = ArtworkMode::NowPlayingOnly;
    }
    config.enable_cjk_fonts = enabled;
    config.enable_liquid_glass_shader = enabled;
    config.enable_backdrop_effects = enabled;
    config.enable_animations = enabled;
}

fn audio_cluster_counts(config: &AppConfig) -> (usize, usize) {
    let on = usize::from(config.enable_transitions)
        + usize::from(config.enable_eq)
        + usize::from(config.enable_bass_boost)
        + usize::from(config.enable_space_reverb)
        + usize::from(config.enable_speed_pitch)
        + usize::from(config.enable_normalization);
    (on, 6)
}

fn set_audio_cluster(config: &mut AppConfig, enabled: bool) {
    config.enable_transitions = enabled;
    config.enable_eq = enabled;
    config.enable_bass_boost = enabled;
    config.enable_space_reverb = enabled;
    config.enable_speed_pitch = enabled;
    config.enable_normalization = enabled;
}

fn network_cluster_counts(config: &AppConfig) -> (usize, usize) {
    let on = usize::from(config.enable_discover)
        + usize::from(config.enable_following_feed)
        + usize::from(config.enable_wifi_cast)
        + usize::from(config.enable_discord_rpc);
    (on, 4)
}

fn set_network_cluster(config: &mut AppConfig, enabled: bool) {
    config.enable_discover = enabled;
    config.enable_following_feed = enabled;
    config.enable_wifi_cast = enabled;
    config.enable_discord_rpc = enabled;
}

fn interface_cluster_counts(config: &AppConfig) -> (usize, usize) {
    let on = usize::from(config.enable_lyrics)
        + usize::from(config.enable_radio)
        + usize::from(config.enable_playlist_import)
        + usize::from(config.enable_playback_progress)
        + usize::from(config.enable_bookmarks)
        + usize::from(config.enable_miniplayer);
    (on, 6)
}

fn set_interface_cluster(config: &mut AppConfig, enabled: bool) {
    config.enable_lyrics = enabled;
    config.enable_radio = enabled;
    config.enable_playlist_import = enabled;
    config.enable_playback_progress = enabled;
    config.enable_bookmarks = enabled;
    config.enable_miniplayer = enabled;
}

fn cluster_summary(lang: Language, on: usize, total: usize, impact_hint: &str) -> String {
    let sep = if impact_hint.is_empty() { "" } else { "  ·  " };
    match lang {
        Language::Vietnamese => format!("{on}/{total} đang bật{sep}{impact_hint}"),
        Language::German => format!("{on}/{total} aktiv{sep}{impact_hint}"),
        Language::Russian => format!("Вкл. {on}/{total}{sep}{impact_hint}"),
        Language::Spanish => format!("{on}/{total} activos{sep}{impact_hint}"),
        Language::ChineseSimplified => format!("已开启 {on}/{total}{sep}{impact_hint}"),
        Language::English => format!("{on}/{total} enabled{sep}{impact_hint}"),
    }
}

pub fn render_performance_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    let disabled_cnt = config.disabled_feature_count();
    let is_lite = is_exact_ultra_lite_profile(config);
    let is_bal = is_balanced_profile(config);
    let is_full = disabled_cnt == 0;

    let active_mode_idx = if is_lite {
        0
    } else if is_bal {
        1
    } else if is_full {
        2
    } else {
        usize::MAX
    };

    let mode_labels = [
        pick_lang(
            lang,
            [
                "Ultra-Lite",
                "Siêu nhẹ",
                "Ultra-Lite",
                "Ультра-лайт",
                "Ultra-Lite",
                "超轻量",
            ],
        ),
        pick_lang(
            lang,
            [
                "Balanced",
                "Cân bằng",
                "Ausgewogen",
                "Сбалансированный",
                "Equilibrado",
                "均衡模式",
            ],
        ),
        pick_lang(
            lang,
            [
                "Full",
                "Đầy đủ",
                "Vollständig",
                "Полный",
                "Completo",
                "完整功能",
            ],
        ),
    ];

    let active_desc = if is_lite {
        match lang {
            Language::Vietnamese => {
                "~15–25 MB RAM · Chỉ giữ ảnh bài đang phát, tắt shader kính lỏng, DSP và các module phụ."
            }
            Language::German => {
                "~15–25 MB RAM · Behält nur das aktuelle Cover; deaktiviert Glas-Shader, DSP und Zusatzmodule."
            }
            Language::Russian => {
                "~15–25 МБ ОЗУ · Оставляет только обложку текущего трека; отключает шейдеры, DSP и доп. модули."
            }
            Language::Spanish => {
                "~15–25 MB RAM · Solo conserva la portada actual; desactiva el shader cristal, DSP y extras."
            }
            Language::ChineseSimplified => {
                "约 15–25 MB 内存 · 仅保留当前播放封面，关闭液态玻璃着色器、音频 DSP 与附加模块。"
            }
            Language::English => {
                "~15–25 MB RAM · Keeps Now Playing cover only; disables Liquid Glass shader, DSP, and add-ons."
            }
        }
        .to_string()
    } else if is_bal {
        match lang {
            Language::Vietnamese => {
                "~25–38 MB RAM · Giữ ảnh bài đang phát, EQ/DSP, Khám phá & Lời bài hát; tắt hiệu ứng nền nặng."
            }
            Language::German => {
                "~25–38 MB RAM · Behält aktuelles Cover, EQ/DSP, Entdecken & Songtexte; spart GPU/RAM-Effekte."
            }
            Language::Russian => {
                "~25–38 МБ ОЗУ · Сохраняет текущую обложку, EQ/DSP, Обзор и тексты; отключает тяжёлые эффекты."
            }
            Language::Spanish => {
                "~25–38 MB RAM · Conserva portada actual, EQ/DSP, Explorar y letras; desactiva efectos pesados."
            }
            Language::ChineseSimplified => {
                "约 25–38 MB 内存 · 保留当前封面、EQ/DSP、发现与歌词；关闭高开销图形特效。"
            }
            Language::English => {
                "~25–38 MB RAM · Keeps Now Playing cover, EQ/DSP, Discover & Lyrics; trims heavy visual effects."
            }
        }
        .to_string()
    } else if is_full {
        let total = crate::config::PERF_FEATURE_COUNT;
        match lang {
            Language::Vietnamese => format!(
                "~45–65 MB RAM · Bật toàn bộ {total}/{total} tính năng gồm Liquid Glass GLSL, ảnh bìa đầy đủ & DSP."
            ),
            Language::German => format!(
                "~45–65 MB RAM · Alle {total}/{total} Funktionen aktiv inkl. Liquid Glass GLSL, Cover-Galerie & DSP."
            ),
            Language::Russian => format!(
                "~45–65 МБ ОЗУ · Включены все {total}/{total} функций, включая Liquid Glass GLSL, обложки и DSP."
            ),
            Language::Spanish => format!(
                "~45–65 MB RAM · Todas las {total}/{total} funciones activas: Liquid Glass GLSL, portadas y DSP."
            ),
            Language::ChineseSimplified => format!(
                "约 45–65 MB 内存 · 启用全部 {total}/{total} 功能，包括 Liquid Glass GLSL、完整封面与音频 DSP。"
            ),
            Language::English => format!(
                "~45–65 MB RAM · All {total}/{total} features active including Liquid Glass GLSL, full artwork & DSP."
            ),
        }
    } else {
        perf_custom_status_label(lang, disabled_cnt)
    };

    let tray_note = match lang {
        Language::Vietnamese => {
            "Thu nhỏ xuống khay hệ thống (Tray) luôn tự xả tài nguyên đồ họa về ~2–8 MB RAM ở mọi chế độ."
        }
        Language::German => {
            "Im System-Tray werden Grafikressourcen in jedem Modus automatisch auf ~2–8 MB RAM freigegeben."
        }
        Language::Russian => {
            "При сворачивании в трей графические ресурсы автоматически освобождаются до ~2–8 МБ ОЗУ в любом режиме."
        }
        Language::Spanish => {
            "En la bandeja del sistema los recursos gráficos se liberan automáticamente a ~2–8 MB RAM en cualquier modo."
        }
        Language::ChineseSimplified => {
            "无论哪种模式，最小化到托盘都会自动释放图形资源至约 2–8 MB 内存。"
        }
        Language::English => {
            "Minimizing to System Tray automatically frees graphics resources down to ~2–8 MB RAM in every mode."
        }
    };

    // ── Card 1: Clean 1-Row Segmented Mode Bar ───────────────────────────────
    section_card_with_footer(ui, s.perf_mode_title, s.perf_mode_sub, tray_note, |ui| {
        if let Some(picked) = segmented_control(
            ui,
            "motly_perf_mode_seg",
            &mode_labels,
            active_mode_idx,
            accent,
        ) {
            match picked {
                0 => {
                    config.apply_ultra_lite();
                    action.features_changed = true;
                    action.trim_ram_now = true;
                    action.ultra_lite_toast = true;
                    action.config_changed = true;
                }
                1 => {
                    apply_balanced_profile(config);
                    action.features_changed = true;
                    action.trim_ram_now = true;
                    action.config_changed = true;
                }
                _ => {
                    config.restore_all_features();
                    action.features_changed = true;
                    action.features_restored_toast = true;
                    action.config_changed = true;
                }
            }
        }
        ui.add_space(7.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(active_desc)
                    .font(regular(11.5))
                    .color(ui_text_secondary()),
            )
            .wrap(),
        );
    });

    // ── Card 2: Collapsible Feature-Cluster Tree (4 Parent Groups -> 20 Options) ─
    let (tree_title, tree_sub) = match lang {
        Language::Vietnamese => (
            "Cụm tính năng tùy chỉnh",
            "Bấm mũi tên để mở từng tùy chọn nhỏ, hoặc gạt công tắc phải để bật/tắt nhanh cả cụm.",
        ),
        Language::German => (
            "Funktionsgruppen anpassen",
            "Pfeil klicken für einzelne Optionen, oder Schalter rechts für die gesamte Gruppe nutzen.",
        ),
        Language::Russian => (
            "Группы модулей",
            "Нажмите стрелку, чтобы раскрыть отдельные опции, или переключатель справа для всей группы.",
        ),
        Language::Spanish => (
            "Grupos de funciones",
            "Pulsa la flecha para desplegar opciones individuales, o usa el interruptor para todo el grupo.",
        ),
        Language::ChineseSimplified => (
            "按功能模块精细控制",
            "点击左侧箭头展开单项开关，或点击右侧总开关一键启停整组功能。",
        ),
        Language::English => (
            "Feature Modules",
            "Click any arrow to expand individual switches, or use the master toggle to control the whole group.",
        ),
    };

    section_card(ui, tree_title, tree_sub, |ui| {
        // ── Cluster 1: Graphics, Artwork & Fonts (4 items) ───────────────────
        let (vis_on, vis_tot) = visual_cluster_counts(config);
        let vis_state = ClusterToggleState::from_counts(vis_on, vis_tot);
        let vis_res = disclosure_cluster_header(
            ui,
            "perf_cluster_visual",
            LUCIDE_LAYOUT_GRID,
            s.perf_visual_card_title,
            &cluster_summary(lang, vis_on, vis_tot, "-25~80 MB RAM/VRAM"),
            vis_state,
            false,
            accent,
        );
        if let Some(target) = vis_res.master_toggled {
            set_visual_cluster(config, target);
            action.features_changed = true;
            action.trim_ram_now = !target;
            action.config_changed = true;
        }
        if vis_res.expanded {
            disclosure_cluster_body(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("{}  ·  -8~35 MB RAM", s.perf_artwork_title))
                            .font(semibold(12.5))
                            .color(ui_text_primary()),
                    )
                    .wrap(),
                );
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(s.perf_artwork_sub)
                            .font(regular(11.5))
                            .color(ui_text_secondary()),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                let art_labels = [
                    ArtworkMode::Full.label(lang),
                    ArtworkMode::NowPlayingOnly.label(lang),
                    ArtworkMode::Off.label(lang),
                ];
                let art_idx = ArtworkMode::ALL
                    .iter()
                    .position(|&m| m == config.artwork_mode)
                    .unwrap_or(0);
                if let Some(next) =
                    segmented_control(ui, "motly_perf_artwork_seg", &art_labels, art_idx, accent)
                {
                    let mode = ArtworkMode::ALL[next];
                    config.artwork_mode = mode;
                    action.features_changed = true;
                    action.trim_ram_now = mode != ArtworkMode::Full;
                    action.config_changed = true;
                }

                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_cjk_fonts",
                    s.perf_cjk_title,
                    s.perf_cjk_sub,
                    "-15~40 MB RAM",
                    &mut config.enable_cjk_fonts,
                    accent,
                );

                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_liquid_glass_shader",
                    s.perf_liquid_glass_title,
                    s.perf_liquid_glass_sub,
                    "-2.6 MB VRAM",
                    &mut config.enable_liquid_glass_shader,
                    accent,
                );
                render_gpu_fallback_hint(ui, lang, s.perf_liquid_glass_unsupported);

                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_backdrop_effects",
                    s.perf_backdrop_title,
                    s.perf_backdrop_sub,
                    "-1~3 MB + GPU",
                    &mut config.enable_backdrop_effects,
                    accent,
                );

                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_animations",
                    s.perf_animations_title,
                    s.perf_animations_sub,
                    "-CPU/GPU",
                    &mut config.enable_animations,
                    accent,
                );
            });
        }

        card_divider(ui);

        // ── Cluster 2: Audio Processing & DSP (6 items) ──────────────────────
        let (aud_on, aud_tot) = audio_cluster_counts(config);
        let aud_state = ClusterToggleState::from_counts(aud_on, aud_tot);
        let aud_hint = match lang {
            Language::Vietnamese => "DSP CPU · -2~6 MB",
            Language::German => "DSP-CPU · -2~6 MB",
            Language::Russian => "CPU DSP · -2~6 МБ",
            Language::Spanish => "CPU DSP · -2~6 MB",
            Language::ChineseSimplified => "音频 DSP · -2~6 MB",
            Language::English => "Audio DSP · -2~6 MB",
        };
        let aud_res = disclosure_cluster_header(
            ui,
            "perf_cluster_audio",
            LUCIDE_AUDIO_LINES,
            s.perf_audio_card_title,
            &cluster_summary(lang, aud_on, aud_tot, aud_hint),
            aud_state,
            false,
            accent,
        );
        if let Some(target) = aud_res.master_toggled {
            set_audio_cluster(config, target);
            action.features_changed = true;
            action.trim_ram_now = !target;
            action.config_changed = true;
        }
        if aud_res.expanded {
            disclosure_cluster_body(ui, |ui| {
                feature_switch_row(
                    ui,
                    action,
                    "perf_transitions",
                    s.perf_transitions_title,
                    s.perf_transitions_sub,
                    "-2~6 MB",
                    &mut config.enable_transitions,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_eq",
                    s.perf_eq_title,
                    s.perf_eq_sub,
                    "CPU",
                    &mut config.enable_eq,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_bass_boost",
                    s.perf_bass_boost_title,
                    s.perf_bass_boost_sub,
                    "CPU · 0 B",
                    &mut config.enable_bass_boost,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_space_reverb",
                    s.perf_space_reverb_title,
                    s.perf_space_reverb_sub,
                    "~0.4 MB",
                    &mut config.enable_space_reverb,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_speed_pitch",
                    s.perf_speed_pitch_title,
                    s.perf_speed_pitch_sub,
                    "CPU",
                    &mut config.enable_speed_pitch,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_normalization",
                    s.perf_norm_title,
                    s.perf_norm_sub,
                    "~0 MB",
                    &mut config.enable_normalization,
                    accent,
                );
            });
        }

        card_divider(ui);

        // ── Cluster 3: Discovery, Network & Devices (4 items) ────────────────
        let (net_on, net_tot) = network_cluster_counts(config);
        let net_state = ClusterToggleState::from_counts(net_on, net_tot);
        let net_res = disclosure_cluster_header(
            ui,
            "perf_cluster_network",
            LUCIDE_COMPASS,
            s.perf_modules_card_title,
            &cluster_summary(lang, net_on, net_tot, "-8~22 MB RAM"),
            net_state,
            false,
            accent,
        );
        if let Some(target) = net_res.master_toggled {
            set_network_cluster(config, target);
            action.features_changed = true;
            action.trim_ram_now = !target;
            action.config_changed = true;
        }
        if net_res.expanded {
            disclosure_cluster_body(ui, |ui| {
                feature_switch_row(
                    ui,
                    action,
                    "perf_discover",
                    s.perf_discover_title,
                    s.perf_discover_sub,
                    "-3~10 MB",
                    &mut config.enable_discover,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_following_feed",
                    s.perf_following_title,
                    s.perf_following_sub,
                    "-3~8 MB",
                    &mut config.enable_following_feed,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_wifi_cast",
                    s.perf_wifi_cast_title,
                    s.perf_wifi_cast_sub,
                    "-1~2 MB · LAN",
                    &mut config.enable_wifi_cast,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_discord_rpc",
                    s.perf_discord_title,
                    s.perf_discord_sub,
                    "-1~2 MB · IPC",
                    &mut config.enable_discord_rpc,
                    accent,
                );
            });
        }

        card_divider(ui);

        // ── Cluster 4: Interface & Utility Modules (6 items) ─────────────────
        let (ui_on, ui_tot) = interface_cluster_counts(config);
        let ui_state = ClusterToggleState::from_counts(ui_on, ui_tot);
        let ui_cluster_title = match lang {
            Language::Vietnamese => "Tiện ích & Giao diện phụ",
            Language::German => "Oberfläche & Hilfsmodule",
            Language::Russian => "Интерфейс и доп. функции",
            Language::Spanish => "Interfaz y utilidades",
            Language::ChineseSimplified => "界面与辅助功能",
            Language::English => "Interface & Utilities",
        };
        let ui_cluster_hint = match lang {
            Language::Vietnamese => "< 1 MB · gọn UI",
            Language::German => "< 1 MB · Oberfläche",
            Language::Russian => "< 1 МБ · интерфейс",
            Language::Spanish => "< 1 MB · interfaz",
            Language::ChineseSimplified => "< 1 MB · 精简界面",
            Language::English => "< 1 MB · UI declutter",
        };
        let ui_res = disclosure_cluster_header(
            ui,
            "perf_cluster_interface",
            LUCIDE_SLIDERS,
            ui_cluster_title,
            &cluster_summary(lang, ui_on, ui_tot, ui_cluster_hint),
            ui_state,
            false,
            accent,
        );
        if let Some(target) = ui_res.master_toggled {
            set_interface_cluster(config, target);
            action.features_changed = true;
            action.trim_ram_now = !target;
            action.config_changed = true;
        }
        if ui_res.expanded {
            disclosure_cluster_body(ui, |ui| {
                feature_switch_row(
                    ui,
                    action,
                    "perf_lyrics",
                    s.perf_lyrics_title,
                    s.perf_lyrics_sub,
                    "< 0.5 MB",
                    &mut config.enable_lyrics,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_radio",
                    s.perf_radio_title,
                    s.perf_radio_sub,
                    "< 0.5 MB",
                    &mut config.enable_radio,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_playlist_import",
                    s.perf_import_title,
                    s.perf_import_sub,
                    "< 0.1 MB",
                    &mut config.enable_playlist_import,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_playback_progress",
                    s.perf_progress_title,
                    s.perf_progress_sub,
                    "< 0.2 MB",
                    &mut config.enable_playback_progress,
                    accent,
                );
                card_divider(ui);
                feature_switch_row(
                    ui,
                    action,
                    "perf_bookmarks",
                    s.perf_bookmarks_title,
                    s.perf_bookmarks_sub,
                    "< 0.1 MB",
                    &mut config.enable_bookmarks,
                    accent,
                );
                card_divider(ui);
                let perf_mini_title = crate::i18n::keys(s.perf_miniplayer_title);
                let perf_mini_sub = crate::i18n::keys(s.perf_miniplayer_sub);
                feature_switch_row(
                    ui,
                    action,
                    "perf_miniplayer",
                    &perf_mini_title,
                    &perf_mini_sub,
                    "< 0.1 MB",
                    &mut config.enable_miniplayer,
                    accent,
                );
            });
        }
    });

    render_notifications_card(ui, action, config, accent);
    #[cfg(target_os = "linux")]
    render_linux_renderer_card(ui, action, config, accent);
}

#[cfg(target_os = "linux")]
fn render_linux_renderer_card(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    use crate::platform::render::{
        active_render_override_source, is_software_renderer_active, RenderOverrideSource,
    };

    let lang = config.language;
    let title = pick_lang(
        lang,
        [
            "Graphics Renderer (Linux)",
            "Trình kết xuất đồ họa (Linux)",
            "Grafik-Renderer (Linux)",
            "Графический рендерер (Linux)",
            "Renderizador gráfico (Linux)",
            "图形渲染后端 (Linux)",
        ],
    );
    let sub = pick_lang(
        lang,
        [
            "Choose between hardware OpenGL (smooth shaders & animations) or CPU Software rendering (skips Mesa/OpenGL drivers to cut open-window RAM to ~25 MB).",
            "Chọn giữa tăng tốc OpenGL (shader mượt, hiệu ứng đầy đủ) hoặc Software CPU (bỏ qua driver Mesa/OpenGL để giảm RAM cửa sổ mở xuống ~25 MB).",
            "Wähle zwischen OpenGL (flüssige Shader & Animationen) oder CPU-Software-Rendering (überspringt Mesa/OpenGL-Treiber für ~25 MB RAM im offenen Fenster).",
            "Выберите OpenGL (плавные шейдеры и анимации) или программный рендер на ЦП (без загрузки Mesa/OpenGL — снижает ОЗУ открытого окна до ~25 МБ).",
            "Elige entre OpenGL por hardware (shaders y animaciones fluidas) o Software en CPU (omite drivers Mesa/OpenGL y reduce la RAM abierta a ~25 MB).",
            "选择硬件 OpenGL（流畅着色器与动画）或 CPU 软件渲染（跳过 Mesa/OpenGL 驱动，将窗口打开内存降至约 25 MB）。",
        ],
    );
    let footer = pick_lang(
        lang,
        [
            "CLI / env overrides: `--software`, `--opengl`, or `MOTLY_RENDERER=software|opengl`. Software mode automatically freezes continuous backdrop drift and heavy shadows to keep CPU low.",
            "Ghi đè nhanh qua CLI / biến môi trường: `--software`, `--opengl` hoặc `MOTLY_RENDERER=software|opengl`. Chế độ Software tự tắt nền trôi liên tục và bóng mờ nặng để giữ CPU thấp.",
            "CLI-/Umgebungs-Overrides: `--software`, `--opengl` oder `MOTLY_RENDERER=software|opengl`. Der Software-Modus pausiert laufende Hintergrund-Drift und weiche Schatten für niedrige CPU-Last.",
            "Переопределение через CLI / env: `--software`, `--opengl` или `MOTLY_RENDERER=software|opengl`. Программный режим автоматически отключает дрейф фона и тяжёлые тени для низкой нагрузки на ЦП.",
            "Anulación por CLI / entorno: `--software`, `--opengl` o `MOTLY_RENDERER=software|opengl`. El modo Software congela el fondo animado y sombras pesadas para mantener bajo uso de CPU.",
            "命令行 / 环境变量覆盖：`--software`、`--opengl` 或 `MOTLY_RENDERER=software|opengl`。软件渲染会自动关闭背景漂移与重型阴影以保持低 CPU 占用。",
        ],
    );
    let labels = [
        pick_lang(
            lang,
            [
                "OpenGL (Default)",
                "OpenGL (Mặc định)",
                "OpenGL (Standard)",
                "OpenGL (По умолчанию)",
                "OpenGL (Predeterminado)",
                "OpenGL（默认）",
            ],
        ),
        pick_lang(
            lang,
            [
                "Software (Low RAM)",
                "Software (Nhẹ RAM)",
                "Software (Wenig RAM)",
                "Software (Мало ОЗУ)",
                "Software (Baja RAM)",
                "软件渲染（低内存）",
            ],
        ),
    ];

    section_card_with_footer(ui, title, sub, footer, |ui| {
        let selected_idx = usize::from(config.linux_renderer.is_software());
        if let Some(next) = segmented_control(
            ui,
            "motly_perf_linux_renderer_seg",
            &labels,
            selected_idx,
            accent,
        ) {
            let next_renderer = if next == 1 {
                LinuxRenderer::Software
            } else {
                LinuxRenderer::OpenGl
            };
            if config.linux_renderer != next_renderer {
                config.linux_renderer = next_renderer;
                action.config_changed = true;
            }
        }

        let active_sw = is_software_renderer_active();
        let source = active_render_override_source();
        let pending_restart = config.linux_renderer.is_software() != active_sw;

        ui.add_space(7.0);
        if source == RenderOverrideSource::GlInitFallback {
            let fb_msg = pick_lang(
                lang,
                [
                    "Active this session: Software (automatic fallback because OpenGL initialization failed).",
                    "Đang chạy phiên này: Software (tự động chuyển dự phòng vì khởi tạo OpenGL thất bại).",
                    "In dieser Sitzung aktiv: Software (automatischer Fallback nach OpenGL-Fehler).",
                    "Активно в этом сеансе: Software (автопереход из-за ошибки инициализации OpenGL).",
                    "Activo en esta sesión: Software (respaldo automático al fallar la inicialización de OpenGL).",
                    "本次会话运行中：软件渲染（因 OpenGL 初始化失败自动回退）。",
                ],
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(fb_msg)
                        .font(regular(11.5))
                        .color(semantic_amber()),
                )
                .wrap(),
            );
        } else if matches!(
            source,
            RenderOverrideSource::CliFlag | RenderOverrideSource::EnvVar
        ) {
            let active_name = if active_sw { "Software" } else { "OpenGL" };
            let via = if source == RenderOverrideSource::CliFlag {
                "CLI"
            } else {
                "MOTLY_RENDERER"
            };
            let override_msg = match lang {
                Language::Vietnamese => format!(
                    "Phiên hiện tại đang bị ghi đè sang {active_name} qua {via}. Tuỳ chọn lưu trên sẽ áp dụng ở lần mở bình thường tiếp theo."
                ),
                Language::German => format!(
                    "Aktuelle Sitzung nutzt {active_name} per {via}-Override. Die gespeicherte Auswahl gilt beim nächsten normalen Start."
                ),
                Language::Russian => format!(
                    "Текущий сеанс принудительно использует {active_name} ({via}). Сохранённый выбор вступит в силу при следующем обычном запуске."
                ),
                Language::Spanish => format!(
                    "Esta sesión usa {active_name} por anulación de {via}. La opción guardada se aplicará en el próximo inicio normal."
                ),
                Language::ChineseSimplified => format!(
                    "当前会话已通过 {via} 强制使用 {active_name}。上方保存的设置将在下次常规启动时生效。"
                ),
                Language::English => format!(
                    "This session is overridden to {active_name} via {via}. The saved choice above applies on the next normal launch."
                ),
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(override_msg)
                        .font(regular(11.5))
                        .color(ui_text_secondary()),
                )
                .wrap(),
            );
        } else if pending_restart {
            let restart_msg = pick_lang(
                lang,
                [
                    "Restart MotlySCL to switch graphics renderer.",
                    "Khởi động lại MotlySCL để áp dụng trình kết xuất mới.",
                    "MotlySCL neu starten, um den Grafik-Renderer zu wechseln.",
                    "Перезапустите MotlySCL, чтобы применить выбранный рендерер.",
                    "Reinicia MotlySCL para cambiar el renderizador gráfico.",
                    "请重启 MotlySCL 以切换图形渲染后端。",
                ],
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(restart_msg)
                        .font(regular(11.5))
                        .color(semantic_amber()),
                )
                .wrap(),
            );
        } else {
            let active_msg = if active_sw {
                pick_lang(
                    lang,
                    [
                        "Active: Software CPU renderer (softbuffer + egui_software_backend, zero OpenGL/Mesa drivers).",
                        "Đang hoạt động: Software CPU renderer (softbuffer + egui_software_backend, không nạp driver OpenGL/Mesa).",
                        "Aktiv: CPU-Software-Renderer (softbuffer + egui_software_backend, ohne OpenGL/Mesa-Treiber).",
                        "Активен: программный рендерер ЦП (softbuffer + egui_software_backend, без драйверов OpenGL/Mesa).",
                        "Activo: renderizador por CPU (softbuffer + egui_software_backend, sin drivers OpenGL/Mesa).",
                        "当前运行：CPU 软件渲染（softbuffer + egui_software_backend，未加载 OpenGL/Mesa 驱动）。",
                    ],
                )
            } else {
                pick_lang(
                    lang,
                    [
                        "Active: Hardware OpenGL renderer (egui_glow).",
                        "Đang hoạt động: OpenGL phần cứng (egui_glow).",
                        "Aktiv: Hardware-OpenGL-Renderer (egui_glow).",
                        "Активен: аппаратный рендерер OpenGL (egui_glow).",
                        "Activo: renderizador OpenGL por hardware (egui_glow).",
                        "当前运行：硬件 OpenGL 渲染（egui_glow）。",
                    ],
                )
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(active_msg)
                        .font(regular(11.5))
                        .color(ui_text_secondary()),
                )
                .wrap(),
            );
        }
    });
}

fn render_notifications_card(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);
    let ram_note = if cfg!(target_os = "macos") {
        s.perf_notif_ram_macos_badge
    } else {
        s.perf_notif_ram_idle_badge
    };

    section_card_with_footer(
        ui,
        s.perf_notif_card_title,
        s.perf_notif_card_sub,
        s.perf_notif_card_footer,
        |ui| {
            if setting_toggle_row_badged(
                ui,
                "perf_track_notifications",
                s.perf_notif_enable_title,
                s.perf_notif_enable_sub,
                Some((ram_note, ui_text_muted())),
                &mut config.enable_track_notifications,
                accent,
            ) {
                action.config_changed = true;
            }

            if config.enable_track_notifications {
                card_divider(ui);

                ui.add(
                    egui::Label::new(
                        egui::RichText::new(s.perf_notif_scope_label)
                            .font(semibold(12.5))
                            .color(ui_text_primary()),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
                let scope_labels = TrackNotificationScope::ALL.map(|sc| sc.label(lang));
                let scope_idx = TrackNotificationScope::ALL
                    .iter()
                    .position(|&sc| sc == config.track_notification_scope)
                    .unwrap_or(0);
                if let Some(next) = segmented_control(
                    ui,
                    "motly_perf_notif_scope_seg",
                    &scope_labels,
                    scope_idx,
                    accent,
                ) {
                    config.track_notification_scope = TrackNotificationScope::ALL[next];
                    action.config_changed = true;
                }

                card_divider(ui);

                if setting_toggle_row_badged(
                    ui,
                    "perf_track_notif_artwork",
                    s.perf_notif_artwork_title,
                    s.perf_notif_artwork_sub,
                    Some((s.perf_notif_artwork_badge, ui_text_muted())),
                    &mut config.track_notification_artwork,
                    accent,
                ) {
                    action.config_changed = true;
                }

                card_divider(ui);

                let row_avail = ui.available_width().max(120.0);
                let btn_w = measure_settings_button_width(ui, s.perf_notif_test_btn, false);
                let inline_notif_row = row_avail >= 24.0 + 90.0 + btn_w + 12.0;
                if inline_notif_row {
                    let hint_w = row_avail - 24.0 - btn_w - 12.0;
                    horizontal_bar_row(ui, SETTINGS_CTRL_H, |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let (icon_slot, _) =
                            ui.allocate_exact_size(vec2(16.0, SETTINGS_CTRL_H), Sense::hover());
                        ui.add_space(8.0);
                        let hint_resp = ui.allocate_ui_with_layout(
                            vec2(hint_w, SETTINGS_CTRL_H),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(hint_w);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(s.perf_notif_test_hint)
                                            .font(regular(11.5))
                                            .color(ui_text_secondary()),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                        let center_y = hint_resp.response.rect.center().y;
                        paint_lucide(
                            ui.ctx(),
                            ui.painter(),
                            LUCIDE_BELL,
                            pos2(icon_slot.center().x, center_y),
                            14.0,
                            ui_text_secondary(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if settings_button(ui, s.perf_notif_test_btn, false, accent).clicked() {
                                action.test_track_notification = true;
                            }
                        });
                    });
                } else {
                    horizontal_bar_row(ui, 20.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let (icon_slot, _) = ui.allocate_exact_size(vec2(16.0, 20.0), Sense::hover());
                        ui.add_space(8.0);
                        let hint_w = (row_avail - 24.0).max(60.0);
                        let hint_resp = ui.allocate_ui_with_layout(
                            vec2(hint_w, 20.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_max_width(hint_w);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(s.perf_notif_test_hint)
                                            .font(regular(11.5))
                                            .color(ui_text_secondary()),
                                    )
                                    .wrap(),
                                );
                            },
                        );
                        paint_lucide(
                            ui.ctx(),
                            ui.painter(),
                            LUCIDE_BELL,
                            pos2(icon_slot.center().x, hint_resp.response.rect.center().y),
                            14.0,
                            ui_text_secondary(),
                        );
                    });
                    ui.add_space(6.0);
                    if settings_button(ui, s.perf_notif_test_btn, false, accent).clicked() {
                        action.test_track_notification = true;
                    }
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PERF_FEATURE_COUNT;

    #[test]
    fn feature_clusters_cover_all_perf_features_and_master_toggles_work() {
        let mut cfg = AppConfig::default();
        let sum_totals = visual_cluster_counts(&cfg).1
            + audio_cluster_counts(&cfg).1
            + network_cluster_counts(&cfg).1
            + interface_cluster_counts(&cfg).1;
        assert_eq!(sum_totals, PERF_FEATURE_COUNT);

        let sum_on_default = visual_cluster_counts(&cfg).0
            + audio_cluster_counts(&cfg).0
            + network_cluster_counts(&cfg).0
            + interface_cluster_counts(&cfg).0;
        assert_eq!(sum_on_default, PERF_FEATURE_COUNT);
        assert_eq!(
            ClusterToggleState::from_counts(
                visual_cluster_counts(&cfg).0,
                visual_cluster_counts(&cfg).1
            ),
            ClusterToggleState::AllOn
        );

        // Turning off every cluster reproduces exact Ultra-Lite cleanly
        set_visual_cluster(&mut cfg, false);
        set_audio_cluster(&mut cfg, false);
        set_network_cluster(&mut cfg, false);
        set_interface_cluster(&mut cfg, false);
        assert!(is_exact_ultra_lite_profile(&cfg));
        // Switching artwork to Off must unselect Ultra-Lite and stay Off when turning visual cluster off
        cfg.artwork_mode = ArtworkMode::Off;
        assert!(cfg.is_ultra_lite());
        assert!(!is_exact_ultra_lite_profile(&cfg));
        set_visual_cluster(&mut cfg, false);
        assert_eq!(cfg.artwork_mode, ArtworkMode::Off);
        cfg.artwork_mode = ArtworkMode::NowPlayingOnly;
        assert!(is_exact_ultra_lite_profile(&cfg));
        assert_eq!(visual_cluster_counts(&cfg).0, 0);
        assert_eq!(audio_cluster_counts(&cfg).0, 0);
        assert_eq!(network_cluster_counts(&cfg).0, 0);
        assert_eq!(interface_cluster_counts(&cfg).0, 0);

        // Partial cluster state toggles ON next, AllOn toggles OFF next
        cfg.enable_eq = true;
        let st = ClusterToggleState::from_counts(audio_cluster_counts(&cfg).0, 6);
        assert_eq!(st, ClusterToggleState::Partial);
        assert!(st.next_target());
        assert!(!ClusterToggleState::AllOn.next_target());
        assert!(ClusterToggleState::AllOff.next_target());
    }

    #[test]
    fn balanced_profile_checks_all_21_flags() {
        let mut cfg = AppConfig::default();
        assert!(!is_balanced_profile(&cfg));

        apply_balanced_profile(&mut cfg);
        assert!(is_balanced_profile(&cfg));

        // Flipping any previously-ignored flag must invalidate Balanced detection
        cfg.enable_bookmarks = false;
        assert!(!is_balanced_profile(&cfg));
        cfg.enable_bookmarks = true;
        cfg.enable_speed_pitch = false;
        assert!(!is_balanced_profile(&cfg));
        cfg.enable_speed_pitch = true;
        cfg.enable_normalization = false;
        assert!(!is_balanced_profile(&cfg));
        cfg.enable_normalization = true;
        cfg.enable_miniplayer = false;
        assert!(!is_balanced_profile(&cfg));
        cfg.enable_miniplayer = true;
        cfg.enable_animations = false;
        assert!(!is_balanced_profile(&cfg));
        cfg.enable_animations = true;
        assert!(is_balanced_profile(&cfg));
    }

    #[test]
    fn notifications_opt_in_does_not_skew_profiles_and_ultra_lite_disables_it() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.enable_track_notifications);
        assert_eq!(cfg.disabled_feature_count(), 0);

        cfg.enable_track_notifications = true;
        assert_eq!(cfg.disabled_feature_count(), 0);

        apply_balanced_profile(&mut cfg);
        assert!(is_balanced_profile(&cfg));
        assert!(cfg.enable_track_notifications);

        cfg.apply_ultra_lite();
        assert!(!cfg.enable_track_notifications);
        assert!(is_exact_ultra_lite_profile(&cfg));

        // Enabling notifications inside Ultra-Lite unselects the exact Ultra-Lite segment so
        // clicking Ultra-Lite again can turn notifications back off cleanly.
        cfg.enable_track_notifications = true;
        assert!(cfg.is_ultra_lite());
        assert!(!is_exact_ultra_lite_profile(&cfg));
        cfg.apply_ultra_lite();
        assert!(!cfg.enable_track_notifications);
        assert!(is_exact_ultra_lite_profile(&cfg));
    }
}
