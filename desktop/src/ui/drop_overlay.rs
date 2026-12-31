// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Full-window Liquid Glass drag-and-drop overlay rendered while OS audio files or
//! folders are hovered over the MotlySCL window.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, Id, Order, Pos2, Rect, Stroke, StrokeKind};

use crate::i18n::{tr, Language};
use crate::ui::icons::{paint_lucide, LUCIDE_FOLDER};
use crate::ui::theme::{
    bold, is_light_theme, regular, ui_text_primary, ui_text_secondary, with_alpha,
};

/// Paints a non-interactive translucent Liquid Glass drop indicator over the viewport.
pub fn render_drop_overlay(ctx: &egui::Context, accent: Color32, lang: Language) {
    let s = tr(lang);
    let screen = ctx.content_rect();
    if screen.width() < 64.0 || screen.height() < 40.0 {
        return;
    }

    egui::Area::new(Id::new("motly_local_drop_overlay"))
        .order(Order::Foreground)
        .interactable(false)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            let painter = ui.painter();
            let scrim = if is_light_theme() {
                Color32::from_rgba_unmultiplied(244, 246, 251, 218)
            } else {
                Color32::from_rgba_unmultiplied(11, 13, 19, 208)
            };
            painter.rect_filled(screen, CornerRadius::ZERO, scrim);

            let strip = screen.height() < 96.0;
            let compact = !strip && (screen.height() < 220.0 || screen.width() < 420.0);
            let inset = screen.shrink(if strip {
                6.0
            } else if compact {
                10.0
            } else {
                22.0
            });
            let card_radius = CornerRadius::same(if strip {
                12
            } else if compact {
                16
            } else {
                24
            });
            let card_fill = if is_light_theme() {
                Color32::from_rgba_unmultiplied(255, 255, 255, 214)
            } else {
                Color32::from_rgba_unmultiplied(22, 25, 34, 218)
            };
            painter.rect_filled(inset, card_radius, card_fill);
            painter.rect_stroke(
                inset,
                card_radius,
                Stroke::new(2.0_f32, with_alpha(accent, 0.78)),
                StrokeKind::Inside,
            );

            let clipped = painter.with_clip_rect(inset.shrink(8.0));
            let center = inset.center();
            if strip {
                // Single-row compact indicator for Miniplayer Shade mode (`400x56` / `320x52`).
                let icon_center = pos2(inset.left() + 24.0, center.y);
                paint_lucide(ctx, &clipped, LUCIDE_FOLDER, icon_center, 18.0, accent);
                clipped.text(
                    pos2(inset.left() + 42.0, center.y),
                    Align2::LEFT_CENTER,
                    s.local_drop_title,
                    bold(13.0),
                    ui_text_primary(),
                );
            } else if compact {
                let show_sub = inset.height() >= 112.0 && inset.width() >= 460.0;
                let badge_y = if show_sub {
                    center.y - 24.0
                } else {
                    center.y - 16.0
                };
                let badge_rect = Rect::from_center_size(pos2(center.x, badge_y), vec2(40.0, 40.0));
                clipped.rect_filled(
                    badge_rect,
                    CornerRadius::same(12),
                    with_alpha(accent, if is_light_theme() { 0.14 } else { 0.2 }),
                );
                clipped.rect_stroke(
                    badge_rect,
                    CornerRadius::same(12),
                    Stroke::new(1.0_f32, with_alpha(accent, 0.45)),
                    StrokeKind::Inside,
                );
                paint_lucide(
                    ctx,
                    &clipped,
                    LUCIDE_FOLDER,
                    badge_rect.center(),
                    20.0,
                    accent,
                );
                clipped.text(
                    pos2(center.x, badge_y + 34.0),
                    Align2::CENTER_CENTER,
                    s.local_drop_title,
                    bold(14.0),
                    ui_text_primary(),
                );
                if show_sub {
                    clipped.text(
                        pos2(center.x, badge_y + 54.0),
                        Align2::CENTER_CENTER,
                        s.local_drop_sub,
                        regular(11.0),
                        ui_text_secondary(),
                    );
                }
            } else {
                let badge_rect =
                    Rect::from_center_size(pos2(center.x, center.y - 44.0), vec2(68.0, 68.0));
                clipped.rect_filled(
                    badge_rect,
                    CornerRadius::same(20),
                    with_alpha(accent, if is_light_theme() { 0.14 } else { 0.2 }),
                );
                clipped.rect_stroke(
                    badge_rect,
                    CornerRadius::same(20),
                    Stroke::new(1.0_f32, with_alpha(accent, 0.45)),
                    StrokeKind::Inside,
                );
                paint_lucide(
                    ctx,
                    &clipped,
                    LUCIDE_FOLDER,
                    badge_rect.center(),
                    30.0,
                    accent,
                );

                clipped.text(
                    pos2(center.x, center.y + 12.0),
                    Align2::CENTER_CENTER,
                    s.local_drop_title,
                    bold(20.0),
                    ui_text_primary(),
                );
                clipped.text(
                    pos2(center.x, center.y + 40.0),
                    Align2::CENTER_CENTER,
                    s.local_drop_sub,
                    regular(13.0),
                    ui_text_secondary(),
                );
            }
        });
}
