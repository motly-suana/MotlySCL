// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> About tab: app info & diagnostics paths, Privacy & Diagnostics opt-out
//! toggles (`sync_play_history`, `enable_crash_log`), and one-shot update checker.

use egui::{vec2, Color32, Sense, Ui};

use crate::config::AppConfig;
use crate::i18n::{tr, update_channel_hint, wrapped_export_btn_label, Language};
use crate::ui::icons::paint_app_icon;
use crate::ui::settings::primitives::{
    about_kv_row, pick_lang, section_card, section_card_with_footer, setting_toggle_row,
    settings_button, settings_button_enabled,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{bold, regular, ui_text_primary, ui_text_secondary};
use crate::ui::widgets::card_divider;
use crate::updater::{InstallChannel, UpdateInfo};

#[allow(clippy::too_many_arguments)]
pub fn render_about_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    cfg_path: &str,
    data_dir: &str,
    cache_path: &str,
    crash_log_path: &str,
    storage_mode: crate::paths::StorageMode,
    available_update: Option<&UpdateInfo>,
    install_channel: InstallChannel,
    update_check_busy: bool,
    update_status_msg: Option<&str>,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);
    let mode_lbl = match storage_mode {
        crate::paths::StorageMode::Installed => s.storage_mode_setup,
        crate::paths::StorageMode::Portable => s.storage_mode_portable,
    };

    section_card(ui, "", "", |ui| {
        let header_w = ui.available_width().max(160.0);
        ui.allocate_ui_with_layout(
            vec2(header_w, 48.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(48.0);
                ui.spacing_mut().item_spacing.x = 12.0;
                let (mr, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                paint_app_icon(ui.ctx(), ui.painter(), mr, 1.0);
                let text_w = (header_w - 60.0).max(100.0);
                let title_str = format!("MotlySCL v{}", env!("CARGO_PKG_VERSION"));
                let title_h = ui
                    .painter()
                    .layout(title_str.clone(), bold(16.5), Color32::PLACEHOLDER, text_w)
                    .size()
                    .y;
                let desc_h = ui
                    .painter()
                    .layout(
                        s.about_desc.to_string(),
                        regular(12.0),
                        Color32::PLACEHOLDER,
                        text_w,
                    )
                    .size()
                    .y;
                let top_pad = ((48.0 - (title_h + 2.0 + desc_h)) * 0.5).max(0.0);
                // Pass `48.0` height (NOT `0.0`) so `egui`'s centered horizontal row does not
                // shift the `top_down` text block downward by `+24px`.
                ui.allocate_ui_with_layout(
                    vec2(text_w, 48.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if top_pad > 0.5 {
                            ui.add_space(top_pad);
                        }
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(title_str)
                                    .font(bold(16.5))
                                    .color(ui_text_primary()),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(s.about_desc)
                                    .font(regular(12.0))
                                    .color(ui_text_secondary()),
                            )
                            .wrap(),
                        );
                    },
                );
            },
        );

        card_divider(ui);
        let engine_text = if crate::platform::render::is_software_renderer_active() {
            pick_lang(
                lang,
                [
                    "Engine: winit + softbuffer + egui_software_backend (CPU) + rodio/symphonia + rustls (zero Electron, zero WebView2).",
                    "Nhân xử lý: winit + softbuffer + egui_software_backend (CPU) + rodio/symphonia + rustls (không Electron, không WebView2).",
                    "Engine: winit + softbuffer + egui_software_backend (CPU) + rodio/symphonia + rustls (ohne Electron, ohne WebView2).",
                    "Движок: winit + softbuffer + egui_software_backend (CPU) + rodio/symphonia + rustls (без Electron и WebView2).",
                    "Motor: winit + softbuffer + egui_software_backend (CPU) + rodio/symphonia + rustls (sin Electron, sin WebView2).",
                    "引擎：winit + softbuffer + egui_software_backend (CPU) + rodio/symphonia + rustls（无 Electron / WebView2）。",
                ],
            )
        } else {
            s.about_engine
        };
        about_kv_row(ui, "Engine", engine_text, false);
        card_divider(ui);
        about_kv_row(ui, s.storage_mode_label, mode_lbl, false);
        card_divider(ui);
        if about_kv_row(ui, s.storage_data_dir_label, data_dir, true) {
            action.copy_text = Some(data_dir.to_string());
        }
        card_divider(ui);
        if about_kv_row(
            ui,
            s.about_config_prefix.trim_end_matches(':'),
            cfg_path,
            true,
        ) {
            action.copy_text = Some(cfg_path.to_string());
        }
        card_divider(ui);
        if about_kv_row(
            ui,
            s.about_cache_prefix.trim_end_matches(':'),
            cache_path,
            true,
        ) {
            action.copy_text = Some(cache_path.to_string());
        }
        card_divider(ui);
        if config.enable_crash_log {
            if about_kv_row(
                ui,
                s.about_crash_prefix.trim_end_matches(':'),
                crash_log_path,
                true,
            ) {
                action.copy_text = Some(crash_log_path.to_string());
            }
        } else {
            about_kv_row(
                ui,
                s.about_crash_prefix.trim_end_matches(':'),
                s.transition_mode_off,
                false,
            );
        }
        card_divider(ui);
        about_kv_row(ui, "License", s.about_license, false);

        card_divider(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let changelog_btn_lbl = match lang {
                Language::Vietnamese => "Có gì mới & Lịch sử",
                Language::German => "Neuigkeiten & Verlauf",
                Language::Russian => "Что нового и история",
                Language::Spanish => "Novedades e historial",
                Language::ChineseSimplified => "更新日志与版本对比",
                Language::English => "What's New & Changelog",
            };
            if settings_button(ui, changelog_btn_lbl, false, accent).clicked() {
                action.open_changelog = true;
            }
            if settings_button(ui, &format!("{} (?)", s.shortcuts_title), false, accent).clicked() {
                action.open_shortcuts = true;
            }
            if settings_button(ui, wrapped_export_btn_label(lang), true, accent).clicked() {
                action.export_wrapped = true;
            }
        });
    });

    section_card(ui, s.privacy_card_title, s.privacy_card_sub, |ui| {
        if setting_toggle_row(
            ui,
            "sync_play_history",
            s.privacy_play_history_title,
            s.privacy_play_history_sub,
            &mut config.sync_play_history,
            accent,
        ) {
            action.config_changed = true;
        }
        card_divider(ui);
        if setting_toggle_row(
            ui,
            "enable_crash_log",
            s.privacy_crash_log_title,
            s.privacy_crash_log_sub,
            &mut config.enable_crash_log,
            accent,
        ) {
            action.config_changed = true;
        }
    });

    section_card_with_footer(
        ui,
        s.update_card_title,
        "",
        &update_channel_hint(lang, install_channel),
        |ui| {
            if setting_toggle_row(
                ui,
                "check_updates_on_startup",
                s.update_startup_title,
                s.update_startup_sub,
                &mut config.check_updates_on_startup,
                accent,
            ) {
                action.config_changed = true;
            }
            card_divider(ui);
            let (cl_title, cl_sub) = match lang {
                Language::Vietnamese => (
                    "Tự hiện Có gì mới sau khi cập nhật",
                    "Hiển thị tóm tắt tính năng mới và so sánh bản cũ/mới 1 lần sau khi nâng cấp.",
                ),
                Language::German => (
                    "Neuigkeiten nach Updates automatisch zeigen",
                    "Zeigt nach einem Update einmalig neue Funktionen und Versionsvergleich.",
                ),
                Language::Russian => (
                    "Показывать «Что нового» после обновления",
                    "Один раз показывает новые функции и сравнение версий после обновления.",
                ),
                Language::Spanish => (
                    "Mostrar Novedades tras actualizar",
                    "Muestra un resumen de cambios y comparación de versiones una vez al actualizar.",
                ),
                Language::ChineseSimplified => (
                    "更新后自动显示更新日志",
                    "升级到新版本后首次打开时展示新功能与新旧版本对比。",
                ),
                Language::English => (
                    "Show What's New after updating",
                    "Displays a one-time summary of new features and old-vs-new version comparison after upgrades.",
                ),
            };
            if setting_toggle_row(
                ui,
                "show_changelog_on_update",
                cl_title,
                cl_sub,
                &mut config.show_changelog_on_update,
                accent,
            ) {
                action.config_changed = true;
            }
            card_divider(ui);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                let btn_lbl = if update_check_busy {
                    s.update_checking_btn
                } else {
                    s.update_check_btn
                };
                if settings_button_enabled(ui, btn_lbl, false, accent, !update_check_busy).clicked()
                {
                    action.check_for_updates = true;
                }
                if let Some(upd) = available_update {
                    if settings_button(
                        ui,
                        &format!("{} ({})", s.update_now_btn, upd.tag),
                        true,
                        accent,
                    )
                    .clicked()
                    {
                        action.open_external_url = Some(upd.release_url.clone());
                    }
                    if settings_button(ui, "SHA256SUMS.txt", false, accent).clicked() {
                        action.open_external_url = Some(upd.sha256_sums_url.clone());
                    }
                    if let Some(cmd) = install_channel.package_manager_command() {
                        if settings_button(ui, cmd, false, accent).clicked() {
                            action.copy_text = Some(cmd.to_string());
                        }
                    }
                }
            });
            if let (None, Some(msg)) = (available_update, update_status_msg) {
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(msg)
                            .font(regular(11.5))
                            .color(ui_text_secondary()),
                    )
                    .wrap(),
                );
            }
        },
    );
}
