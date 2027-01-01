// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Clean macOS Sequoia / Linear split-pane Settings navigation sidebar and compact horizontal
//! strip:
//! - Monochrome Lucide icons (zero rainbow squircle spam), single-layer selection surface.
//! - Top Account profile row opens `SettingsTab::Account` directly (eliminates double active
//!   highlight between the profile header and category list).
//! - Explicit clip rect and safe height clamping so short windows never spill over Player Bar.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, ScrollArea, Sense, Stroke, Ui,
};

use crate::models::{SettingsTab, User};
use crate::ui::icons::{paint_lucide, LUCIDE_USER};
use crate::ui::settings::primitives::{
    accent_ink, contrasting_fg, paint_top_specular_hairline, semantic_green, settings_surface,
    RADIUS_CTRL,
};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, is_light_theme, lerp_color, regular, semibold,
    ui_text_muted, ui_text_primary, ui_text_secondary, with_alpha,
};
use crate::ui::widgets::{card_divider, text_elided_vcenter};

#[derive(Clone, Copy)]
pub struct SettingsCategory {
    pub tab: SettingsTab,
    pub label: &'static str,
    pub icon: &'static str,
}

#[allow(clippy::too_many_arguments)]
pub fn render_settings_sidebar(
    ui: &mut Ui,
    nav_w: f32,
    nav_h: f32,
    settings_title: &str,
    signin_label: &str,
    user: Option<&User>,
    categories: &[SettingsCategory],
    active_tab: SettingsTab,
    accent: Color32,
) -> Option<SettingsTab> {
    let mut selected = None;
    let surf = settings_surface();

    ui.allocate_ui_with_layout(
        vec2(nav_w, nav_h),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_clip_rect(ui.max_rect());
            let frame_resp = egui::Frame::NONE
                .fill(surf.fill)
                .stroke(Stroke::new(1.0_f32, surf.border))
                .corner_radius(CornerRadius::same(surf.group_radius))
                .inner_margin(egui::Margin::symmetric(8, 10))
                .show(ui, |ui| {
                    let inner_w = (nav_w - 16.0).max(120.0);
                    let inner_h = (nav_h - 20.0).max(80.0);
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);

                    ui.horizontal(|ui| {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(settings_title)
                                .font(bold(13.5))
                                .color(ui_text_primary()),
                        );
                    });
                    ui.add_space(8.0);

                    // Top Account profile row — single canonical entry for `SettingsTab::Account`
                    if settings_account_header_row(
                        ui,
                        user,
                        active_tab == SettingsTab::Account,
                        accent,
                        signin_label,
                    ) {
                        selected = Some(SettingsTab::Account);
                    }
                    ui.add_space(6.0);
                    card_divider(ui);
                    ui.add_space(2.0);

                    ScrollArea::vertical()
                        .id_salt("motly_settings_sidebar_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 2.0;

                            let light = is_light_theme();
                            let active_idx = categories.iter().position(|c| c.tab == active_tab);
                            let list_top = ui.cursor().min;
                            let row_w = ui.available_width().max(110.0);

                            // Single clean sliding selection pill (animates row index so scrolling
                            // or moving the window never lags the highlight vertically).
                            if let Some(idx) = active_idx {
                                let anim_idx = ui.ctx().animate_value_with_time(
                                    egui::Id::new("motly_settings_nav_pill_idx"),
                                    idx as f32,
                                    0.18,
                                );
                                let pill_y = list_top.y + anim_idx * 34.0;
                                let pill_rect = Rect::from_min_size(
                                    pos2(list_top.x, pill_y),
                                    vec2(row_w, 32.0),
                                );
                                let pill_bg = if light {
                                    with_alpha(accent, 0.13)
                                } else {
                                    with_alpha(accent, 0.19)
                                };
                                ui.painter().rect_filled(
                                    pill_rect,
                                    CornerRadius::same(RADIUS_CTRL),
                                    pill_bg,
                                );
                            }

                            for cat in categories {
                                if settings_sidebar_row(
                                    ui,
                                    cat.label,
                                    cat.icon,
                                    cat.tab == active_tab,
                                    accent,
                                ) {
                                    selected = Some(cat.tab);
                                }
                            }
                        });
                });

            paint_top_specular_hairline(
                ui.painter(),
                frame_resp.response.rect,
                surf.group_radius,
                surf.top_specular_alpha,
            );
        },
    );

    selected
}

/// Compact horizontal tab strip for narrow windows (`avail_w < 700px`), including Account so
/// every Settings category remains reachable with subtle scroll affordance.
pub fn render_settings_compact_tabs(
    ui: &mut Ui,
    account_label: &str,
    categories: &[SettingsCategory],
    active_tab: SettingsTab,
    accent: Color32,
) -> Option<SettingsTab> {
    let mut selected = None;
    let strip_out = ScrollArea::horizontal()
        .id_salt("motly_settings_compact_tabs")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for cat in categories {
                    if settings_compact_tab(ui, cat.label, cat.icon, cat.tab == active_tab, accent)
                    {
                        selected = Some(cat.tab);
                    }
                }
                if settings_compact_tab(
                    ui,
                    account_label,
                    LUCIDE_USER,
                    active_tab == SettingsTab::Account,
                    accent,
                ) {
                    selected = Some(SettingsTab::Account);
                }
            });
        });

    // Subtle visual fade hint on the right edge when tabs extend off-screen
    if strip_out.content_size.x > strip_out.inner_rect.width() + 4.0
        && strip_out.state.offset.x + strip_out.inner_rect.width() < strip_out.content_size.x - 4.0
    {
        let r = strip_out.inner_rect;
        let fade_rect = Rect::from_min_max(pos2(r.right() - 18.0, r.top()), r.max);
        let fade_col = if is_light_theme() {
            Color32::from_rgba_unmultiplied(234, 236, 242, 185)
        } else {
            Color32::from_rgba_unmultiplied(12, 14, 22, 165)
        };
        ui.painter().rect_filled(fade_rect, 0.0, fade_col);
    }

    selected
}

fn settings_account_header_row(
    ui: &mut Ui,
    user: Option<&User>,
    active: bool,
    accent: Color32,
    signin_label: &str,
) -> bool {
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14));
    let a = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("a"), active, 0.16));

    let light = is_light_theme();
    if a > 0.01 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(RADIUS_CTRL),
            with_alpha(accent, (if light { 0.13 } else { 0.19 }) * a),
        );
    }
    if h > 0.01 && a < 0.99 {
        let hv = h * (1.0 - a);
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(RADIUS_CTRL),
            if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, (12.0 * hv) as u8)
            } else {
                glass(0.055 * hv)
            },
        );
    }

    let av_c = pos2(rect.left() + 20.0, rect.center().y);
    ui.painter().circle_filled(
        av_c,
        13.0,
        if user.is_some() {
            with_alpha(accent, 0.85)
        } else if light {
            Color32::from_rgba_unmultiplied(18, 22, 34, 18)
        } else {
            glass(0.12)
        },
    );
    if let Some(u) = user {
        let initial = u
            .username
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "S".into());
        ui.painter().text(
            av_c,
            Align2::CENTER_CENTER,
            initial,
            bold(12.5),
            contrasting_fg(accent),
        );
    } else {
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_USER,
            av_c,
            14.0,
            if active {
                accent_ink(accent)
            } else {
                ui_text_secondary()
            },
        );
    }

    let tx = rect.left() + 39.0;
    let tw = (rect.right() - tx - 8.0).max(40.0);
    let (name, sub, sub_col) = match user {
        Some(u) if u.is_go_plus => (u.username.as_str(), "SoundCloud Go+", semantic_green()),
        Some(u) => (u.username.as_str(), "SoundCloud", ui_text_muted()),
        None => (signin_label, "SoundCloud", ui_text_muted()),
    };
    let name_font = semibold(12.5);
    let sub_font = regular(11.0);
    let (name_h, sub_h) = ui
        .ctx()
        .fonts_mut(|f| (f.row_height(&name_font), f.row_height(&sub_font)));
    let stack_h = name_h + 1.0 + sub_h;
    let top_y = rect.center().y - stack_h * 0.5;
    text_elided_vcenter(
        ui,
        tx,
        top_y + name_h * 0.5,
        name,
        name_font,
        ui_text_primary(),
        tw,
    );
    text_elided_vcenter(
        ui,
        tx,
        top_y + name_h + 1.0 + sub_h * 0.5,
        sub,
        sub_font,
        sub_col,
        tw,
    );
    resp.clicked()
}

fn settings_sidebar_row(
    ui: &mut Ui,
    label: &str,
    icon_path: &'static str,
    active: bool,
    accent: Color32,
) -> bool {
    let w = ui.available_width().max(110.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14));
    let a = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("a"), active, 0.16));

    let light = is_light_theme();
    if h > 0.01 && a < 0.95 {
        let hv = h * (1.0 - a);
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(RADIUS_CTRL),
            if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, (11.0 * hv) as u8)
            } else {
                glass(0.055 * hv)
            },
        );
    }

    // Monochrome Lucide glyph (aligned vertically with Account avatar rail at `left + 20.0`)
    let icon_c = pos2(rect.left() + 20.0, rect.center().y);
    let icon_col = if active {
        accent_ink(accent)
    } else {
        lerp_color(ui_text_muted(), ui_text_primary(), h)
    };
    paint_lucide(ui.ctx(), ui.painter(), icon_path, icon_c, 14.0, icon_col);

    let fg = lerp_color(ui_text_secondary(), ui_text_primary(), h.max(a));
    let tx = rect.left() + 39.0;
    let tw = (rect.right() - tx - 8.0).max(40.0);
    text_elided_vcenter(
        ui,
        tx,
        rect.center().y,
        label,
        if active {
            semibold(12.5)
        } else {
            regular(12.5)
        },
        fg,
        tw,
    );
    resp.clicked()
}

fn settings_compact_tab(
    ui: &mut Ui,
    label: &str,
    icon_path: &'static str,
    active: bool,
    accent: Color32,
) -> bool {
    let font = if active {
        semibold(12.0)
    } else {
        regular(12.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    // Symmetric 8px left/right margins: left 8px + 14px icon + 5px gap + label + 8px right = +35px
    let size = vec2(galley.size().x + 35.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));

    let light = is_light_theme();
    let bg = if active {
        with_alpha(accent, if light { 0.14 } else { 0.21 })
    } else if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, (10.0 + 10.0 * h) as u8)
    } else {
        glass(0.05 + 0.045 * h)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_CTRL), bg);

    let icon_col = if active {
        accent_ink(accent)
    } else {
        ui_text_muted()
    };
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        icon_path,
        pos2(rect.left() + 15.0, rect.center().y),
        14.0,
        icon_col,
    );
    ui.painter().galley(
        pos2(rect.left() + 27.0, rect.center().y - galley.size().y * 0.5),
        galley,
        if active {
            ui_text_primary()
        } else {
            ui_text_secondary()
        },
    );
    resp.clicked()
}
