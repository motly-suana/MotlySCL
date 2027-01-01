// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Shared Apple HIG / Linear-inspired Settings primitives adapting cleanly across all 9
//! `ThemePreset`s (Standard Material translucent glass on glass-family themes, sharp matte
//! surfaces on OLED / Deezer / Flat Minimal) with unified 3-step corner radii and zero
//! extra GPU passes or heap allocations.

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Rect, Response, Sense, Stroke, StrokeKind,
    Ui,
};

use crate::config::ThemePreset;
use crate::i18n::Language;
use crate::ui::icons::{paint_lucide, LUCIDE_COPY};
use crate::ui::theme::{
    active_theme, anim_bool, backdrop_effects_enabled, ease_out_cubic, glass, is_light_theme,
    lerp_color, regular, semibold, ui_text_muted, ui_text_primary, ui_text_secondary, with_alpha,
    AMBER_PREVIEW, ERROR_RED, GREEN_GO,
};
use crate::ui::widgets::{add_inline_text_edit, shape_elided_galley, toggle_switch};

/// Unified 3-tier Settings geometry scale (eliminates 12+ mismatched radii).
pub const RADIUS_GROUP: u8 = 10;
pub const RADIUS_CTRL: u8 = 7;
pub const RADIUS_MICRO: u8 = 5;
/// Shared interactive row control height so text inputs and action buttons align flush.
pub const SETTINGS_CTRL_H: f32 = 30.0;

#[derive(Clone, Copy)]
pub struct SettingsSurface {
    pub fill: Color32,
    pub border: Color32,
    pub top_specular_alpha: f32,
    pub group_radius: u8,
}

/// Computes theme-aware Standard Material surface tokens for all 9 `ThemePreset`s without
/// running a second Liquid Glass GLSL pass inside the content layer (`liquid-glass.md`).
pub fn settings_surface() -> SettingsSurface {
    let theme = active_theme();
    let effects = backdrop_effects_enabled();
    let light = is_light_theme();
    let group_radius = if theme == ThemePreset::FlatMinimal || !effects {
        8
    } else {
        RADIUS_GROUP
    };

    let (fill, border, top_specular_alpha) = match theme {
        ThemePreset::ApplePearlLight if light => (
            Color32::from_rgba_unmultiplied(255, 255, 255, if effects { 222 } else { 242 }),
            Color32::from_rgba_unmultiplied(18, 22, 34, 20),
            if effects { 0.72 } else { 0.0 },
        ),
        ThemePreset::ApplePearlLight | ThemePreset::AppleMusicDark => (
            Color32::from_rgba_unmultiplied(26, 24, 33, if effects { 168 } else { 226 }),
            Color32::from_rgba_unmultiplied(255, 255, 255, 22),
            if effects { 0.14 } else { 0.0 },
        ),
        ThemePreset::LiquidGlass => (
            Color32::from_rgba_unmultiplied(17, 19, 28, if effects { 136 } else { 220 }),
            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
            if effects { 0.18 } else { 0.0 },
        ),
        ThemePreset::MidnightBlue => (
            Color32::from_rgba_unmultiplied(16, 24, 46, if effects { 166 } else { 226 }),
            Color32::from_rgba_unmultiplied(180, 210, 255, 22),
            if effects { 0.14 } else { 0.0 },
        ),
        ThemePreset::NordDark => (
            Color32::from_rgba_unmultiplied(35, 41, 56, if effects { 184 } else { 232 }),
            Color32::from_rgba_unmultiplied(216, 222, 233, 20),
            if effects { 0.12 } else { 0.0 },
        ),
        ThemePreset::RosePine => (
            Color32::from_rgba_unmultiplied(31, 27, 46, if effects { 170 } else { 226 }),
            Color32::from_rgba_unmultiplied(235, 210, 245, 20),
            if effects { 0.14 } else { 0.0 },
        ),
        ThemePreset::OledBlack => (
            Color32::from_rgba_unmultiplied(10, 10, 13, 238),
            Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            0.0,
        ),
        ThemePreset::DeezerDark => (
            Color32::from_rgba_unmultiplied(28, 24, 38, 244),
            Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            0.0,
        ),
        ThemePreset::FlatMinimal => (
            Color32::from_rgba_unmultiplied(22, 24, 31, 232),
            Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            0.0,
        ),
    };

    SettingsSurface {
        fill,
        border,
        top_specular_alpha,
        group_radius,
    }
}

/// Paints the subtle 1px top specular highlight inside glass-family containers.
pub fn paint_top_specular_hairline(painter: &egui::Painter, rect: Rect, radius: u8, alpha: f32) {
    if alpha > 0.01 && rect.width() > 28.0 {
        let inset = f32::from(radius).max(8.0);
        painter.hline(
            (rect.left() + inset)..=(rect.right() - inset),
            rect.top() + 0.75,
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, (alpha * 255.0).round() as u8),
            ),
        );
    }
}

/// Shared `(fill, border, text_fg)` palette for `settings_choice_btn` and `custom_preset_chip`.
pub fn choice_chip_colors(
    selected: bool,
    hover_t: f32,
    accent: Color32,
) -> (Color32, Color32, Color32) {
    let light = is_light_theme();
    if selected {
        (
            with_alpha(accent, if light { 0.14 } else { 0.22 }),
            with_alpha(accent, if light { 0.52 } else { 0.58 }),
            if light {
                accent_ink(accent)
            } else {
                ui_text_primary()
            },
        )
    } else {
        (
            if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, (8.0 + 10.0 * hover_t) as u8)
            } else {
                glass(0.045 + 0.045 * hover_t)
            },
            if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, (18.0 + 14.0 * hover_t) as u8)
            } else {
                glass(0.08 + 0.06 * hover_t)
            },
            lerp_color(ui_text_secondary(), ui_text_primary(), hover_t),
        )
    }
}

/// Returns high-contrast foreground text color (`WHITE` or dark obsidian) on top of `bg`.
pub fn contrasting_fg(bg: Color32) -> Color32 {
    let lum = 0.2126 * (bg.r() as f32 / 255.0)
        + 0.7152 * (bg.g() as f32 / 255.0)
        + 0.0722 * (bg.b() as f32 / 255.0);
    if lum > 0.62 {
        Color32::from_rgb(16, 18, 24)
    } else {
        Color32::WHITE
    }
}

fn accent_ink_for(accent: Color32, light: bool) -> Color32 {
    if !light {
        return accent;
    }
    let lum = 0.2126 * (accent.r() as f32 / 255.0)
        + 0.7152 * (accent.g() as f32 / 255.0)
        + 0.0722 * (accent.b() as f32 / 255.0);
    if lum > 0.34 {
        let darken = ((lum - 0.16) / lum).clamp(0.32, 0.76);
        lerp_color(accent, Color32::from_rgb(16, 18, 24), darken)
    } else {
        accent
    }
}

/// Returns a legible foreground accent for text/icons on card surfaces.
/// Leaves dark themes unchanged and darkens bright/pastel accents on `ApplePearlLight`.
pub fn accent_ink(accent: Color32) -> Color32 {
    accent_ink_for(accent, is_light_theme())
}

/// Theme-adaptive WCAG AA semantic inks for Settings, Login, and Changelog card surfaces.
pub fn semantic_green() -> Color32 {
    if is_light_theme() {
        Color32::from_rgb(16, 128, 84)
    } else {
        GREEN_GO
    }
}

pub fn semantic_amber() -> Color32 {
    if is_light_theme() {
        Color32::from_rgb(166, 98, 0)
    } else {
        AMBER_PREVIEW
    }
}

pub fn semantic_error() -> Color32 {
    if is_light_theme() {
        Color32::from_rgb(188, 36, 48)
    } else {
        ERROR_RED
    }
}

/// Temporarily sets `ui.style_mut().spacing.slider_width` and always restores the previous
/// value afterwards so width overrides never leak to later widgets.
pub fn with_slider_width<R>(ui: &mut Ui, width: f32, add_contents: impl FnOnce(&mut Ui) -> R) -> R {
    let prev = ui.style().spacing.slider_width;
    ui.style_mut().spacing.slider_width = width;
    let out = add_contents(ui);
    ui.style_mut().spacing.slider_width = prev;
    out
}

/// Shared Settings `egui::ComboBox` aligned to `SETTINGS_CTRL_H` (`30px`) and `RADIUS_CTRL`
/// (`7px`) with `.truncate()` so long device/locale names never overflow sibling controls.
pub fn settings_combo_box<R>(
    ui: &mut Ui,
    id_salt: &str,
    width: f32,
    selected_text: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let prev_pad = ui.spacing().button_padding;
    let prev_interact_y = ui.spacing().interact_size.y;
    let prev_inactive_r = ui.visuals().widgets.inactive.corner_radius;
    let prev_hovered_r = ui.visuals().widgets.hovered.corner_radius;
    let prev_active_r = ui.visuals().widgets.active.corner_radius;
    let prev_open_r = ui.visuals().widgets.open.corner_radius;

    let ctrl_r = CornerRadius::same(RADIUS_CTRL);
    ui.spacing_mut().button_padding = vec2(10.0, 6.5);
    ui.spacing_mut().interact_size.y = SETTINGS_CTRL_H;
    {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.corner_radius = ctrl_r;
        w.hovered.corner_radius = ctrl_r;
        w.active.corner_radius = ctrl_r;
        w.open.corner_radius = ctrl_r;
    }

    let resp = egui::ComboBox::from_id_salt(id_salt)
        .width(width)
        .truncate()
        .selected_text(egui::RichText::new(selected_text).font(regular(12.5)))
        .show_ui(ui, add_contents);

    ui.spacing_mut().button_padding = prev_pad;
    ui.spacing_mut().interact_size.y = prev_interact_y;
    {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.corner_radius = prev_inactive_r;
        w.hovered.corner_radius = prev_hovered_r;
        w.active.corner_radius = prev_active_r;
        w.open.corner_radius = prev_open_r;
    }
    resp
}

/// Apple macOS System Settings Inset Grouped Section (`materials.md › Standard materials`).
pub fn section_card(ui: &mut Ui, title: &str, subtitle: &str, add_contents: impl FnOnce(&mut Ui)) {
    section_card_with_footer(ui, title, subtitle, "", add_contents);
}

/// Apple Inset Grouped Section with a theme-adaptive Standard Material surface, quiet external
/// heading, crisp 1px top specular highlight on glass themes, and optional calm footer caption.
pub fn section_card_with_footer(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    footer: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    if !title.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(title)
                            .font(semibold(12.5))
                            .color(ui_text_primary()),
                    )
                    .wrap(),
                );
                if !subtitle.is_empty() {
                    ui.add_space(1.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(subtitle)
                                .font(regular(11.5))
                                .color(ui_text_muted()),
                        )
                        .wrap(),
                    );
                }
            });
        });
        ui.add_space(6.0);
    }

    let surf = settings_surface();
    let resp = egui::Frame::NONE
        .fill(surf.fill)
        .stroke(Stroke::new(1.0_f32, surf.border))
        .corner_radius(CornerRadius::same(surf.group_radius))
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });

    paint_top_specular_hairline(
        ui.painter(),
        resp.response.rect,
        surf.group_radius,
        surf.top_specular_alpha,
    );

    if !footer.is_empty() {
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(footer)
                        .font(regular(11.5))
                        .color(ui_text_muted()),
                )
                .wrap(),
            );
        });
    }
    ui.add_space(12.0);
}

pub fn render_gpu_fallback_hint(ui: &mut Ui, lang: Language, text: &str) {
    if crate::platform::render::is_software_renderer_active() {
        let sw_note = pick_lang(
            lang,
            [
                "Software renderer active — OpenGL Liquid Glass shader is disabled (using low-RAM 2D rendering).",
                "Đang dùng Software renderer — shader Liquid Glass (OpenGL) được tắt để giữ RAM tối thiểu.",
                "Software-Renderer aktiv — der OpenGL-Liquid-Glass-Shader ist für minimalen RAM deaktiviert.",
                "Активен программный рендер — шейдер Liquid Glass (OpenGL) отключён для экономии ОЗУ.",
                "Renderizado por software activo — el shader Liquid Glass (OpenGL) está desactivado para ahorrar RAM.",
                "软件渲染已启用 — 已关闭 OpenGL 液态玻璃着色器以保持低内存占用。",
            ],
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(sw_note)
                    .font(regular(11.5))
                    .color(ui_text_secondary()),
            )
            .wrap(),
        );
    } else if !crate::ui::glass_gl::gpu_supported() {
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .font(regular(11.5))
                    .color(semantic_amber()),
            )
            .wrap(),
        );
    }
}

/// Clean macOS / Linear native action button (`RADIUS_CTRL = 7`, uniform `30px` height)
/// matching `framed_text_input` cleanly without bubbly full-capsule inflation.
pub fn settings_button(ui: &mut Ui, label: &str, primary: bool, accent: Color32) -> Response {
    settings_button_colored(ui, label, primary, accent, true)
}

pub fn settings_button_enabled(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    accent: Color32,
    enabled: bool,
) -> Response {
    settings_button_colored(ui, label, primary, accent, enabled)
}

pub fn settings_danger_button(ui: &mut Ui, label: &str) -> Response {
    settings_button_colored(ui, label, true, ERROR_RED, true)
}

/// Measures the exact single-line rendered width of `settings_button` so responsive rows
/// (Account, Lyrics, Equalizer, Notifications) compute accurate inline budgets for all 6 locales.
pub fn measure_settings_button_width(ui: &Ui, label: &str, primary: bool) -> f32 {
    let font = if primary {
        semibold(12.5)
    } else {
        regular(12.5)
    };
    ui.painter()
        .layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER)
        .size()
        .x
        + 22.0
}

fn settings_button_colored(
    ui: &mut Ui,
    label: &str,
    primary: bool,
    accent: Color32,
    enabled: bool,
) -> Response {
    let font = if primary {
        semibold(12.5)
    } else {
        regular(12.5)
    };
    // Measure wrapping budget against the container's full width (`max_rect`), NOT remaining
    // `available_width()` on the current line of `horizontal_wrapped`, so buttons near the end
    // of a line wrap cleanly onto the next row instead of crushing into tall 2-line boxes.
    let container_w = ui.max_rect().width().max(ui.available_width()).max(48.0);
    let max_text_w = (container_w - 22.0).max(24.0);
    let mut galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), font.clone(), Color32::PLACEHOLDER);
    let clipped = galley.size().x > max_text_w;
    if clipped {
        let mut job = egui::text::LayoutJob::single_section(
            label.to_string(),
            egui::text::TextFormat::simple(font, Color32::PLACEHOLDER),
        );
        job.halign = egui::Align::Center;
        job.wrap.max_width = max_text_w;
        galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    }
    let btn_w = (galley.size().x + 22.0).min(container_w);
    let btn_h = (galley.size().y + 12.0).max(SETTINGS_CTRL_H);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(vec2(btn_w, btn_h), sense);
    if enabled {
        resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    if clipped {
        resp = resp.on_hover_text(label);
    }

    let h = if enabled {
        ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12))
    } else {
        0.0
    };
    let light = is_light_theme();
    let (bg, border, fg) = if primary {
        let fg_c = contrasting_fg(accent);
        let base = if enabled {
            if fg_c == Color32::WHITE {
                lerp_color(accent, Color32::WHITE, 0.10 * h)
            } else {
                lerp_color(accent, Color32::BLACK, 0.08 * h)
            }
        } else {
            with_alpha(accent, 0.42)
        };
        let fg_final = if enabled {
            fg_c
        } else {
            with_alpha(fg_c, 0.72)
        };
        (base, Color32::TRANSPARENT, fg_final)
    } else {
        let bg_c = if light {
            Color32::from_rgba_unmultiplied(18, 22, 34, (12.0 + 12.0 * h) as u8)
        } else {
            glass(0.065 + 0.055 * h)
        };
        let bd_c = if light {
            Color32::from_rgba_unmultiplied(18, 22, 34, (24.0 + 16.0 * h) as u8)
        } else {
            glass(0.11 + 0.08 * h)
        };
        let fg_c = if enabled {
            ui_text_primary()
        } else {
            ui_text_muted()
        };
        (bg_c, bd_c, fg_c)
    };

    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_CTRL), bg);
    if border != Color32::TRANSPARENT {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(RADIUS_CTRL),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
    }
    // `galley.rect.center()` accounts for both `Align::LEFT` (`[0..w]`) and `Align::Center`
    // (`[-w/2..+w/2]`) multi-line centered layouts in epaint 0.33.
    ui.painter()
        .with_clip_rect(rect.shrink2(vec2(4.0, 2.0)))
        .galley(rect.center() - galley.rect.center().to_vec2(), galley, fg);
    resp
}

/// Crisp `RADIUS_CTRL = 7` option selector chip replacing full-capsule `chip_toggle` pills
/// inside Settings panels so presets and choices read cleanly without bubbly pill soup.
pub fn settings_choice_btn(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> Response {
    settings_choice_btn_enabled(ui, label, selected, accent, true)
}

/// Option selector chip with explicit `enabled` state (avoids `ui.add_enabled_ui` sub-scopes
/// inside `horizontal_wrapped`, which anchor wrapped chips to the cursor X instead of row left).
pub fn settings_choice_btn_enabled(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    accent: Color32,
    enabled: bool,
) -> Response {
    let font = if selected {
        semibold(12.0)
    } else {
        regular(12.0)
    };
    let container_w = ui.max_rect().width().max(ui.available_width()).max(48.0);
    let max_text_w = (container_w - 18.0).max(24.0);
    let mut galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), Color32::PLACEHOLDER);
    let clipped = galley.size().x > max_text_w;
    if clipped {
        galley = shape_elided_galley(ui.ctx(), label, font, max_text_w);
    }
    let sz = vec2((galley.size().x + 18.0).min(container_w), 27.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut resp) = ui.allocate_exact_size(sz, sense);
    if enabled {
        resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    if clipped {
        resp = resp.on_hover_text(label);
    }
    let h = if enabled {
        ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12))
    } else {
        0.0
    };
    let (bg, border, fg) = if enabled {
        choice_chip_colors(selected, h, accent)
    } else {
        let (bg0, bd0, fg0) = choice_chip_colors(selected, 0.0, accent);
        (
            bg0.linear_multiply(0.55),
            bd0.linear_multiply(0.55),
            if selected {
                fg0.linear_multiply(0.6)
            } else {
                ui_text_muted()
            },
        )
    };

    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_CTRL), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(RADIUS_CTRL),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, fg);
    resp
}

/// Equal-width inline segments must wrap whenever the WIDEST localized label + padding
/// would overflow a single equal-width slot `avail / count`.
fn segmented_control_needs_wrap(max_label_w: f32, count: usize, avail: f32) -> bool {
    if count == 0 {
        return false;
    }
    (max_label_w + 18.0) * count as f32 + 6.0 > avail
}

/// Clean macOS / Linear flat segmented control (`RADIUS_CTRL = 7`) fitting 2–4 mutually
/// exclusive choices in one cohesive track; gracefully wraps into `settings_choice_btn` rows
/// on ultra-narrow viewports so labels never crush or clip.
pub fn segmented_control(
    ui: &mut Ui,
    id_key: &str,
    items: &[&str],
    selected: usize,
    accent: Color32,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let avail = ui.available_width().max(160.0);
    let mut max_label_w = 0.0_f32;
    let mut selected_galley: Option<std::sync::Arc<egui::Galley>> = None;
    for (idx, lbl) in items.iter().enumerate() {
        let g =
            ui.painter()
                .layout_no_wrap((*lbl).to_string(), semibold(12.0), Color32::PLACEHOLDER);
        max_label_w = max_label_w.max(g.size().x);
        if idx == selected {
            selected_galley = Some(g);
        }
    }

    let mut picked = None;
    if segmented_control_needs_wrap(max_label_w, items.len(), avail) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (idx, lbl) in items.iter().enumerate() {
                if settings_choice_btn(ui, lbl, idx == selected, accent).clicked()
                    && idx != selected
                {
                    picked = Some(idx);
                }
            }
        });
        return picked;
    }

    let track_h = SETTINGS_CTRL_H;
    let (track_rect, _) = ui.allocate_exact_size(vec2(avail, track_h), Sense::hover());
    let light = is_light_theme();
    let track_bg = if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, 14)
    } else {
        glass(0.055)
    };
    let track_border = if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, 18)
    } else {
        glass(0.09)
    };
    ui.painter()
        .rect_filled(track_rect, CornerRadius::same(RADIUS_CTRL), track_bg);
    ui.painter().rect_stroke(
        track_rect,
        CornerRadius::same(RADIUS_CTRL),
        Stroke::new(1.0_f32, track_border),
        StrokeKind::Inside,
    );

    let pad = 2.0;
    let inner_w = (track_rect.width() - pad * 2.0).max(40.0);
    let seg_w = inner_w / items.len() as f32;
    let seg_h = track_h - pad * 2.0;

    for (idx, lbl) in items.iter().enumerate() {
        let seg_rect = Rect::from_min_size(
            pos2(
                track_rect.left() + pad + idx as f32 * seg_w,
                track_rect.top() + pad,
            ),
            vec2(seg_w, seg_h),
        );
        let resp = ui
            .interact(seg_rect, Id::new((id_key, idx)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let active = idx == selected;
        let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));

        if active {
            let thumb_bg = if light {
                Color32::from_rgba_unmultiplied(255, 255, 255, 242)
            } else {
                with_alpha(accent, 0.24)
            };
            let thumb_border = if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, 24)
            } else {
                with_alpha(accent, 0.45)
            };
            ui.painter()
                .rect_filled(seg_rect, CornerRadius::same(RADIUS_MICRO), thumb_bg);
            ui.painter().rect_stroke(
                seg_rect,
                CornerRadius::same(RADIUS_MICRO),
                Stroke::new(1.0_f32, thumb_border),
                StrokeKind::Inside,
            );
        } else if h > 0.01 {
            ui.painter().rect_filled(
                seg_rect,
                CornerRadius::same(RADIUS_MICRO),
                if light {
                    Color32::from_rgba_unmultiplied(18, 22, 34, (10.0 * h) as u8)
                } else {
                    glass(0.05 * h)
                },
            );
        }

        let fg = if active {
            ui_text_primary()
        } else {
            lerp_color(ui_text_secondary(), ui_text_primary(), h)
        };
        let g = if active {
            selected_galley.take().unwrap_or_else(|| {
                ui.painter().layout_no_wrap(
                    (*lbl).to_string(),
                    semibold(12.0),
                    Color32::PLACEHOLDER,
                )
            })
        } else {
            ui.painter()
                .layout_no_wrap((*lbl).to_string(), regular(12.0), Color32::PLACEHOLDER)
        };
        let seg_painter = ui
            .painter()
            .with_clip_rect(seg_rect.intersect(ui.clip_rect()));
        seg_painter.galley(seg_rect.center() - g.size() * 0.5, g, fg);

        if resp.clicked() && !active {
            picked = Some(idx);
        }
    }
    picked
}

/// Picks one of 6 localized strings `[EN, VI, DE, RU, ES, ZH-CN]` concisely.
pub fn pick_lang(lang: Language, labels: [&str; 6]) -> &str {
    match lang {
        Language::English => labels[0],
        Language::Vietnamese => labels[1],
        Language::German => labels[2],
        Language::Russian => labels[3],
        Language::Spanish => labels[4],
        Language::ChineseSimplified => labels[5],
    }
}

/// Computes `(inline, box_w)` for an input + button group row so the buttons either stay
/// flush-aligned on the same row as the input OR move together cleanly onto row 2 (never
/// orphaning a single button alone).
pub(crate) fn resolve_input_row_box_width(
    avail: f32,
    buttons_total_w: f32,
    min_inline_w: f32,
) -> (bool, f32) {
    let avail = avail.max(120.0);
    let remaining = avail - buttons_total_w;
    if remaining >= min_inline_w {
        (true, remaining)
    } else {
        (false, avail)
    }
}

/// Shared responsive input + Save + Reset action row reused by Account (Discord App ID)
/// and Lyrics (LyricsPlus mirror). Returns `(save_triggered, reset_triggered)`.
#[allow(clippy::too_many_arguments)]
pub fn text_input_save_reset_row(
    ui: &mut Ui,
    widget_id: &str,
    buf: &mut String,
    hint: &str,
    save_label: &str,
    reset_label: &str,
    min_inline_w: f32,
    _max_inline_w: f32,
    accent: Color32,
) -> (bool, bool) {
    let mut save = false;
    let mut reset = false;
    let avail = ui.available_width().max(120.0);
    let save_w = measure_settings_button_width(ui, save_label, true);
    let reset_w = measure_settings_button_width(ui, reset_label, false);
    // Two 8px horizontal gaps: [input] 8px [save] 8px [reset], plus 2px rounding slack.
    let buttons_total_w = save_w + reset_w + 18.0;
    let (inline, box_w) = resolve_input_row_box_width(avail, buttons_total_w, min_inline_w);

    let mut render_btns = |ui: &mut Ui, enter_save: bool| {
        if settings_button(ui, save_label, true, accent).clicked() || enter_save {
            save = true;
        }
        if settings_button(ui, reset_label, false, accent).clicked() {
            reset = true;
        }
    };

    if inline {
        ui.allocate_ui_with_layout(
            vec2(avail, SETTINGS_CTRL_H),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                let edit = framed_text_input(ui, widget_id, buf, hint, box_w, accent);
                let enter_save =
                    edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                render_btns(ui, enter_save);
            },
        );
    } else {
        let edit = framed_text_input(ui, widget_id, buf, hint, box_w, accent);
        let enter_save = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            render_btns(ui, enter_save);
        });
    }
    (save, reset)
}

/// Shared clean single-line text input (`SETTINGS_CTRL_H = 30px`, `RADIUS_CTRL = 7`).
pub fn framed_text_input(
    ui: &mut Ui,
    widget_id: &str,
    buf: &mut String,
    hint: &str,
    width: f32,
    accent: Color32,
) -> Response {
    framed_text_input_opts(ui, widget_id, buf, hint, width, false, accent)
}

/// Extended single-line text input with optional character masking, shared across Settings and
/// `login_view.rs` so token fields and Discord/Lyrics inputs stay visually identical.
pub fn framed_text_input_opts(
    ui: &mut Ui,
    widget_id: &str,
    buf: &mut String,
    hint: &str,
    width: f32,
    mask_input: bool,
    accent: Color32,
) -> Response {
    let (rect, click) =
        ui.allocate_exact_size(vec2(width.max(120.0), SETTINGS_CTRL_H), Sense::click());
    let click = click.on_hover_cursor(CursorIcon::Text);
    let tid = Id::new(widget_id);
    let focused = ui.ctx().memory(|m| m.has_focus(tid));
    let light = is_light_theme();
    let fill = if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, if focused { 16 } else { 10 })
    } else {
        glass(if focused { 0.11 } else { 0.06 })
    };
    let stroke_col = if focused {
        with_alpha(accent, 0.78)
    } else if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, 24)
    } else {
        glass(0.10)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_CTRL), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(RADIUS_CTRL),
        Stroke::new(1.0_f32, stroke_col),
        StrokeKind::Inside,
    );
    let inner = rect.shrink2(vec2(10.0, 2.0));
    let edit = add_inline_text_edit(
        ui,
        inner,
        tid,
        buf,
        hint,
        12.5,
        mask_input,
        ui_text_muted(),
    );
    if click.clicked() {
        edit.request_focus();
    }
    edit
}

pub fn setting_toggle_row(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    subtitle: &str,
    value: &mut bool,
    accent: Color32,
) -> bool {
    setting_toggle_row_badged(ui, id_salt, title, subtitle, None, value, accent)
}

fn render_toggle_title_line(ui: &mut Ui, title: &str, impact_note: Option<(&str, Color32)>) {
    ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(title)
                .font(semibold(12.5))
                .color(ui_text_primary()),
        )
        .wrap(),
    );
    if let Some((note_txt, note_col)) = impact_note {
        ui.label(
            egui::RichText::new(format!("· {note_txt}"))
                .font(regular(11.0))
                .color(note_col),
        );
    }
}

/// Clean two-column Settings toggle row (fixed `52px` switch column, wrapped left text + optional
/// subtle inline metric note so switches never collide with labels).
#[allow(clippy::too_many_arguments)]
pub fn setting_toggle_row_badged(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    subtitle: &str,
    impact_note: Option<(&str, Color32)>,
    value: &mut bool,
    accent: Color32,
) -> bool {
    const SWITCH_COL_W: f32 = 52.0;
    const ROW_MIN_H: f32 = 24.0;
    let mut changed = false;
    let total_w = ui.available_width().max(180.0);
    let text_w = (total_w - SWITCH_COL_W).max(110.0);

    ui.allocate_ui_with_layout(
        vec2(total_w, ROW_MIN_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(ROW_MIN_H);
            ui.spacing_mut().item_spacing.x = 0.0;
            if subtitle.is_empty() {
                ui.allocate_ui_with_layout(
                    vec2(text_w, ROW_MIN_H),
                    egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        ui.set_max_width(text_w);
                        render_toggle_title_line(ui, title, impact_note);
                    },
                );
            } else {
                // Pass `ROW_MIN_H` (NOT `0.0`) so `egui`'s `justify_and_align` in a centered
                // horizontal row starts the `top_down` block flush at `y0` instead of `y0 + 12px`.
                ui.allocate_ui_with_layout(
                    vec2(text_w, ROW_MIN_H),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal_wrapped(|ui| {
                            render_toggle_title_line(ui, title, impact_note);
                        });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(subtitle)
                                    .font(regular(11.5))
                                    .color(ui_text_secondary()),
                            )
                            .wrap(),
                        );
                    },
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, id_salt, value, accent) {
                    changed = true;
                }
            });
        },
    );
    changed
}

/// Clean key-value row with bounded left label, elided right value, hover tooltip on every
/// long/clipped value (even non-copyable rows!), and subtle copy affordance when `copyable`.
pub fn about_kv_row(ui: &mut Ui, label: &str, value: &str, copyable: bool) -> bool {
    let mut clicked = false;
    let total_w = ui.available_width().max(160.0);
    let label_max_w = (total_w * 0.40).clamp(64.0, 210.0);
    let value_max_w = (total_w - label_max_w - 12.0).max(48.0);

    const ROW_H: f32 = 20.0;
    ui.allocate_ui_with_layout(
        vec2(total_w, ROW_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(ROW_H);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                vec2(label_max_w, ROW_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_max_width(label_max_w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(label)
                                .font(semibold(12.5))
                                .color(ui_text_primary()),
                        )
                        .truncate(),
                    );
                },
            );
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let icon_reserve = if copyable { 22.0 } else { 0.0 };
                let text_w = (value_max_w - icon_reserve).max(24.0);
                if copyable {
                    let (ir, iresp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                    let iresp = iresp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(value);
                    let col = if iresp.hovered() {
                        ui_text_primary()
                    } else {
                        ui_text_muted()
                    };
                    paint_lucide(ui.ctx(), ui.painter(), LUCIDE_COPY, ir.center(), 12.0, col);
                    if iresp.clicked() {
                        clicked = true;
                    }
                    ui.add_space(4.0);
                }
                let val_galley = ui.painter().layout_no_wrap(
                    value.to_string(),
                    regular(12.0),
                    Color32::PLACEHOLDER,
                );
                let val_galley_w = val_galley.size().x;
                let sense = if copyable {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let truncated = val_galley_w > text_w;
                let mut resp = if !truncated {
                    let (vr, resp) = ui.allocate_exact_size(
                        vec2(val_galley_w.max(1.0), val_galley.size().y.max(16.0)),
                        sense,
                    );
                    ui.painter().galley(
                        pos2(vr.left(), vr.center().y - val_galley.size().y * 0.5),
                        val_galley,
                        ui_text_muted(),
                    );
                    resp
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(text_w, ROW_H),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(value)
                                        .font(regular(12.0))
                                        .color(ui_text_muted()),
                                )
                                .truncate()
                                .sense(sense),
                            )
                        },
                    )
                    .inner
                };
                if copyable {
                    resp = resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(value);
                    if resp.clicked() {
                        clicked = true;
                    }
                } else if truncated {
                    resp.on_hover_text(value);
                }
            });
        },
    );
    clicked
}

#[cfg(test)]
mod tests {
    use super::{
        accent_ink_for, contrasting_fg, resolve_input_row_box_width, segmented_control_needs_wrap,
    };
    use crate::config::{AccentMode, ThemePreset};
    use crate::ui::theme::{dark_surface_accent, resolve_accent_for};
    use egui::Color32;

    #[test]
    fn input_row_keeps_buttons_together_instead_of_orphaning() {
        // Wide card (520px), Save + Reset + gaps = 214px -> inline with flush 306px box
        let (inline, w) = resolve_input_row_box_width(520.0, 214.0, 160.0);
        assert!(inline);
        assert!((w - 306.0).abs() < 0.01);
        // Narrow card (350px), remaining 136px < min_inline 160px -> full-width box, buttons on row 2
        let (inline_narrow, w_narrow) = resolve_input_row_box_width(350.0, 214.0, 160.0);
        assert!(!inline_narrow);
        assert!((w_narrow - 350.0).abs() < 0.01);
    }

    #[test]
    fn segmented_control_wraps_asymmetric_localized_labels() {
        // Vietnamese Changelog tabs ("Có gì mới" ~58, "So sánh phiên bản" ~108, "Lịch sử" ~45)
        // previously passed a sum check at 300px even though 108px overflowed 98.7px equal slots.
        assert!(segmented_control_needs_wrap(108.0, 3, 300.0));
        // Russian Performance modes ("Сбалансированный" ~115px across 3 equal slots)
        assert!(segmented_control_needs_wrap(115.0, 3, 360.0));
        // Fits comfortably with >= 9px padding per side once avail >= (108 + 18) * 3 + 6 = 384px
        assert!(!segmented_control_needs_wrap(108.0, 3, 384.0));
        assert!(!segmented_control_needs_wrap(0.0, 0, 160.0));
    }

    #[test]
    fn light_theme_monochrome_and_bright_accents_preserve_contrast() {
        let mono_light = resolve_accent_for(
            AccentMode::Monochrome,
            None,
            ThemePreset::ApplePearlLight,
            true,
        );
        // Must resolve to dark charcoal on Pearl Light (never near-white #EEF0F6)
        assert!(mono_light.r() < 80 && mono_light.g() < 80 && mono_light.b() < 80);
        // Forced-dark surfaces (Miniplayer, Now Playing) still receive crisp off-white Monochrome
        assert_eq!(
            dark_surface_accent(AccentMode::Monochrome, mono_light),
            Color32::from_rgb(238, 240, 246)
        );
        let crimson = Color32::from_rgb(239, 68, 92);
        assert_eq!(dark_surface_accent(AccentMode::Crimson, crimson), crimson);
        // Dark themes must keep original crisp off-white Monochrome
        let mono_dark = resolve_accent_for(
            AccentMode::Monochrome,
            None,
            ThemePreset::AppleMusicDark,
            false,
        );
        assert_eq!(mono_dark, Color32::from_rgb(238, 240, 246));
        assert_ne!(contrasting_fg(mono_dark), Color32::WHITE);
        // Bright Gold/Cyan/Emerald inks must be darkened cleanly for light cards
        for bright in [
            Color32::from_rgb(245, 190, 56),
            Color32::from_rgb(34, 211, 238),
            Color32::from_rgb(52, 211, 153),
        ] {
            let ink = accent_ink_for(bright, true);
            let lum = 0.2126 * (ink.r() as f32 / 255.0)
                + 0.7152 * (ink.g() as f32 / 255.0)
                + 0.0722 * (ink.b() as f32 / 255.0);
            assert!(
                lum < 0.30,
                "expected darkened ink for {bright:?}, got {ink:?} (lum={lum})"
            );
            assert_eq!(accent_ink_for(bright, false), bright);
            assert_ne!(contrasting_fg(bright), Color32::WHITE);
        }
    }
}
