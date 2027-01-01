// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> Storage tab: storage mode & data directory, audio cache meter & LRU cap,
//! and Danger Zone Factory Reset trigger.

use egui::{vec2, Color32, CornerRadius, Rect, Sense, Ui};

use crate::config::{AppConfig, CACHE_LIMIT_PRESETS_MB};
use crate::i18n::{cache_folder_label, cache_used_label, tr};
use crate::ui::settings::primitives::{
    about_kv_row, section_card, settings_button, settings_choice_btn, settings_danger_button,
    RADIUS_MICRO,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{glass, is_light_theme, regular, semibold, ui_text_muted, ui_text_primary};
use crate::ui::widgets::{card_divider, horizontal_bar_row};

#[allow(clippy::too_many_arguments)]
pub fn render_storage_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    cache_bytes: u64,
    cache_tracks: usize,
    data_dir: &str,
    cache_path: &str,
    storage_mode: crate::paths::StorageMode,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);
    let mb = cache_bytes as f64 / (1024.0 * 1024.0);
    let limit_mb = config.audio_cache_limit_mb.max(1) as f64;
    let frac = (mb / limit_mb).clamp(0.0, 1.0) as f32;
    let mode_lbl = match storage_mode {
        crate::paths::StorageMode::Installed => s.storage_mode_setup,
        crate::paths::StorageMode::Portable => s.storage_mode_portable,
    };

    // ── Storage Mode & Data Location ─────────────────────────────────────────
    section_card(ui, s.tab_storage, "", |ui| {
        about_kv_row(ui, s.storage_mode_label, mode_lbl, false);
        card_divider(ui);
        if about_kv_row(ui, s.storage_data_dir_label, data_dir, true) {
            action.copy_text = Some(data_dir.to_string());
        }
    });

    // ── Audio Cache Storage Meter ────────────────────────────────────────────
    section_card(ui, s.cache_title, s.cache_sub, |ui| {
        let lim_lbl = if config.audio_cache_limit_mb >= 1024
            && config.audio_cache_limit_mb.is_multiple_of(1024)
        {
            format!("/ {} GB", config.audio_cache_limit_mb / 1024)
        } else {
            format!("/ {} MB", config.audio_cache_limit_mb)
        };
        let used_lbl = cache_used_label(lang, mb, cache_tracks);
        let row_w = ui.available_width();
        let left_w = (row_w - 86.0).max(110.0);
        horizontal_bar_row(ui, 20.0, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                vec2(left_w, 20.0),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    ui.set_max_width(left_w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(used_lbl)
                                .font(semibold(13.5))
                                .color(ui_text_primary()),
                        )
                        .wrap(),
                    );
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(lim_lbl)
                        .font(regular(12.0))
                        .color(ui_text_muted()),
                );
            });
        });
        ui.add_space(8.0);

        let (bar_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        let track_bg = if is_light_theme() {
            Color32::from_rgba_unmultiplied(18, 22, 34, 18)
        } else {
            glass(0.09)
        };
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same(RADIUS_MICRO), track_bg);
        let fill_w = (bar_rect.width() * frac).max(if mb > 0.01 { 8.0 } else { 0.0 });
        if fill_w > 0.5 {
            let fill_rect = Rect::from_min_size(bar_rect.min, vec2(fill_w, bar_rect.height()));
            ui.painter()
                .rect_filled(fill_rect, CornerRadius::same(RADIUS_MICRO), accent);
        }

        card_divider(ui);

        ui.add(
            egui::Label::new(
                egui::RichText::new(s.cache_limit_title)
                    .font(semibold(12.5))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for &limit in CACHE_LIMIT_PRESETS_MB {
                let lbl = if limit >= 1024 && limit.is_multiple_of(1024) {
                    format!("{} GB", limit / 1024)
                } else {
                    format!("{limit} MB")
                };
                if settings_choice_btn(ui, &lbl, config.audio_cache_limit_mb == limit, accent)
                    .clicked()
                    && config.audio_cache_limit_mb != limit
                {
                    config.audio_cache_limit_mb = limit;
                    action.config_changed = true;
                    action.cache_limit_changed = true;
                }
            }
        });

        card_divider(ui);

        ui.add(
            egui::Label::new(
                egui::RichText::new(cache_folder_label(lang, cache_path))
                    .font(regular(11.5))
                    .color(ui_text_muted()),
            )
            .wrap(),
        );
        ui.add_space(10.0);
        if settings_button(ui, s.clear_cache_btn, false, accent).clicked() {
            action.clear_cache = true;
        }
    });

    // ── Danger Zone: 1-Click Factory Reset / Delete All Data ─────────────────
    section_card(ui, s.danger_zone_title, s.danger_zone_sub, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if settings_danger_button(ui, s.reset_data_btn).clicked() {
                action.open_reset_modal = true;
            }
        });
    });
}
