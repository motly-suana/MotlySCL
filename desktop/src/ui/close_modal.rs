// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Apple HIG centered Liquid Glass modal prompting the user whether clicking the
//! window close (`X`) button should minimize to the System Tray / Menu Bar or quit.
//!
//! Design & resource invariants:
//! - Zero idle heap allocations; only runs while open or during its closing spring.
//! - Auto-sizes vertically to actual wrapped localized text (DE/RU/ES never clip)
//!   and settles cleanly to `0 Hz` idle once measured height converges within `1 px`.
//! - Never pre-checks "Remember my choice" so first-time users never accidentally lock
//!   in an unintended close behavior (`alerts.md › Agency`).

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, ScrollArea, Sense, Stroke, StrokeKind, Ui,
    Vec2,
};

use crate::i18n::{tr, Language};
use crate::ui::icons::{paint_lucide, LUCIDE_CHECK, LUCIDE_POWER, LUCIDE_SETTINGS, LUCIDE_X};
use crate::ui::overlays::{popover_circle_icon_btn, render_centered_glass_modal};
use crate::ui::settings::primitives::{accent_ink, contrasting_fg};
use crate::ui::theme::{
    bold, glass, is_light_theme, regular, semibold, ui_text_muted, ui_text_primary,
    ui_text_secondary, with_alpha,
};
use crate::ui::widgets::{card_divider, layout_pill_button, pill_button_with_galley};

const CLOSE_MODAL_MAX_W: f32 = 456.0;
const CLOSE_MODAL_INITIAL_H: f32 = 286.0;
const CLOSE_MODAL_MIN_H: f32 = 236.0;
const CLOSE_MODAL_CHROME_PAD_Y: f32 = 38.0;
const HEADER_ICON_SZ: f32 = 22.0;
const HEADER_ICON_GAP: f32 = 4.0;
const HEADER_CLOSE_BTN_SZ: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseModalAction {
    None,
    Cancel,
    MinimizeToTray,
    Quit,
    OpenSettings,
}

/// Renders the centered Liquid Glass close-action confirmation dialog.
pub fn render_close_confirm_modal(
    ctx: &egui::Context,
    accent: Color32,
    dominant_tint: Color32,
    lang: Language,
    remember: &mut bool,
    open_t: f32,
) -> CloseModalAction {
    let mut act = CloseModalAction::None;
    let s = tr(lang);
    let ink = accent_ink(accent);
    let screen = ctx.content_rect();
    let max_h = (screen.height() - 40.0).max(CLOSE_MODAL_MIN_H);
    let height_id = Id::new(("motly_close_modal_h", lang as u8));
    let cached_h = ctx
        .data(|d| d.get_temp::<f32>(height_id))
        .unwrap_or(CLOSE_MODAL_INITIAL_H)
        .clamp(CLOSE_MODAL_MIN_H, max_h);

    let mut measured_content_h: Option<f32> = None;

    let dismissed = render_centered_glass_modal(
        ctx,
        "motly_close_confirm_scrim",
        "motly_close_confirm_modal",
        CLOSE_MODAL_MAX_W,
        cached_h,
        dominant_tint,
        open_t,
        |ui| {
            ScrollArea::vertical()
                .id_salt("motly_close_modal_scroll")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let inner = ui.vertical(|ui| {
                        // Header: Power glyph + direct title + dismiss button.
                        // Shape the wrapped title once with its final color so header_h matches
                        // multi-line localized titles without a second per-frame layout pass.
                        let header_w = ui.available_width();
                        let item_gap = ui.spacing().item_spacing.x;
                        let title_w = (header_w
                            - HEADER_ICON_SZ
                            - HEADER_ICON_GAP
                            - HEADER_CLOSE_BTN_SZ
                            - item_gap * 2.0)
                            .max(80.0);
                        let title_galley = ui.painter().layout(
                            s.close_modal_title.to_string(),
                            bold(16.0),
                            ui_text_primary(),
                            title_w,
                        );
                        let header_h = title_galley.size().y.max(HEADER_CLOSE_BTN_SZ);
                        ui.allocate_ui_with_layout(
                            vec2(header_w, header_h),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let (ir, _) = ui.allocate_exact_size(
                                    Vec2::splat(HEADER_ICON_SZ),
                                    Sense::hover(),
                                );
                                ui.painter().circle_filled(
                                    ir.center(),
                                    HEADER_ICON_SZ * 0.5,
                                    with_alpha(ink, if is_light_theme() { 0.14 } else { 0.18 }),
                                );
                                paint_lucide(
                                    ui.ctx(),
                                    ui.painter(),
                                    LUCIDE_POWER,
                                    ir.center(),
                                    12.5,
                                    ink,
                                );
                                ui.add_space(HEADER_ICON_GAP);
                                ui.allocate_ui_with_layout(
                                    vec2(title_w, header_h),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.add(egui::Label::new(title_galley));
                                    },
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if popover_circle_icon_btn(
                                            ui,
                                            HEADER_CLOSE_BTN_SZ,
                                            LUCIDE_X,
                                            14.0,
                                            ui_text_secondary(),
                                            0.14,
                                            None,
                                        ) {
                                            act = CloseModalAction::Cancel;
                                        }
                                    },
                                );
                            },
                        );

                        ui.add_space(10.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(s.close_modal_desc)
                                    .font(regular(12.5))
                                    .color(ui_text_secondary()),
                            )
                            .wrap(),
                        );

                        ui.add_space(14.0);
                        remember_checkbox_row(ui, s.close_modal_remember, remember, accent);

                        ui.add_space(16.0);
                        let (tray_galley, tray_btn_sz, tray_fg) =
                            layout_pill_button(ui, s.close_modal_tray_btn, true, accent);
                        let (quit_galley, quit_btn_sz, quit_fg) = layout_pill_button(
                            ui,
                            s.close_modal_quit_btn,
                            false,
                            ui_text_secondary(),
                        );
                        let btn_row_h = tray_btn_sz.y.max(quit_btn_sz.y);
                        if tray_btn_sz.x + quit_btn_sz.x + 10.0 <= ui.available_width() {
                            // Bound the right-aligned row strictly to `btn_row_h` so egui does not
                            // stretch `Layout::right_to_left(Align::Center)` to consume all
                            // remaining modal height (which caused a runaway height feedback loop).
                            ui.allocate_ui_with_layout(
                                vec2(ui.available_width(), btn_row_h),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    if pill_button_with_galley(
                                        ui,
                                        tray_galley,
                                        tray_btn_sz,
                                        tray_fg,
                                        true,
                                        accent,
                                    )
                                    .clicked()
                                    {
                                        act = CloseModalAction::MinimizeToTray;
                                    }
                                    if pill_button_with_galley(
                                        ui,
                                        quit_galley,
                                        quit_btn_sz,
                                        quit_fg,
                                        false,
                                        ui_text_secondary(),
                                    )
                                    .clicked()
                                    {
                                        act = CloseModalAction::Quit;
                                    }
                                },
                            );
                        } else {
                            // Apple HIG stacked alert fallback for ultra-narrow / high-zoom viewports:
                            // primary action on top, secondary below so localized labels never clip.
                            ui.vertical_centered(|ui| {
                                ui.spacing_mut().item_spacing.y = 8.0;
                                if pill_button_with_galley(
                                    ui,
                                    tray_galley,
                                    tray_btn_sz,
                                    tray_fg,
                                    true,
                                    accent,
                                )
                                .clicked()
                                {
                                    act = CloseModalAction::MinimizeToTray;
                                }
                                if pill_button_with_galley(
                                    ui,
                                    quit_galley,
                                    quit_btn_sz,
                                    quit_fg,
                                    false,
                                    ui_text_secondary(),
                                )
                                .clicked()
                                {
                                    act = CloseModalAction::Quit;
                                }
                            });
                        }

                        ui.add_space(12.0);
                        card_divider(ui);
                        ui.add_space(2.0);

                        // Footer link jumping directly to Settings -> Appearance
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                            let (ir, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            paint_lucide(
                                ui.ctx(),
                                ui.painter(),
                                LUCIDE_SETTINGS,
                                ir.center(),
                                12.0,
                                ui_text_muted(),
                            );
                            ui.label(
                                egui::RichText::new(s.close_modal_settings_prefix)
                                    .font(regular(11.5))
                                    .color(ui_text_muted()),
                            );
                            let link_resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(s.close_modal_settings_link)
                                            .font(semibold(11.5))
                                            .color(ink),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if link_resp.hovered() {
                                let r = link_resp.rect;
                                ui.painter().line_segment(
                                    [pos2(r.left(), r.bottom()), pos2(r.right(), r.bottom())],
                                    Stroke::new(1.0_f32, with_alpha(ink, 0.80)),
                                );
                            }
                            if link_resp.clicked() {
                                act = CloseModalAction::OpenSettings;
                            }
                        });
                    });
                    measured_content_h = Some(inner.response.rect.height());
                });
        },
    );

    if let Some(content_h) = measured_content_h {
        let target_h = (content_h + CLOSE_MODAL_CHROME_PAD_Y).clamp(CLOSE_MODAL_MIN_H, max_h);
        if (target_h - cached_h).abs() > 1.0 {
            ctx.data_mut(|d| d.insert_temp(height_id, target_h));
            ctx.request_repaint();
        }
    }

    if dismissed && act == CloseModalAction::None {
        CloseModalAction::Cancel
    } else {
        act
    }
}

/// Tactile Apple-style checkbox row where the entire checkbox + wrapped label is clickable.
fn remember_checkbox_row(ui: &mut Ui, label: &str, checked: &mut bool, accent: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        let box_sz = 17.0_f32;
        let (box_r, box_resp) = ui.allocate_exact_size(Vec2::splat(box_sz), Sense::click());
        let lbl_resp = ui.add(
            egui::Label::new(
                egui::RichText::new(label)
                    .font(regular(12.5))
                    .color(ui_text_primary()),
            )
            .wrap()
            .sense(Sense::click()),
        );
        let hovered = box_resp.hovered() || lbl_resp.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let fill = if *checked {
            accent
        } else if hovered {
            if is_light_theme() {
                Color32::from_rgba_unmultiplied(18, 22, 34, 16)
            } else {
                glass(0.11)
            }
        } else if is_light_theme() {
            Color32::from_rgba_unmultiplied(18, 22, 34, 8)
        } else {
            glass(0.06)
        };
        let border = if *checked {
            accent
        } else if hovered {
            with_alpha(accent, 0.55)
        } else if is_light_theme() {
            Color32::from_rgba_unmultiplied(18, 22, 34, 52)
        } else {
            glass(0.24)
        };
        ui.painter().rect_filled(box_r, CornerRadius::same(5), fill);
        ui.painter().rect_stroke(
            box_r,
            CornerRadius::same(5),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        if *checked {
            paint_lucide(
                ui.ctx(),
                ui.painter(),
                LUCIDE_CHECK,
                box_r.center(),
                11.5,
                contrasting_fg(accent),
            );
        }

        if box_resp.clicked() || lbl_resp.clicked() {
            *checked = !*checked;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settle_close_modal_heights_on(
        ctx: &egui::Context,
        screen: egui::Rect,
        lang: Language,
        frame_start: u32,
    ) -> Vec<f32> {
        let height_id = Id::new(("motly_close_modal_h", lang as u8));
        let mut remember = false;
        let mut heights = Vec::with_capacity(10);

        for offset in 0..10_u32 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(f64::from(frame_start + offset) * 0.05),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let act = render_close_confirm_modal(
                    ctx,
                    Color32::from_rgb(255, 85, 0),
                    Color32::from_rgb(32, 32, 48),
                    lang,
                    &mut remember,
                    1.0,
                );
                assert_eq!(act, CloseModalAction::None);
            });
            let h = ctx
                .data(|d| d.get_temp::<f32>(height_id))
                .unwrap_or(CLOSE_MODAL_INITIAL_H);
            heights.push(h);
        }

        heights
    }

    fn settle_close_modal_heights(screen: egui::Rect, lang: Language) -> Vec<f32> {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_theme(&ctx);
        settle_close_modal_heights_on(&ctx, screen, lang, 0)
    }

    #[test]
    fn close_modal_height_converges_compactly_across_frames_and_languages() {
        let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1919.0, 1028.0));
        for lang in Language::ALL {
            let heights = settle_close_modal_heights(screen, lang);
            let final_h = *heights.last().unwrap();
            let prev_h = heights[heights.len() - 2];
            assert!(
                (CLOSE_MODAL_MIN_H..=420.0).contains(&final_h),
                "lang={lang:?} height runaway: {heights:?}"
            );
            assert!(
                (final_h - prev_h).abs() <= 1.0,
                "lang={lang:?} height failed to settle: {heights:?}"
            );
        }
    }

    #[test]
    fn close_modal_narrow_viewport_stacks_compactly_without_runaway() {
        let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(360.0, 640.0));
        for lang in Language::ALL {
            let heights = settle_close_modal_heights(screen, lang);
            let final_h = *heights.last().unwrap();
            let prev_h = heights[heights.len() - 2];
            assert!(
                (CLOSE_MODAL_MIN_H..=480.0).contains(&final_h),
                "narrow viewport lang={lang:?} height runaway: {heights:?}"
            );
            assert!(
                (final_h - prev_h).abs() <= 1.0,
                "narrow viewport lang={lang:?} height failed to settle: {heights:?}"
            );
        }
    }

    #[test]
    fn close_modal_resizes_and_switches_language_cleanly_on_same_context() {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_theme(&ctx);
        let wide = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1919.0, 1028.0));
        let narrow = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(348.0, 640.0));

        let wide_en = settle_close_modal_heights_on(&ctx, wide, Language::English, 0);
        let narrow_en = settle_close_modal_heights_on(&ctx, narrow, Language::English, 10);
        let wide_en_again = settle_close_modal_heights_on(&ctx, wide, Language::English, 20);
        let wide_es = settle_close_modal_heights_on(&ctx, wide, Language::Spanish, 30);

        let h_wide1 = *wide_en.last().unwrap();
        let h_narrow = *narrow_en.last().unwrap();
        let h_wide2 = *wide_en_again.last().unwrap();
        let h_es = *wide_es.last().unwrap();

        assert!((CLOSE_MODAL_MIN_H..=420.0).contains(&h_wide1));
        assert!((CLOSE_MODAL_MIN_H..=480.0).contains(&h_narrow));
        assert!(
            (h_wide2 - h_wide1).abs() <= 2.0,
            "widening back after narrow resize must shrink cached height cleanly: wide1={h_wide1}, narrow={h_narrow}, wide2={h_wide2}"
        );
        assert!((CLOSE_MODAL_MIN_H..=420.0).contains(&h_es));
    }
}
