// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> Audio tab: output device selector, Wi-Fi speakers, streaming quality,
//! playback speed/pitch, loudness normalization, track transitions (Crossfade/AutoMix),
//! and smart queue behavior.

use egui::{vec2, Color32, CornerRadius, CursorIcon, Sense, Stroke, StrokeKind, Ui};

use crate::config::{AppConfig, TransitionMode};
use crate::i18n::{playback_speed_label, tr, transition_duration_label, Language};
use crate::ui::icons::{paint_lucide, LUCIDE_REFRESH, LUCIDE_SPEAKER};
use crate::ui::settings::primitives::{
    section_card, segmented_control, setting_toggle_row, settings_choice_btn, settings_combo_box,
    with_slider_width, RADIUS_CTRL, SETTINGS_CTRL_H,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{
    glass, is_light_theme, regular, semibold, ui_text_muted, ui_text_primary, ui_text_secondary,
};
use crate::ui::widgets::card_divider;

pub fn render_audio_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    output_devices: &[String],
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    // ── Output Device & LAN Cast ─────────────────────────────────────────────
    section_card(ui, s.audio_device_title, s.audio_device_sub, |ui| {
        let avail = ui.available_width().max(160.0);
        let combo_w = (avail - SETTINGS_CTRL_H - 8.0).max(120.0);
        ui.allocate_ui_with_layout(
            vec2(avail, SETTINGS_CTRL_H),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(SETTINGS_CTRL_H);
                ui.spacing_mut().item_spacing.x = 8.0;
                // Own the selected device label so the nested ComboBox callback can mutate
                // `config.output_device` without overlapping immutable borrows (E0502).
                let current_label = config
                    .output_device
                    .as_deref()
                    .unwrap_or(s.system_default)
                    .to_owned();
                // Bound the ComboBox inside a `combo_w`-wide child UI with `settings_combo_box`
                // (`RADIUS_CTRL = 7`, `SETTINGS_CTRL_H = 30`, `.truncate()`) so long device names
                // elide cleanly without pushing or overlapping the Refresh button.
                let combo_h = ui
                    .allocate_ui_with_layout(
                        vec2(combo_w, SETTINGS_CTRL_H),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_max_width(combo_w);
                            let combo_resp = settings_combo_box(
                                ui,
                                "motly_output_device_combo",
                                combo_w,
                                &current_label,
                                |ui| {
                                    let is_def = config.output_device.is_none();
                                    if ui.selectable_label(is_def, s.system_default).clicked()
                                        && !is_def
                                    {
                                        config.output_device = None;
                                        action.output_device_changed = Some(None);
                                        action.config_changed = true;
                                    }
                                    for name in output_devices {
                                        let selected =
                                            config.output_device.as_deref() == Some(name.as_str());
                                        if ui.selectable_label(selected, name).clicked()
                                            && !selected
                                        {
                                            config.output_device = Some(name.clone());
                                            action.output_device_changed = Some(Some(name.clone()));
                                            action.config_changed = true;
                                        }
                                    }
                                },
                            );
                            combo_resp.response.rect.height()
                        },
                    )
                    .inner;

                let ctrl_h = combo_h.max(SETTINGS_CTRL_H);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ctrl_h, ctrl_h), Sense::click());
                    let resp = resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(s.rescan_devices_tip);
                    let light = is_light_theme();
                    let bg = if light {
                        Color32::from_rgba_unmultiplied(
                            18,
                            22,
                            34,
                            if resp.hovered() { 22 } else { 12 },
                        )
                    } else {
                        glass(if resp.hovered() { 0.13 } else { 0.065 })
                    };
                    let border = if light {
                        Color32::from_rgba_unmultiplied(
                            18,
                            22,
                            34,
                            if resp.hovered() { 40 } else { 24 },
                        )
                    } else {
                        glass(if resp.hovered() { 0.19 } else { 0.11 })
                    };
                    ui.painter()
                        .rect_filled(r, CornerRadius::same(RADIUS_CTRL), bg);
                    ui.painter().rect_stroke(
                        r,
                        CornerRadius::same(RADIUS_CTRL),
                        Stroke::new(1.0_f32, border),
                        StrokeKind::Inside,
                    );
                    paint_lucide(
                        ui.ctx(),
                        ui.painter(),
                        LUCIDE_REFRESH,
                        r.center(),
                        14.0,
                        ui_text_primary(),
                    );
                    if resp.clicked() {
                        action.refresh_devices = true;
                    }
                });
            },
        );

        if output_devices.is_empty() {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_SPEAKER,
                    ir.center(),
                    14.0,
                    ui_text_muted(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(s.default_endpoint_note)
                            .font(regular(11.5))
                            .color(ui_text_muted()),
                    )
                    .wrap(),
                );
            });
        }

        card_divider(ui);
        if setting_toggle_row(
            ui,
            "audio_wifi_cast",
            s.perf_wifi_cast_title,
            s.perf_wifi_cast_sub,
            &mut config.enable_wifi_cast,
            accent,
        ) {
            action.features_changed = true;
            action.trim_ram_now = !config.enable_wifi_cast;
            action.config_changed = true;
        }
    });

    // ── Streaming Quality, Playback Speed & Pitch ────────────────────────────
    section_card(ui, s.stream_quality_title, s.stream_quality_sub, |ui| {
        if setting_toggle_row(
            ui,
            "prefer_hq",
            s.prefer_hq_title,
            s.prefer_hq_sub,
            &mut config.prefer_hq,
            accent,
        ) {
            action.config_changed = true;
        }

        if config.enable_speed_pitch {
            card_divider(ui);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(playback_speed_label(lang, config.playback_speed))
                        .font(semibold(12.5))
                        .color(ui_text_primary()),
                )
                .wrap(),
            );
            ui.add_space(5.0);
            const SPEED_PRESETS: [(&str, f32); 5] = [
                ("0.75×", 0.75),
                ("1.00×", 1.0),
                ("1.25×", 1.25),
                ("1.50×", 1.5),
                ("2.00×", 2.0),
            ];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for &(lbl, preset) in &SPEED_PRESETS {
                    let active = (config.playback_speed - preset).abs() < 0.01;
                    if settings_choice_btn(ui, lbl, active, accent).clicked() {
                        config.playback_speed = preset;
                        action.speed_changed = Some(preset);
                        action.config_changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            let mut spd = config.playback_speed;
            let sw = ui.available_width().max(140.0);
            let slider = with_slider_width(ui, sw, |ui| {
                ui.add(
                    egui::Slider::new(&mut spd, 0.5..=2.0)
                        .step_by(0.05)
                        .show_value(false),
                )
            });
            if slider.changed() {
                config.playback_speed = spd;
                action.speed_changed = Some(spd);
            }
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                action.config_changed = true;
            }

            card_divider(ui);
            let pitch_title = match lang {
                Language::Vietnamese => {
                    format!("Cao độ (Pitch): {:+.1} bán cung", config.playback_pitch)
                }
                Language::German => {
                    format!("Tonhöhe (Pitch): {:+.1} Halbtöne", config.playback_pitch)
                }
                Language::Russian => {
                    format!("Высота тона (Pitch): {:+.1} полут.", config.playback_pitch)
                }
                Language::Spanish => {
                    format!("Tono (Pitch): {:+.1} semitonos", config.playback_pitch)
                }
                Language::ChineseSimplified => {
                    format!("变调 (Pitch)：{:+.1} 半音", config.playback_pitch)
                }
                Language::English => {
                    format!("Pitch Shift: {:+.1} semitones", config.playback_pitch)
                }
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(pitch_title)
                        .font(semibold(12.5))
                        .color(ui_text_primary()),
                )
                .wrap(),
            );
            ui.add_space(5.0);
            const PITCH_PRESETS: [(&str, f32); 5] = [
                ("-4 st", -4.0),
                ("-2 st", -2.0),
                ("0 st", 0.0),
                ("+2 st", 2.0),
                ("+4 st", 4.0),
            ];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for &(lbl, semi) in &PITCH_PRESETS {
                    let active = (config.playback_pitch - semi).abs() < 0.05;
                    if settings_choice_btn(ui, lbl, active, accent).clicked() {
                        config.playback_pitch = semi;
                        action.pitch_changed = Some(semi);
                        action.config_changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            let mut pitch = config.playback_pitch;
            let pw = ui.available_width().max(140.0);
            let p_slider = with_slider_width(ui, pw, |ui| {
                ui.add(
                    egui::Slider::new(&mut pitch, -12.0..=12.0)
                        .step_by(0.5)
                        .show_value(false),
                )
            });
            if p_slider.changed() {
                config.playback_pitch = pitch;
                action.pitch_changed = Some(pitch);
            }
            if p_slider.drag_stopped() || (p_slider.changed() && !p_slider.dragged()) {
                action.config_changed = true;
            }
        }

        if config.enable_normalization {
            card_divider(ui);
            if setting_toggle_row(
                ui,
                "normalize_volume",
                s.norm_title,
                s.norm_sub,
                &mut config.normalize_volume,
                accent,
            ) {
                action.normalize_changed = Some(config.normalize_volume);
                action.config_changed = true;
            }
        }
    });

    // ── Track Transitions & AutoMix ──────────────────────────────────────────
    if config.enable_transitions {
        section_card(ui, s.transition_card_title, s.transition_card_sub, |ui| {
            let mode_labels = [
                s.transition_mode_off,
                s.transition_mode_crossfade,
                s.transition_mode_automix,
            ];
            let cur_idx = TransitionMode::ALL
                .iter()
                .position(|&m| m == config.transition_mode)
                .unwrap_or(0);
            if let Some(next_idx) = segmented_control(
                ui,
                "settings_transition_mode",
                &mode_labels,
                cur_idx,
                accent,
            ) {
                config.transition_mode = TransitionMode::ALL[next_idx];
                action.transition_changed = true;
                action.config_changed = true;
            }

            ui.add_space(6.0);
            let mode_desc = match config.transition_mode {
                TransitionMode::Off => s.transition_desc_off,
                TransitionMode::Crossfade => s.transition_desc_crossfade,
                TransitionMode::AutoMix => s.transition_desc_automix,
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(mode_desc)
                        .font(regular(11.5))
                        .color(ui_text_secondary()),
                )
                .wrap(),
            );

            if config.transition_mode != TransitionMode::Off {
                card_divider(ui);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(transition_duration_label(
                            lang,
                            config.transition_secs,
                        ))
                        .font(semibold(12.5))
                        .color(ui_text_primary()),
                    )
                    .wrap(),
                );
                ui.add_space(5.0);
                const CROSSFADE_PRESETS: [(&str, f32); 3] = [("3s", 3.0), ("5s", 5.0), ("8s", 8.0)];
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for &(lbl, preset) in &CROSSFADE_PRESETS {
                        let active = (config.transition_secs - preset).abs() < 0.05;
                        if settings_choice_btn(ui, lbl, active, accent).clicked() {
                            config.transition_secs = preset;
                            action.transition_changed = true;
                            action.config_changed = true;
                        }
                    }
                });
                ui.add_space(6.0);
                let mut secs = config.transition_secs;
                let tw = ui.available_width().max(140.0);
                let t_slider = with_slider_width(ui, tw, |ui| {
                    ui.add(
                        egui::Slider::new(&mut secs, 2.0..=10.0)
                            .step_by(0.5)
                            .show_value(false),
                    )
                });
                if t_slider.changed() {
                    config.transition_secs = secs;
                    action.transition_changed = true;
                }
                if t_slider.drag_stopped() || (t_slider.changed() && !t_slider.dragged()) {
                    action.config_changed = true;
                }
            }
        });
    }

    // ── Smart Queue ──────────────────────────────────────────────────────────
    section_card(ui, s.settings_queue_title, "", |ui| {
        if setting_toggle_row(
            ui,
            "keep_manual_queue_on_play",
            s.settings_keep_manual_queue,
            s.settings_keep_manual_queue_sub,
            &mut config.keep_manual_queue_on_play,
            accent,
        ) {
            action.config_changed = true;
        }
    });
}
