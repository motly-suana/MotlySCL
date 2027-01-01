// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> Appearance tab: 9-theme preview gallery (clean geometry without AI glow blobs),
//! Liquid Glass shader toggle, accent color dots, backdrop style & brightness, responsive
//! language selector, density, and Windows frameless titlebar.

use egui::{pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui};

use crate::config::{AccentMode, AppConfig, BackdropStyle, CloseBehavior, ThemePreset};
use crate::i18n::{brightness_label, tr, Language};
use crate::ui::display_text::elided_text;
use crate::ui::settings::primitives::{
    accent_ink, contrasting_fg, render_gpu_fallback_hint, section_card, segmented_control,
    setting_toggle_row, settings_choice_btn, with_slider_width, RADIUS_GROUP, RADIUS_MICRO,
    SETTINGS_CTRL_H,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, is_light_theme, lerp_color, regular, resolve_accent,
    semibold, ui_text_primary, ui_text_secondary, with_alpha, ACCENT,
};
use crate::ui::widgets::{card_divider, horizontal_bar_row};

pub fn render_appearance_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
    scroll_to_close_behavior: &mut bool,
) {
    let lang = config.language;
    let s = tr(lang);

    // ── 1. Theme Gallery ─────────────────────────────────────────────────────
    let (theme_title, theme_sub) = match lang {
        Language::Vietnamese => (
            "Chủ đề giao diện",
            "Chọn phong cách Liquid Glass, OLED thuần đen hoặc 2D siêu nhẹ",
        ),
        Language::German => (
            "Erscheinungsbild & Thema",
            "Wähle Liquid Glass, OLED Tiefschwarz oder leichtes 2D-Design",
        ),
        Language::Russian => (
            "Оформление и тема",
            "Выберите Liquid Glass, OLED Чёрный или лёгкий 2D-стиль",
        ),
        Language::Spanish => (
            "Tema y apariencia",
            "Elige Liquid Glass, OLED Negro puro o estilo 2D ultraligero",
        ),
        Language::ChineseSimplified => (
            "外观主题",
            "选择 Liquid Glass 液态玻璃、OLED 纯黑或超轻量 2D 主题",
        ),
        Language::English => (
            "Appearance & Theme",
            "Choose Liquid Glass, OLED Pitch Black, or ultra-light 2D styling",
        ),
    };
    section_card(ui, theme_title, theme_sub, |ui| {
        let gap = 10.0;
        let avail = ui.available_width().max(220.0);
        let cols: usize = if avail >= 500.0 {
            3
        } else if avail >= 310.0 {
            2
        } else {
            1
        };
        let card_w = ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(120.0);
        let chunks = ThemePreset::ALL.chunks(cols);
        let num_rows = chunks.len();
        for (row_idx, chunk) in chunks.enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &preset in chunk {
                    if theme_swatch_card(
                        ui,
                        preset,
                        config.theme_preset == preset,
                        card_w,
                        accent,
                        lang,
                    ) {
                        config.theme_preset = preset;
                        if preset == ThemePreset::OledBlack {
                            config.backdrop_style = BackdropStyle::Oled;
                        } else if preset == ThemePreset::DeezerDark
                            && config.backdrop_style == BackdropStyle::Oled
                        {
                            config.backdrop_style = BackdropStyle::SolidDark;
                        }
                        action.config_changed = true;
                    }
                }
            });
            if row_idx + 1 < num_rows {
                ui.add_space(10.0);
            }
        }

        card_divider(ui);

        if setting_toggle_row(
            ui,
            "appearance_liquid_glass_shader",
            s.perf_liquid_glass_title,
            s.perf_liquid_glass_sub,
            &mut config.enable_liquid_glass_shader,
            accent,
        ) {
            action.features_changed = true;
            action.trim_ram_now = !config.enable_liquid_glass_shader;
            action.config_changed = true;
        }
        render_gpu_fallback_hint(ui, lang, s.perf_liquid_glass_unsupported);
    });

    // ── 2. Accent Color & Backdrop Surface ───────────────────────────────────
    section_card(ui, s.accent_title, s.accent_sub, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
            for mode in AccentMode::ALL {
                let selected = config.accent_mode == mode;
                if mode.fixed_rgb().is_some() {
                    let dot_col = resolve_accent(mode, None);
                    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    let resp = resp
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(mode.label(lang));
                    let h = ease_out_cubic(anim_bool(
                        ui.ctx(),
                        resp.id.with("h"),
                        resp.hovered(),
                        0.12,
                    ));
                    let c = rect.center();
                    if selected {
                        ui.painter()
                            .circle_stroke(c, 12.0, Stroke::new(1.8_f32, dot_col));
                    }
                    ui.painter().circle_filled(c, 8.5 + 0.8 * h, dot_col);
                    if selected {
                        ui.painter().circle_filled(c, 2.8, contrasting_fg(dot_col));
                    }
                    if resp.clicked() {
                        config.accent_mode = mode;
                        action.config_changed = true;
                    }
                } else if settings_choice_btn(ui, mode.label(lang), selected, accent).clicked() {
                    config.accent_mode = mode;
                    action.config_changed = true;
                }
            }
        });

        card_divider(ui);

        ui.add(
            egui::Label::new(
                egui::RichText::new(s.backdrop_title)
                    .font(semibold(12.5))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.backdrop_sub)
                    .font(regular(11.5))
                    .color(ui_text_secondary()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for style in BackdropStyle::ALL {
                if settings_choice_btn(
                    ui,
                    style.label(lang),
                    config.backdrop_style == style,
                    accent,
                )
                .clicked()
                {
                    config.backdrop_style = style;
                    action.config_changed = true;
                }
            }
        });

        if !config.enable_backdrop_effects {
            ui.add_space(8.0);
            let hint = match lang {
                Language::Vietnamese => {
                    "Hiệu ứng nền động & Liquid Glass đang TẮT trong tab Hiệu năng — app dùng nền tĩnh siêu nhẹ."
                }
                Language::German => {
                    "Animierter Hintergrund & Liquid Glass sind im Tab Leistung AUS — statischer Leichtmodus aktiv."
                }
                Language::Russian => {
                    "Анимация фона и Liquid Glass отключены во вкладке Производительность — используется лёгкий плоский фон."
                }
                Language::Spanish => {
                    "El fondo animado y Liquid Glass están desactivados en Rendimiento — usando fondo plano ligero."
                }
                Language::ChineseSimplified => {
                    "动态背景与 Liquid Glass 已在“性能”标签页关闭 — 当前使用超轻量纯色背景。"
                }
                Language::English => {
                    "Dynamic Backdrop & Liquid Glass are OFF in the Performance tab — using ultra-light flat backdrop."
                }
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(hint)
                        .font(regular(11.5))
                        .color(with_alpha(accent_ink(accent), 0.92)),
                )
                .wrap(),
            );
        }

        card_divider(ui);

        let pct = (config.bg_brightness * 100.0).round() as i32;
        ui.add(
            egui::Label::new(
                egui::RichText::new(brightness_label(lang, pct))
                    .font(semibold(12.5))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        let sw = (ui.available_width() - 8.0).max(140.0);
        let slider = with_slider_width(ui, sw, |ui| {
            ui.add(
                egui::Slider::new(&mut config.bg_brightness, 0.4..=1.6)
                    .step_by(0.05)
                    .show_value(false),
            )
        });
        if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
            action.config_changed = true;
        }
    });

    // ── 3. Language, Layout Density & Window Chrome ──────────────────────────
    section_card(ui, s.density_title, s.density_sub, |ui| {
        let lang_row_w = ui.available_width();
        let combo_w = 142.0_f32;
        let render_lang_combo =
            |ui: &mut Ui, config: &mut AppConfig, action: &mut SettingsAction, w: f32| {
                let prev_pad = ui.spacing().button_padding;
                let prev_interact_y = ui.spacing().interact_size.y;
                ui.spacing_mut().button_padding = vec2(10.0, 5.0);
                ui.spacing_mut().interact_size.y = SETTINGS_CTRL_H;
                egui::ComboBox::from_id_salt("appearance_lang_combo")
                    .selected_text(config.language.native_name())
                    .width(w)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for option in Language::ALL {
                            if ui
                                .selectable_label(config.language == option, option.native_name())
                                .clicked()
                                && config.language != option
                            {
                                config.language = option;
                                action.config_changed = true;
                                action.language_changed = true;
                            }
                        }
                    });
                ui.spacing_mut().button_padding = prev_pad;
                ui.spacing_mut().interact_size.y = prev_interact_y;
            };

        // Responsive breakpoint: stack cleanly on narrow compact panes so combo NEVER overflows.
        if lang_row_w >= 300.0 {
            let lang_text_w = (lang_row_w - combo_w - 16.0).max(120.0);
            horizontal_bar_row(ui, SETTINGS_CTRL_H, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    vec2(lang_text_w, SETTINGS_CTRL_H),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(lang_text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(s.lang_card_title)
                                    .font(semibold(12.5))
                                    .color(ui_text_primary()),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(s.lang_card_sub)
                                    .font(regular(11.5))
                                    .color(ui_text_secondary()),
                            )
                            .wrap(),
                        );
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    render_lang_combo(ui, config, action, combo_w);
                });
            });
        } else {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.lang_card_title)
                        .font(semibold(12.5))
                        .color(ui_text_primary()),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.lang_card_sub)
                        .font(regular(11.5))
                        .color(ui_text_secondary()),
                )
                .wrap(),
            );
            ui.add_space(6.0);
            render_lang_combo(ui, config, action, (lang_row_w - 8.0).clamp(120.0, 220.0));
        }

        card_divider(ui);

        if setting_toggle_row(
            ui,
            "compact_rows",
            s.compact_rows_title,
            s.compact_rows_sub,
            &mut config.compact_rows,
            accent,
        ) {
            action.config_changed = true;
        }

        if cfg!(target_os = "windows") {
            card_divider(ui);
            if setting_toggle_row(
                ui,
                "frameless_tb",
                s.frameless_title,
                s.frameless_sub,
                &mut config.frameless_titlebar,
                accent,
            ) {
                action.config_changed = true;
            }
        }
    });

    // ── 4. System Tray & Window Close Behavior ───────────────────────────────
    let close_card = ui.vertical(|ui| {
        section_card(ui, s.tray_card_title, s.tray_card_sub, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.close_behavior_title)
                        .font(semibold(12.5))
                        .color(ui_text_primary()),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.close_behavior_sub)
                        .font(regular(11.5))
                        .color(ui_text_secondary()),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            let cur = config.effective_close_behavior();
            let labels = CloseBehavior::ALL.map(|b| match b {
                CloseBehavior::Ask => s.close_behavior_ask,
                CloseBehavior::MinimizeToTray => s.close_behavior_tray,
                CloseBehavior::Quit => s.close_behavior_quit,
            });
            if let Some(picked) =
                segmented_control(ui, "appearance_close_behavior", &labels, cur.index(), accent)
            {
                let next = CloseBehavior::from_index(picked);
                if next != cur {
                    config.set_close_behavior(next);
                    action.config_changed = true;
                }
            }
        });
    });
    if *scroll_to_close_behavior {
        *scroll_to_close_behavior = false;
        ui.scroll_to_rect(close_card.response.rect, Some(egui::Align::Center));
    }
}

/// Restrained macOS System Settings desktop-preview theme tile (clean architectural mockup
/// without glowing AI blobs, unified `RADIUS_GROUP = 10` frame, crisp 2px selection ring).
fn theme_swatch_card(
    ui: &mut Ui,
    preset: ThemePreset,
    selected: bool,
    width: f32,
    accent: Color32,
    lang: Language,
) -> bool {
    let preview_h = 70.0;
    let card_h = preview_h + 26.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, card_h), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));

    let (bg_c, sb_c, card_c, dot_c, tag_lbl) = match preset {
        ThemePreset::ApplePearlLight => (
            Color32::from_rgb(232, 235, 242),
            Color32::from_rgba_unmultiplied(255, 255, 255, 236),
            Color32::from_rgba_unmultiplied(255, 255, 255, 214),
            Color32::from_rgb(250, 45, 72),
            "GLSL",
        ),
        ThemePreset::AppleMusicDark => (
            Color32::from_rgb(18, 16, 24),
            Color32::from_rgba_unmultiplied(46, 39, 58, 214),
            Color32::from_rgba_unmultiplied(36, 32, 46, 204),
            Color32::from_rgb(250, 45, 72),
            "GLSL",
        ),
        ThemePreset::LiquidGlass => (
            Color32::from_rgb(13, 17, 30),
            Color32::from_rgba_unmultiplied(42, 52, 84, 210),
            Color32::from_rgba_unmultiplied(28, 35, 58, 200),
            ACCENT,
            "GLSL",
        ),
        ThemePreset::MidnightBlue => (
            Color32::from_rgb(9, 17, 38),
            Color32::from_rgba_unmultiplied(26, 44, 84, 210),
            Color32::from_rgba_unmultiplied(18, 33, 66, 204),
            Color32::from_rgb(56, 189, 248),
            "GLSL",
        ),
        ThemePreset::RosePine => (
            Color32::from_rgb(25, 23, 36),
            Color32::from_rgba_unmultiplied(50, 44, 70, 214),
            Color32::from_rgba_unmultiplied(36, 32, 52, 204),
            Color32::from_rgb(235, 111, 146),
            "GLSL",
        ),
        ThemePreset::DeezerDark => (
            Color32::from_rgb(14, 11, 20),
            Color32::from_rgb(30, 24, 42),
            Color32::from_rgb(24, 19, 34),
            Color32::from_rgb(162, 56, 255),
            "2D",
        ),
        ThemePreset::OledBlack => (
            Color32::BLACK,
            Color32::from_rgb(18, 18, 22),
            Color32::from_rgb(12, 12, 16),
            ACCENT,
            "OLED",
        ),
        ThemePreset::NordDark => (
            Color32::from_rgb(36, 41, 51),
            Color32::from_rgb(52, 60, 74),
            Color32::from_rgb(44, 51, 64),
            Color32::from_rgb(136, 192, 208),
            "2D",
        ),
        ThemePreset::FlatMinimal => (
            Color32::from_rgb(22, 24, 31),
            Color32::from_rgb(34, 38, 48),
            Color32::from_rgb(29, 32, 41),
            ACCENT,
            "2D",
        ),
    };

    let thumb = Rect::from_min_size(rect.min, vec2(width, preview_h));
    ui.painter()
        .rect_filled(thumb, CornerRadius::same(RADIUS_GROUP), bg_c);

    // Mini sidebar + structured layout bars
    let sb_w = (width * 0.22).clamp(22.0, 32.0);
    let mini_sb = Rect::from_min_size(
        pos2(thumb.left() + 6.0, thumb.top() + 6.0),
        vec2(sb_w, preview_h - 12.0),
    );
    ui.painter()
        .rect_filled(mini_sb, CornerRadius::same(RADIUS_MICRO), sb_c);

    let content_x = mini_sb.right() + 6.0;
    let content_w = (thumb.right() - content_x - 7.0).max(28.0);
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(content_x, thumb.top() + 8.0), vec2(content_w, 16.0)),
        CornerRadius::same(4),
        card_c,
    );
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(content_x + 4.0, thumb.top() + 13.0), vec2(14.0, 5.0)),
        CornerRadius::same(2),
        dot_c,
    );
    let tile_w = ((content_w - 6.0) * 0.5).max(10.0);
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(content_x, thumb.top() + 28.0), vec2(tile_w, 19.0)),
        CornerRadius::same(4),
        with_alpha(dot_c, 0.80),
    );
    ui.painter().rect_filled(
        Rect::from_min_size(
            pos2(content_x + tile_w + 6.0, thumb.top() + 28.0),
            vec2(tile_w, 19.0),
        ),
        CornerRadius::same(4),
        card_c,
    );
    ui.painter().rect_filled(
        Rect::from_min_size(
            pos2(content_x + 5.0, thumb.bottom() - 14.0),
            vec2((content_w - 10.0).max(18.0), 8.0),
        ),
        CornerRadius::same(4),
        sb_c,
    );

    // Quiet corner renderer tag (`GLSL` / `OLED` / `2D`)
    let badge_fg = if preset == ThemePreset::ApplePearlLight {
        Color32::from_rgb(28, 32, 44)
    } else {
        Color32::from_rgba_unmultiplied(245, 247, 255, 215)
    };
    let badge_bg = if preset == ThemePreset::ApplePearlLight {
        Color32::from_rgba_unmultiplied(255, 255, 255, 215)
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 128)
    };
    let tg = ui
        .painter()
        .layout_no_wrap(tag_lbl.to_string(), bold(9.0), Color32::PLACEHOLDER);
    let tag_r = Rect::from_min_size(
        pos2(thumb.right() - tg.size().x - 13.0, thumb.top() + 6.0),
        vec2(tg.size().x + 8.0, 13.0),
    );
    ui.painter()
        .rect_filled(tag_r, CornerRadius::same(4), badge_bg);
    ui.painter()
        .galley(tag_r.center() - tg.size() * 0.5, tg, badge_fg);

    // Selection ring (2px accent when active, crisp 1px hairline otherwise)
    let border = if selected {
        accent
    } else if is_light_theme() {
        Color32::from_rgba_unmultiplied(18, 22, 34, (28.0 + 30.0 * h) as u8)
    } else {
        glass(0.12 + 0.14 * h)
    };
    ui.painter().rect_stroke(
        thumb,
        CornerRadius::same(RADIUS_GROUP),
        Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, border),
        StrokeKind::Inside,
    );

    let label_fg = if selected {
        ui_text_primary()
    } else {
        lerp_color(ui_text_secondary(), ui_text_primary(), h)
    };
    let name_font = if selected {
        semibold(12.0)
    } else {
        regular(12.0)
    };
    let max_lbl_w = (rect.width() - 6.0).max(40.0);
    let label_galley = ui.painter().layout_no_wrap(
        preset.label(lang).to_string(),
        name_font.clone(),
        Color32::PLACEHOLDER,
    );
    let final_galley = if label_galley.size().x <= max_lbl_w {
        label_galley
    } else {
        let elided = elided_text(ui.ctx(), preset.label(lang), &name_font, max_lbl_w).into_owned();
        ui.painter()
            .layout_no_wrap(elided, name_font, Color32::PLACEHOLDER)
    };
    let lx = (rect.center().x - final_galley.size().x * 0.5).max(rect.left() + 3.0);
    ui.painter()
        .galley(pos2(lx, thumb.bottom() + 6.0), final_galley, label_fg);

    resp.clicked()
}
