// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> Lyrics tab: Karaoke mode, Mochy/Apple animation style, Depth Blur toggle,
//! optional LyricsPlus (KPOE) mirror, and local lyrics disk cache management.

use egui::{vec2, Color32, Ui};

use crate::api::lyrics::DEFAULT_LYRICSPLUS_MIRROR;
use crate::config::{AppConfig, LyricsStyle};
use crate::i18n::tr;
use crate::ui::settings::primitives::{
    about_kv_row, framed_text_input, section_card, setting_toggle_row, settings_button,
    settings_choice_btn,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{regular, semibold, ui_text_muted, ui_text_primary, ui_text_secondary};
use crate::ui::widgets::card_divider;

#[allow(clippy::too_many_arguments)]
pub fn render_lyrics_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    lyricsplus_mirror_input: &mut String,
    lyrics_cache_bytes: u64,
    lyrics_cache_tracks: usize,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    // ── Card 1: Playback Display & Built-in Default Providers ────────────────
    section_card(ui, s.lyrics_settings_title, s.lyrics_settings_sub, |ui| {
        if setting_toggle_row(
            ui,
            "settings_lyrics_karaoke",
            s.lyrics_karaoke_toggle_title,
            s.lyrics_karaoke_toggle_sub,
            &mut config.karaoke_lyrics,
            accent,
        ) {
            action.config_changed = true;
        }

        card_divider(ui);

        ui.add(
            egui::Label::new(
                egui::RichText::new(s.lyrics_style_title)
                    .font(semibold(12.5))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.lyrics_style_sub)
                    .font(regular(11.5))
                    .color(ui_text_secondary()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for style in LyricsStyle::ALL {
                if settings_choice_btn(ui, style.label(lang), config.lyrics_style == style, accent)
                    .clicked()
                {
                    config.lyrics_style = style;
                    action.config_changed = true;
                    action.features_changed = true;
                }
            }
        });
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(config.lyrics_style.description(lang))
                    .font(regular(11.5))
                    .color(ui_text_muted()),
            )
            .wrap(),
        );

        card_divider(ui);

        if setting_toggle_row(
            ui,
            "settings_lyrics_blur",
            s.lyrics_blur_toggle_title,
            s.lyrics_blur_toggle_sub,
            &mut config.lyrics_blur,
            accent,
        ) {
            action.config_changed = true;
            action.features_changed = true;
        }
        if config.lyrics_blur
            && (!config.lyrics_style.supports_blur() || !config.enable_backdrop_effects)
        {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.lyrics_blur_disabled_hint)
                        .font(regular(11.0))
                        .color(ui_text_muted()),
                )
                .wrap(),
            );
        }

        card_divider(ui);

        about_kv_row(
            ui,
            s.lyrics_default_sources_label,
            "LRCLIB v2 (Word & Line Sync) · NetEase (YRC / LRC) · Lyrist · Lyrics.ovh",
            false,
        );
    });

    // ── Card 2: Optional LyricsPlus (KPOE) Opt-in Source ─────────────────────
    section_card(ui, s.lyricsplus_card_title, s.lyricsplus_card_sub, |ui| {
        if setting_toggle_row(
            ui,
            "settings_enable_lyricsplus",
            s.lyricsplus_toggle_title,
            s.lyricsplus_toggle_sub,
            &mut config.enable_lyricsplus,
            accent,
        ) {
            action.config_changed = true;
            action.lyrics_source_changed = true;
        }

        card_divider(ui);

        ui.add(
            egui::Label::new(
                egui::RichText::new(s.lyricsplus_mirror_label)
                    .font(regular(12.0))
                    .color(ui_text_muted()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let max_box_w = ui.available_width().max(140.0);
            let box_w = if max_box_w >= 360.0 {
                (max_box_w - 180.0).clamp(160.0, 380.0)
            } else {
                max_box_w
            };
            let edit = framed_text_input(
                ui,
                "lyricsplus_mirror_input",
                lyricsplus_mirror_input,
                DEFAULT_LYRICSPLUS_MIRROR,
                box_w,
                accent,
            );
            let submitted = settings_button(ui, s.lyricsplus_save_btn, true, accent).clicked()
                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if submitted {
                action.save_lyricsplus_mirror = true;
            }
            if settings_button(ui, s.lyricsplus_reset_btn, false, accent).clicked() {
                action.reset_lyricsplus_mirror = true;
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.lyricsplus_privacy_note)
                    .font(regular(11.5))
                    .color(ui_text_muted()),
            )
            .wrap(),
        );
    });

    // ── Card 3: Zero-RAM Lyrics Disk Cache ───────────────────────────────────
    section_card(
        ui,
        s.lyrics_cache_card_title,
        s.lyrics_cache_card_sub,
        |ui| {
            let kb = lyrics_cache_bytes as f64 / 1024.0;
            let size_str = if kb >= 1024.0 {
                format!("{:.2} MB", kb / 1024.0)
            } else {
                format!("{:.1} KB", kb)
            };
            let usage = format!("{size_str} · {lyrics_cache_tracks} / 128");
            about_kv_row(ui, s.lyrics_cache_usage_label, &usage, false);
            ui.add_space(10.0);
            if settings_button(ui, s.lyrics_cache_clear_btn, false, accent).clicked() {
                action.clear_lyrics_cache = true;
            }
        },
    );
}
