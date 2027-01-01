// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Apple HIG `disclosure-controls.md` & macOS Outline-style collapsible controls for Settings:
//! - `disclosure_cluster_header`: leading chevron (`▸`/`▾`) + monochrome icon + title +
//!   status summary + trailing tri-state Master Toggle (`AllOff` / `Partial` / `AllOn`).
//! - `disclosure_cluster_body`: indented child container with a crisp 1px hierarchy rail.
//! - `disclosure_inline_toggle`: compact chevron + label disclosure row for sub-sections
//!   like Audio FX "Advanced".

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
};

use crate::ui::icons::{paint_lucide, LUCIDE_CHEVRON_DOWN, LUCIDE_CHEVRON_RIGHT};
use crate::ui::settings::primitives::{accent_ink, RADIUS_CTRL, RADIUS_MICRO};
use crate::ui::theme::{
    anim_bool, ease_out_cubic, glass, is_light_theme, lerp_color, regular, semibold, ui_text_muted,
    ui_text_primary, ui_text_secondary,
};

/// Tri-state summary for a collapsible feature cluster master toggle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClusterToggleState {
    AllOff,
    Partial,
    AllOn,
}

impl ClusterToggleState {
    pub fn from_counts(enabled: usize, total: usize) -> Self {
        if enabled == 0 {
            Self::AllOff
        } else if enabled >= total {
            Self::AllOn
        } else {
            Self::Partial
        }
    }

    /// Clicking a master toggle turns the entire cluster OFF when fully active, or ON otherwise.
    pub fn next_target(self) -> bool {
        !matches!(self, Self::AllOn)
    }
}

/// Renders a quiet Apple HIG tri-state switch (`AllOff` = 0.0, `Partial` = 0.5, `AllOn` = 1.0)
/// for top-level feature cluster headers.
fn cluster_master_switch(
    ui: &mut Ui,
    id_salt: &str,
    state: ClusterToggleState,
    accent: Color32,
) -> Option<bool> {
    // Match `toggle_switch` (`44×24`) so parent cluster master switches and child feature
    // toggles form one crisp, vertically aligned switch column.
    let desired = vec2(44.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let target_t = match state {
        ClusterToggleState::AllOff => 0.0_f32,
        ClusterToggleState::Partial => 0.5_f32,
        ClusterToggleState::AllOn => 1.0_f32,
    };
    let anim_t =
        ui.ctx()
            .animate_value_with_time(Id::new(("motly_cluster_sw", id_salt)), target_t, 0.16);
    let light = is_light_theme();
    let off_track = if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, 46)
    } else {
        glass(0.18)
    };
    let track_col = lerp_color(off_track, accent, anim_t);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(12), track_col);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, glass(0.18)),
        StrokeKind::Inside,
    );

    let knob_r = 9.0;
    let x_min = rect.left() + 3.0 + knob_r;
    let x_max = rect.right() - 3.0 - knob_r;
    let cx = egui::lerp(x_min..=x_max, anim_t);
    let knob_c = pos2(cx, rect.center().y);
    ui.painter().circle_filled(knob_c, knob_r, Color32::WHITE);
    if light {
        ui.painter().circle_stroke(
            knob_c,
            knob_r,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 28)),
        );
    }

    if resp.clicked() {
        Some(state.next_target())
    } else {
        None
    }
}

pub struct DisclosureClusterResult {
    pub expanded: bool,
    pub master_toggled: Option<bool>,
}

/// Apple HIG `disclosure-controls.md` + macOS outline-style expandable cluster row:
/// - Leading chevron (`▸` collapsed / `▾` expanded) + monochrome icon + cluster title +
///   quiet muted status summary (`"4/4 on · -25~80 MB RAM"`).
/// - Trailing tri-state Master Toggle enabling/disabling the entire cluster in 1 click.
/// - Hover highlight uses a reserved `ShapeIdx` painted strictly BEHIND foreground text/icons.
/// - Expansion state lives transiently in `egui::Context` memory (0 B persisted config).
#[allow(clippy::too_many_arguments)]
pub fn disclosure_cluster_header(
    ui: &mut Ui,
    id_key: &str,
    icon_path: &'static str,
    title: &str,
    summary: &str,
    state: ClusterToggleState,
    default_open: bool,
    accent: Color32,
) -> DisclosureClusterResult {
    let mem_id = Id::new(("motly_cluster_open", id_key));
    let mut expanded = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(mem_id))
        .unwrap_or(default_open);
    let mut master_toggled = None;

    const MASTER_COL_W: f32 = 52.0;
    const ROW_MIN_H: f32 = 26.0;
    let total_w = ui.available_width().max(200.0);
    let left_w = (total_w - MASTER_COL_W).max(120.0);

    ui.allocate_ui_with_layout(
        vec2(total_w, ROW_MIN_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(ROW_MIN_H);
            ui.spacing_mut().item_spacing.x = 0.0;
            let hover_bg_idx = ui.painter().add(Shape::Noop);
            let header_resp = ui
                .allocate_ui_with_layout(
                    vec2(left_w, ROW_MIN_H),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_max_width(left_w);
                        let row_start = ui.cursor().min;
                        // Reserve leading icon slots first, then paint both chevron & icon
                        // AFTER laying out the multi-line text so they stay dead-centered
                        // with the final row height and trailing master switch.
                        let (chev_slot, _) =
                            ui.allocate_exact_size(vec2(18.0, ROW_MIN_H), Sense::hover());
                        ui.add_space(4.0);
                        let (icon_slot, _) =
                            ui.allocate_exact_size(vec2(18.0, ROW_MIN_H), Sense::hover());
                        ui.add_space(8.0);
                        let text_w = (left_w - 50.0).max(70.0);
                        // Pass `ROW_MIN_H` (NOT `0.0`) so `egui`'s centered horizontal row does
                        // not shift the text block down by `ROW_MIN_H * 0.5`.
                        if summary.is_empty() {
                            ui.allocate_ui_with_layout(
                                vec2(text_w, ROW_MIN_H),
                                egui::Layout::left_to_right(egui::Align::Center)
                                    .with_main_wrap(true),
                                |ui| {
                                    ui.set_max_width(text_w);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(title)
                                                .font(semibold(13.0))
                                                .color(ui_text_primary()),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        } else {
                            ui.allocate_ui_with_layout(
                                vec2(text_w, ROW_MIN_H),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_max_width(text_w);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(title)
                                                .font(semibold(13.0))
                                                .color(ui_text_primary()),
                                        )
                                        .wrap(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(summary)
                                                .font(regular(11.0))
                                                .color(ui_text_muted()),
                                        )
                                        .wrap(),
                                    );
                                },
                            );
                        }
                        let row_end = ui.min_rect().max;
                        let hit_rect =
                            Rect::from_min_max(row_start, pos2(row_start.x + left_w, row_end.y));
                        let center_y = hit_rect.center().y;
                        let chev_path = if expanded {
                            LUCIDE_CHEVRON_DOWN
                        } else {
                            LUCIDE_CHEVRON_RIGHT
                        };
                        paint_lucide(
                            ui.ctx(),
                            ui.painter(),
                            chev_path,
                            pos2(chev_slot.center().x, center_y),
                            12.0,
                            if expanded {
                                accent_ink(accent)
                            } else {
                                ui_text_muted()
                            },
                        );
                        paint_lucide(
                            ui.ctx(),
                            ui.painter(),
                            icon_path,
                            pos2(icon_slot.center().x, center_y),
                            14.0,
                            if matches!(state, ClusterToggleState::AllOff) {
                                ui_text_muted()
                            } else {
                                ui_text_primary()
                            },
                        );
                        ui.interact(
                            hit_rect,
                            Id::new(("motly_cluster_hit", id_key)),
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                    },
                )
                .inner;

            if header_resp.hovered() {
                let hover_rect = header_resp.rect.expand2(vec2(4.0, 2.0));
                let hover_fill = if is_light_theme() {
                    Color32::from_rgba_unmultiplied(18, 22, 34, 10)
                } else {
                    glass(0.045)
                };
                ui.painter().set(
                    hover_bg_idx,
                    Shape::rect_filled(hover_rect, CornerRadius::same(RADIUS_CTRL), hover_fill),
                );
            }
            if header_resp.clicked() {
                expanded = !expanded;
                ui.ctx().data_mut(|d| d.insert_temp(mem_id, expanded));
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(next_on) = cluster_master_switch(ui, id_key, state, accent) {
                    master_toggled = Some(next_on);
                }
            });
        },
    );

    DisclosureClusterResult {
        expanded,
        master_toggled,
    }
}

/// Renders indented child options under an expanded `disclosure_cluster_header` with a crisp
/// 1px vertical hierarchy guide rail (`lists-and-tables.md › Outline views`).
pub fn disclosure_cluster_body(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    let start_y = ui.cursor().top();
    let rail_x = ui.cursor().left() + 9.0;
    let total_w = ui.available_width().max(162.0);
    let indent_w = (total_w - 22.0).max(140.0);
    // Use `Align::Min` (NOT `ui.horizontal` / `Align::Center`) so the `top_down` child
    // starts flush at `start_y` without a `+9px` phantom top gap above the first child row.
    let inner_resp = ui.allocate_ui_with_layout(
        vec2(total_w, 0.0),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(22.0);
            ui.allocate_ui_with_layout(
                vec2(indent_w, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(indent_w);
                    add_contents(ui);
                },
            );
        },
    );
    let end_y = inner_resp.response.rect.bottom();
    if end_y > start_y + 4.0 {
        let rail_col = if is_light_theme() {
            Color32::from_rgba_unmultiplied(18, 22, 34, 24)
        } else {
            glass(0.11)
        };
        ui.painter()
            .vline(rail_x, start_y..=end_y, Stroke::new(1.0_f32, rail_col));
    }
    ui.add_space(2.0);
}

/// Compact inline disclosure row (chevron + label) replacing bubbly pill toggles for
/// collapsible sub-sections like Audio FX "Advanced".
pub fn disclosure_inline_toggle(
    ui: &mut Ui,
    state_key: &str,
    label: &str,
    accent: Color32,
) -> bool {
    let id = Id::new(state_key);
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let clean_lbl = label.trim_end_matches(['▾', '▸', ' ']);
    let galley =
        ui.painter()
            .layout_no_wrap(clean_lbl.to_string(), semibold(12.0), Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 26.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));
    if h > 0.01 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(RADIUS_MICRO),
            if is_light_theme() {
                Color32::from_rgba_unmultiplied(18, 22, 34, (10.0 * h) as u8)
            } else {
                glass(0.05 * h)
            },
        );
    }
    let chev_path = if open {
        LUCIDE_CHEVRON_DOWN
    } else {
        LUCIDE_CHEVRON_RIGHT
    };
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        chev_path,
        pos2(rect.left() + 9.0, rect.center().y),
        12.0,
        if open {
            accent_ink(accent)
        } else {
            ui_text_muted()
        },
    );
    let fg = if open {
        ui_text_primary()
    } else {
        lerp_color(ui_text_secondary(), ui_text_primary(), h)
    };
    ui.painter().galley(
        pos2(rect.left() + 20.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    if resp.clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_temp(id, open));
    }
    open
}
