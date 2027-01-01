// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> Equalizer & Audio FX tab:
//! - 10-band RBJ Graphic Equalizer with theme-adaptive curve canvas and collision-free ±12 dB
//!   band sliders.
//! - Atomic custom preset chips (name + integrated `×` button never wrap apart) with unified
//!   `30px` input and action button.
//! - Delegates Punchy Bass Boost and Space Reverb cards to `audio_fx_view`.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui,
};

use crate::audio::eq::{preset_name, sample_response_curve, BANDS, BAND_LABELS, MAX_DB, PRESETS};
use crate::config::{AppConfig, CustomEqPreset};
use crate::i18n::{eq_preset_label, tr, Language};
use crate::ui::audio_fx_view::{render_bass_boost_card, render_space_reverb_card};
use crate::ui::icons::{paint_lucide, LUCIDE_X};
use crate::ui::settings::primitives::{
    choice_chip_colors, framed_text_input, measure_settings_button_width,
    resolve_input_row_box_width, section_card, setting_toggle_row, settings_button_enabled,
    settings_choice_btn, RADIUS_CTRL, SETTINGS_CTRL_H,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{
    anim_bool, ease_out_cubic, glass, is_light_theme, regular, semibold, ui_text_muted,
    ui_text_primary, ui_text_secondary, with_alpha,
};
use crate::ui::widgets::{card_divider, text_elided_vcenter};

pub fn render_equalizer_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    eq_preset_name: &mut String,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    if config.enable_eq {
        section_card(ui, s.eq_title, s.eq_sub, |ui| {
            if setting_toggle_row(
                ui,
                "eq_enabled",
                s.eq_enable,
                "",
                &mut config.eq_enabled,
                accent,
            ) {
                action.eq_changed = true;
                action.config_changed = true;
            }
            card_divider(ui);
            if setting_toggle_row(
                ui,
                "eq_noclip",
                s.eq_anti_clip,
                "",
                &mut config.eq_no_clip,
                accent,
            ) {
                action.eq_changed = true;
                action.config_changed = true;
            }

            card_divider(ui);
            // Built-in EQ presets
            let cur_preset = preset_name(&config.eq_gains);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (name, preset_gains) in PRESETS {
                    let selected = cur_preset == Some(name);
                    if settings_choice_btn(ui, eq_preset_label(lang, name), selected, accent)
                        .clicked()
                    {
                        config.eq_gains = preset_gains;
                        if name != "Flat" {
                            config.eq_enabled = true;
                        }
                        action.eq_changed = true;
                        action.config_changed = true;
                    }
                }
            });

            // ── User-saved custom presets ────────────────────────────────────
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.eq_custom_presets)
                        .font(semibold(12.0))
                        .color(ui_text_secondary()),
                )
                .wrap(),
            );
            ui.add_space(5.0);
            let name_taken = |name: &str| PRESETS.iter().any(|(built_in, _)| *built_in == name);
            let avail = ui.available_width().max(140.0);
            let save_btn_w = measure_settings_button_width(ui, s.eq_save_preset, true);
            let (inline_save, box_w) = resolve_input_row_box_width(avail, save_btn_w + 10.0, 140.0);
            let save_clicked = if inline_save {
                ui.allocate_ui_with_layout(
                    vec2(avail, SETTINGS_CTRL_H),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        let edit = framed_text_input(
                            ui,
                            "motly_eq_preset_name",
                            eq_preset_name,
                            s.eq_preset_name_ph,
                            box_w,
                            accent,
                        );
                        let can_save = !eq_preset_name.trim().is_empty();
                        settings_button_enabled(ui, s.eq_save_preset, true, accent, can_save)
                            .clicked()
                            || (can_save
                                && edit.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    },
                )
                .inner
            } else {
                let edit = framed_text_input(
                    ui,
                    "motly_eq_preset_name",
                    eq_preset_name,
                    s.eq_preset_name_ph,
                    box_w,
                    accent,
                );
                let can_save = !eq_preset_name.trim().is_empty();
                let enter_save = can_save
                    && edit.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_space(6.0);
                settings_button_enabled(ui, s.eq_save_preset, true, accent, can_save).clicked()
                    || enter_save
            };
            if save_clicked {
                let name = eq_preset_name.trim().to_string();
                if name.is_empty() {
                    // Guard against empty preset creation if input was cleared mid-frame.
                } else if name_taken(&name) {
                    action.eq_preset_name_taken = true;
                } else {
                    let gains = config.eq_gains;
                    if let Some(existing) =
                        config.custom_eq_presets.iter_mut().find(|p| p.name == name)
                    {
                        existing.gains = gains;
                    } else {
                        config
                            .custom_eq_presets
                            .push(CustomEqPreset { name, gains });
                    }
                    eq_preset_name.clear();
                    action.eq_preset_saved = true;
                    action.config_changed = true;
                }
            }

            if !config.custom_eq_presets.is_empty() {
                ui.add_space(8.0);
                let del_tip = match lang {
                    Language::Vietnamese => "Xóa preset",
                    Language::German => "Preset löschen",
                    Language::Russian => "Удалить пресет",
                    Language::Spanish => "Eliminar preset",
                    Language::ChineseSimplified => "删除预设",
                    Language::English => "Delete preset",
                };
                let mut delete_idx: Option<usize> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (idx, preset) in config.custom_eq_presets.iter().enumerate() {
                        let selected = preset.gains == config.eq_gains && cur_preset.is_none();
                        let (picked, deleted) =
                            custom_preset_chip(ui, idx, &preset.name, selected, del_tip, accent);
                        if picked {
                            config.eq_gains = preset.gains;
                            config.eq_enabled = true;
                            action.eq_changed = true;
                            action.config_changed = true;
                        }
                        if deleted {
                            delete_idx = Some(idx);
                        }
                    }
                });
                if let Some(idx) = delete_idx {
                    config.custom_eq_presets.remove(idx);
                    action.eq_preset_deleted = true;
                    action.config_changed = true;
                }
            }

            ui.add_space(12.0);
            // Live Frequency Response Curve Canvas (theme-adaptive in both Light & Dark!)
            let graph_w = ui.available_width();
            let (graph_rect, _) = ui.allocate_exact_size(vec2(graph_w, 92.0), Sense::hover());
            let p = ui.painter();
            let light = is_light_theme();
            let canvas_bg = if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, 12)
            } else {
                Color32::from_rgba_unmultiplied(6, 7, 12, 130)
            };
            let canvas_border = if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, 22)
            } else {
                glass(0.08)
            };
            p.rect_filled(graph_rect, CornerRadius::same(RADIUS_CTRL), canvas_bg);
            p.rect_stroke(
                graph_rect,
                CornerRadius::same(RADIUS_CTRL),
                Stroke::new(1.0_f32, canvas_border),
                StrokeKind::Inside,
            );

            for db in [-6.0f32, 0.0, 6.0] {
                let y = graph_rect.center().y - (db / MAX_DB) * (graph_rect.height() * 0.42);
                let line_col = if light {
                    Color32::from_rgba_unmultiplied(18, 22, 34, if db == 0.0 { 36 } else { 15 })
                } else {
                    glass(if db == 0.0 { 0.16 } else { 0.06 })
                };
                p.hline(
                    graph_rect.left() + 8.0..=graph_rect.right() - 8.0,
                    y,
                    Stroke::new(1.0_f32, line_col),
                );
            }

            let active_gains = if config.eq_enabled {
                config.eq_gains
            } else {
                [0.0; 10]
            };
            let curve_col = if config.eq_enabled {
                accent
            } else {
                ui_text_muted()
            };
            let steps = 72;
            let f_min = 24.0f32;
            let f_max = 18_500.0f32;
            let curve_db = sample_response_curve::<73>(&active_gains, f_min, f_max);
            let mut pts = Vec::with_capacity(curve_db.len());
            for (k, &raw_db) in curve_db.iter().enumerate() {
                let frac = k as f32 / steps as f32;
                let db = raw_db.clamp(-MAX_DB, MAX_DB);
                let x = egui::lerp(
                    (graph_rect.left() + 10.0)..=(graph_rect.right() - 10.0),
                    frac,
                );
                let y = graph_rect.center().y - (db / MAX_DB) * (graph_rect.height() * 0.42);
                pts.push(pos2(x, y));
            }
            p.add(Shape::line(pts, Stroke::new(2.0_f32, curve_col)));

            for (i, &hz) in BANDS.iter().enumerate() {
                let frac = (hz / f_min).ln() / (f_max / f_min).ln();
                let x = egui::lerp(
                    (graph_rect.left() + 10.0)..=(graph_rect.right() - 10.0),
                    frac,
                );
                let y = graph_rect.center().y
                    - (active_gains[i] / MAX_DB) * (graph_rect.height() * 0.42);
                p.circle_filled(pos2(x, y), 3.2, curve_col);
            }

            ui.add_space(12.0);
            // 10 Interactive Vertical Band Sliders with generous 24px top/bottom clearance so
            // hovered ±12 dB knobs (r = 7.0) NEVER collide with dB readouts or frequency labels.
            let avail_w = ui.available_width();
            let col_w = (avail_w / 10.0).max(34.0);
            let total_eq_w = (col_w * 10.0).max(avail_w);
            let slider_h = 128.0;
            let top_pad = 24.0;
            let bot_pad = 24.0;
            #[allow(clippy::needless_range_loop)]
            let mut paint_bands = |ui: &mut Ui| {
                let (sliders_rect, _) = ui.allocate_exact_size(
                    vec2(total_eq_w, slider_h + top_pad + bot_pad),
                    Sense::hover(),
                );

                for i in 0..10 {
                    let col_x = sliders_rect.left() + (i as f32 + 0.5) * col_w;
                    let track_rect = Rect::from_center_size(
                        pos2(col_x, sliders_rect.top() + top_pad + slider_h * 0.5),
                        vec2(26.0, slider_h),
                    );
                    let resp = ui
                        .interact(
                            track_rect,
                            Id::new(("motly_eq_band", i)),
                            Sense::click_and_drag(),
                        )
                        .on_hover_cursor(CursorIcon::ResizeVertical);

                    if resp.double_clicked() {
                        config.eq_gains[i] = 0.0;
                        action.eq_changed = true;
                        action.config_changed = true;
                    } else if let Some(ptr) = resp.interact_pointer_pos() {
                        if resp.dragged() || resp.clicked() {
                            let norm =
                                1.0 - ((ptr.y - track_rect.top()) / slider_h).clamp(0.0, 1.0);
                            let raw_db = (norm * 2.0 - 1.0) * MAX_DB;
                            let snapped = (raw_db * 2.0).round() * 0.5;
                            if (config.eq_gains[i] - snapped).abs() > 0.01 {
                                config.eq_gains[i] = snapped;
                                if !config.eq_enabled {
                                    config.eq_enabled = true;
                                }
                                action.eq_changed = true;
                            }
                        }
                    }
                    if resp.drag_stopped() || resp.clicked() {
                        action.config_changed = true;
                    }

                    let gain = config.eq_gains[i];
                    let rail = Rect::from_center_size(track_rect.center(), vec2(4.0, slider_h));
                    let rail_bg = if light {
                        Color32::from_rgba_unmultiplied(18, 22, 34, 24)
                    } else {
                        glass(0.12)
                    };
                    ui.painter()
                        .rect_filled(rail, CornerRadius::same(2), rail_bg);

                    let mid_y = track_rect.center().y;
                    let knob_y = mid_y - (gain / MAX_DB) * (slider_h * 0.5);
                    let active_fill = if config.eq_enabled {
                        accent
                    } else {
                        ui_text_muted()
                    };
                    let fill_rect = Rect::from_min_max(
                        pos2(rail.left(), knob_y.min(mid_y)),
                        pos2(rail.right(), knob_y.max(mid_y)),
                    );
                    ui.painter()
                        .rect_filled(fill_rect, CornerRadius::same(2), active_fill);
                    let knob_r = if resp.hovered() || resp.dragged() {
                        6.8
                    } else {
                        5.5
                    };
                    ui.painter().circle_filled(
                        pos2(col_x, knob_y),
                        knob_r,
                        if config.eq_enabled {
                            Color32::WHITE
                        } else {
                            ui_text_secondary()
                        },
                    );
                    if config.eq_enabled && light {
                        ui.painter().circle_stroke(
                            pos2(col_x, knob_y),
                            knob_r,
                            Stroke::new(1.25_f32, with_alpha(accent, 0.85)),
                        );
                    }

                    // dB readout top (y = top + 8), frequency label bottom (y = bottom - 8)
                    const EQ_DB_LABELS: [&str; 25] = [
                        "-12", "-11", "-10", "-9", "-8", "-7", "-6", "-5", "-4", "-3", "-2", "-1",
                        "0", "+1", "+2", "+3", "+4", "+5", "+6", "+7", "+8", "+9", "+10", "+11",
                        "+12",
                    ];
                    let db_idx = ((gain.round() as i32).clamp(-12, 12) + 12) as usize;
                    ui.painter().text(
                        pos2(col_x, sliders_rect.top() + 8.0),
                        Align2::CENTER_CENTER,
                        EQ_DB_LABELS[db_idx],
                        regular(10.5),
                        if gain.abs() > 0.05 && config.eq_enabled {
                            ui_text_primary()
                        } else {
                            ui_text_muted()
                        },
                    );
                    ui.painter().text(
                        pos2(col_x, sliders_rect.bottom() - 8.0),
                        Align2::CENTER_CENTER,
                        BAND_LABELS[i],
                        semibold(10.5),
                        ui_text_secondary(),
                    );
                }
            };
            if total_eq_w > avail_w + 1.0 {
                egui::ScrollArea::horizontal()
                    .id_salt("motly_eq_cols_scroll")
                    .auto_shrink([false, true])
                    .show(ui, paint_bands);
            } else {
                paint_bands(ui);
            }
        });
    }

    if config.enable_bass_boost {
        render_bass_boost_card(ui, action, config, accent);
    }

    if config.enable_space_reverb {
        render_space_reverb_card(ui, action, config, accent);
    }
}

/// Atomic custom EQ preset chip with integrated trailing delete `×` zone so the delete button
/// can never wrap onto an orphaned line separate from its preset label.
fn custom_preset_chip(
    ui: &mut Ui,
    idx: usize,
    name: &str,
    selected: bool,
    del_tip: &str,
    accent: Color32,
) -> (bool, bool) {
    let font = if selected {
        semibold(12.0)
    } else {
        regular(12.0)
    };
    let shaped_name = crate::ui::display_text::display_text(name);
    let name_galley =
        ui.painter()
            .layout_no_wrap(shaped_name.into_owned(), font.clone(), Color32::PLACEHOLDER);
    let measured_w = name_galley.size().x;
    let del_w = 22.0;
    let container_w = ui.max_rect().width().max(ui.available_width()).max(80.0);
    let total_w = (measured_w + 18.0 + del_w).min(container_w);
    let (rect, _) = ui.allocate_exact_size(vec2(total_w, 27.0), Sense::hover());

    let main_rect = Rect::from_min_max(rect.min, pos2(rect.right() - del_w, rect.bottom()));
    let del_rect = Rect::from_min_max(pos2(rect.right() - del_w, rect.top()), rect.max);

    let max_text_w = (main_rect.width() - 14.0).max(20.0);
    let mut main_resp = ui
        .interact(main_rect, Id::new(("motly_eq_cpre", idx)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if measured_w > max_text_w {
        main_resp = main_resp.on_hover_text(name);
    }
    let del_resp = ui
        .interact(
            del_rect,
            Id::new(("motly_eq_cpre_del", idx)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(del_tip);

    let h = ease_out_cubic(anim_bool(
        ui.ctx(),
        main_resp.id.with("h"),
        main_resp.hovered() || del_resp.hovered(),
        0.12,
    ));
    let light = is_light_theme();
    let (bg, border, fg) = choice_chip_colors(selected, h, accent);

    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_CTRL), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(RADIUS_CTRL),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    if measured_w <= max_text_w {
        ui.painter().galley(
            pos2(
                main_rect.left() + 8.0,
                rect.center().y - name_galley.size().y * 0.5,
            ),
            name_galley,
            fg,
        );
    } else {
        text_elided_vcenter(
            ui,
            main_rect.left() + 8.0,
            rect.center().y,
            name,
            font,
            fg,
            max_text_w,
        );
    }
    ui.painter().vline(
        del_rect.left(),
        rect.top() + 5.0..=rect.bottom() - 5.0,
        Stroke::new(
            1.0_f32,
            if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, 18)
            } else {
                glass(0.09)
            },
        ),
    );
    let x_col = if del_resp.hovered() {
        ui_text_primary()
    } else {
        ui_text_muted()
    };
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        LUCIDE_X,
        del_rect.center(),
        12.0,
        x_col,
    );

    (main_resp.clicked(), del_resp.clicked())
}
