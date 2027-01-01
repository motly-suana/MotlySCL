// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Editorial Apple / Linear / Raycast-inspired in-app Changelog & Version Comparison Sheet.
//!
//! - Outer modal shell reuses `overlays::render_centered_glass_modal` (Real Liquid Glass GLSL
//!   exclusively on the floating sheet layer per `liquid-glass.md`).
//! - Interior is flat, calm, typographic, and free of nested rounded card stacks or rainbow
//!   bordered badge pills; hairline dividers separate releases and categories cleanly.
//! - Scroll area height is computed dynamically from remaining vertical space so the sticky
//!   footer never clips or overlaps at narrow or short window sizes.

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::i18n::Language;
use crate::ui::icons::{
    paint_app_icon, paint_lucide, LUCIDE_ARROW_RIGHT, LUCIDE_CHECK, LUCIDE_CHEVRON_DOWN,
    LUCIDE_CHEVRON_RIGHT, LUCIDE_X,
};
use crate::ui::overlays::{popover_circle_icon_btn, render_centered_glass_modal};
use crate::ui::settings_view::{
    accent_ink, contrasting_fg, pick_lang, segmented_control, settings_button, RADIUS_CTRL,
    RADIUS_MICRO,
};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, is_light_theme, regular, semibold, ui_text_muted,
    ui_text_primary, ui_text_secondary, with_alpha,
};
use crate::ui::widgets::{card_divider, horizontal_bar_row, text_elided};

pub use crate::ui::changelog_data::*;

#[derive(Default)]
pub struct ChangelogModalAction {
    pub close: bool,
    pub config_changed: bool,
    pub open_external_url: Option<String>,
}

pub struct ChangelogModalProps<'a> {
    pub state: &'a mut ChangelogModalState,
    pub show_on_update: &'a mut bool,
    pub accent: Color32,
    pub dominant_tint: Color32,
    pub lang: Language,
    pub open_t: f32,
}

pub fn render_changelog_modal(
    ctx: &egui::Context,
    props: ChangelogModalProps<'_>,
) -> ChangelogModalAction {
    let mut act = ChangelogModalAction::default();
    let lang = props.lang;
    let screen = ctx.content_rect();
    let target_h = (screen.height() - 64.0).clamp(340.0, 580.0);

    let dismissed = render_centered_glass_modal(
        ctx,
        "motly_changelog_scrim",
        "motly_changelog_modal",
        640.0,
        target_h,
        props.dominant_tint,
        props.open_t,
        |ui| {
            let inner_w = ui.available_width().max(240.0);

            // ── Header ────────────────────────────────────────────────────────
            horizontal_bar_row(ui, 34.0, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (mr, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                paint_app_icon(ctx, ui.painter(), mr, 1.0);

                let head_text_w = (inner_w - 86.0).max(120.0);
                // Pass `34.0` (NOT `0.0`) so `egui`'s centered horizontal row does not shift
                // the heading block downward by `+17px`.
                ui.allocate_ui_with_layout(
                    vec2(head_text_w, 34.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(head_text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let heading = match lang {
                            Language::Vietnamese => "Có gì mới trên MotlySCL",
                            Language::German => "Neuigkeiten in MotlySCL",
                            Language::Russian => "Что нового в MotlySCL",
                            Language::Spanish => "Novedades de MotlySCL",
                            Language::ChineseSimplified => "MotlySCL 更新日志",
                            Language::English => "What's New in MotlySCL",
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(heading)
                                    .font(bold(16.5))
                                    .color(ui_text_primary()),
                            )
                            .wrap(),
                        );

                        if props.state.auto_opened_after_update {
                            if let Some(prev_idx) = props.state.upgraded_from_idx {
                                let prev_lbl = RELEASES[prev_idx].short_label(lang);
                                let prefix = match lang {
                                    Language::Vietnamese => format!("Đã cập nhật từ {prev_lbl}"),
                                    _ => format!("Updated from {prev_lbl}"),
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                                    ui.label(
                                        egui::RichText::new(prefix)
                                            .font(regular(11.5))
                                            .color(ui_text_secondary()),
                                    );
                                    let (ar, _) =
                                        ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
                                    paint_lucide(
                                        ui.ctx(),
                                        ui.painter(),
                                        LUCIDE_ARROW_RIGHT,
                                        ar.center(),
                                        12.0,
                                        accent_ink(props.accent),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "v{} · {}",
                                            env!("CARGO_PKG_VERSION"),
                                            RELEASES[0].date
                                        ))
                                        .font(semibold(11.5))
                                        .color(ui_text_primary()),
                                    );
                                });
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "v{}  ·  {}",
                                            env!("CARGO_PKG_VERSION"),
                                            RELEASES[0].date
                                        ))
                                        .font(regular(11.5))
                                        .color(ui_text_secondary()),
                                    )
                                    .wrap(),
                                );
                            }
                        } else {
                            let sub = match lang {
                                Language::Vietnamese => format!(
                                    "v{}  ·  Thay đổi mới nhất và so sánh phiên bản",
                                    env!("CARGO_PKG_VERSION")
                                ),
                                Language::German => format!(
                                    "v{}  ·  Änderungen und Versionsvergleich",
                                    env!("CARGO_PKG_VERSION")
                                ),
                                Language::Russian => format!(
                                    "v{}  ·  Изменения и сравнение версий",
                                    env!("CARGO_PKG_VERSION")
                                ),
                                Language::Spanish => format!(
                                    "v{}  ·  Novedades y comparación de versiones",
                                    env!("CARGO_PKG_VERSION")
                                ),
                                Language::ChineseSimplified => format!(
                                    "v{}  ·  最新功能与历史版本对比",
                                    env!("CARGO_PKG_VERSION")
                                ),
                                Language::English => format!(
                                    "v{}  ·  Release highlights and version diff",
                                    env!("CARGO_PKG_VERSION")
                                ),
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(sub)
                                        .font(regular(11.5))
                                        .color(ui_text_secondary()),
                                )
                                .wrap(),
                            );
                        }
                    },
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if popover_circle_icon_btn(
                        ui,
                        28.0,
                        LUCIDE_X,
                        14.0,
                        ui_text_secondary(),
                        0.12,
                        None,
                    ) {
                        act.close = true;
                    }
                });
            });

            ui.add_space(10.0);

            // ── Flat Native Segmented Tab Switcher ────────────────────────────
            let tab_labels = [
                pick_lang(
                    lang,
                    [
                        "What's New",
                        "Có gì mới",
                        "Neuigkeiten",
                        "Что нового",
                        "Novedades",
                        "最新亮点",
                    ],
                ),
                pick_lang(
                    lang,
                    [
                        "Compare",
                        "So sánh phiên bản",
                        "Vergleichen",
                        "Сравнение",
                        "Comparar",
                        "版本对比",
                    ],
                ),
                pick_lang(
                    lang,
                    [
                        "History",
                        "Lịch sử",
                        "Verlauf",
                        "История",
                        "Historial",
                        "历史版本",
                    ],
                ),
            ];
            let cur_tab = match props.state.tab {
                ChangelogTab::WhatsNew => 0,
                ChangelogTab::Compare => 1,
                ChangelogTab::History => 2,
            };
            if let Some(next_tab) = segmented_control(
                ui,
                "motly_changelog_tabs_seg",
                &tab_labels,
                cur_tab,
                props.accent,
            ) {
                props.state.tab = match next_tab {
                    0 => ChangelogTab::WhatsNew,
                    1 => ChangelogTab::Compare,
                    _ => ChangelogTab::History,
                };
                props.state.picker_open = ComparePickerOpen::None;
            }

            ui.add_space(10.0);

            // ── Dynamic Scrollable Editorial Body (guarantees sticky footer never clips) ──
            let (stacked_footer, footer_reserve) = changelog_footer_metrics(inner_w);
            let scroll_h = (ui.available_height() - footer_reserve).max(60.0);

            ScrollArea::vertical()
                .id_salt(("motly_changelog_scroll", props.state.tab))
                .max_height(scroll_h)
                .min_scrolled_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width((inner_w - 14.0).max(210.0));
                    match props.state.tab {
                        ChangelogTab::WhatsNew => {
                            render_whats_new_tab(ui, props.state, props.accent, lang);
                        }
                        ChangelogTab::Compare => {
                            render_compare_tab(ui, props.state, props.accent, lang);
                        }
                        ChangelogTab::History => {
                            render_history_tab(ui, props.state, props.accent, lang);
                        }
                    }
                    ui.add_space(8.0);
                });

            card_divider(ui);

            // ── Sticky Footer ─────────────────────────────────────────────────
            let mut dont_show = !*props.show_on_update;
            let chk_lbl = match lang {
                Language::Vietnamese => "Không tự hiện lại sau khi cập nhật",
                Language::German => "Nach Updates nicht mehr automatisch zeigen",
                Language::Russian => "Не показывать автоматически после обновлений",
                Language::Spanish => "No volver a mostrar tras actualizar",
                Language::ChineseSimplified => "更新后不再自动弹出",
                Language::English => "Don't show automatically after updates",
            };
            let done_lbl = match lang {
                Language::Vietnamese => "Bắt đầu nghe",
                Language::German => "Verstanden",
                Language::Russian => "Понятно",
                Language::Spanish => "Entendido",
                Language::ChineseSimplified => "开始聆听",
                Language::English => "Got it",
            };
            let render_footer_buttons = |ui: &mut Ui, act: &mut ChangelogModalAction| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if settings_button(ui, done_lbl, true, props.accent).clicked() {
                    act.close = true;
                }
                if settings_button(ui, "GitHub Releases", false, props.accent).clicked() {
                    act.open_external_url = Some(GITHUB_RELEASES_URL.to_string());
                }
            };

            if stacked_footer {
                if render_apple_checkbox(ui, &mut dont_show, chk_lbl, inner_w, props.accent) {
                    *props.show_on_update = !dont_show;
                    act.config_changed = true;
                }
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    vec2(inner_w, crate::ui::settings::primitives::SETTINGS_CTRL_H),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        render_footer_buttons(ui, &mut act);
                    },
                );
            } else {
                let chk_max_w = (inner_w - 270.0).max(160.0);
                ui.horizontal(|ui| {
                    if render_apple_checkbox(ui, &mut dont_show, chk_lbl, chk_max_w, props.accent) {
                        *props.show_on_update = !dont_show;
                        act.config_changed = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        render_footer_buttons(ui, &mut act);
                    });
                });
            }
        },
    );

    if dismissed {
        act.close = true;
    }
    act
}

fn render_whats_new_tab(
    ui: &mut Ui,
    state: &mut ChangelogModalState,
    accent: Color32,
    lang: Language,
) {
    let latest = RELEASES[0];
    let old_idx = state
        .upgraded_from_idx
        .unwrap_or_else(|| 1.min(RELEASES.len().saturating_sub(1)));
    let diff = summarize_changes_between(old_idx, 0);

    // Quiet single-line editorial delta strip (zero nested accent-stroked banner box)
    if diff.releases > 0 {
        let old_lbl = RELEASES[old_idx].short_label(lang);
        let msg = match (lang, diff.security_count > 0) {
            (Language::Vietnamese, true) => format!(
                "So với {old_lbl}: +{} mới · {} nâng cấp · {} sửa lỗi · {} bảo mật",
                diff.new_count, diff.improved_count, diff.fixed_count, diff.security_count
            ),
            (Language::Vietnamese, false) => format!(
                "So với {old_lbl}: +{} mới · {} nâng cấp · {} sửa lỗi",
                diff.new_count, diff.improved_count, diff.fixed_count
            ),
            (_, true) => format!(
                "Since {old_lbl}: +{} new · {} improved · {} fixed · {} security",
                diff.new_count, diff.improved_count, diff.fixed_count, diff.security_count
            ),
            (_, false) => format!(
                "Since {old_lbl}: +{} new · {} improved · {} fixed",
                diff.new_count, diff.improved_count, diff.fixed_count
            ),
        };
        let cta = match lang {
            Language::Vietnamese => "So sánh",
            Language::German => "Vergleichen",
            Language::Russian => "Сравнить",
            Language::Spanish => "Comparar",
            Language::ChineseSimplified => "详细对比",
            Language::English => "Compare",
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(msg)
                        .font(regular(11.5))
                        .color(ui_text_muted()),
                )
                .wrap(),
            );
            if inline_link_action(ui, cta, accent) {
                state.compare_from_idx = old_idx;
                state.compare_to_idx = 0;
                state.picker_open = ComparePickerOpen::None;
                state.tab = ChangelogTab::Compare;
            }
        });
        card_divider(ui);
    }

    render_editorial_release(ui, latest, accent, lang, true, None);
}

fn render_compare_tab(
    ui: &mut Ui,
    state: &mut ChangelogModalState,
    accent: Color32,
    lang: Language,
) {
    let max_idx = RELEASES.len().saturating_sub(1);
    if max_idx == 0 {
        return;
    }
    state.compare_to_idx = state.compare_to_idx.min(max_idx.saturating_sub(1));
    state.compare_from_idx = state
        .compare_from_idx
        .clamp(state.compare_to_idx + 1, max_idx);

    let (old_lbl, new_lbl) = match lang {
        Language::Vietnamese => ("Từ bản", "Đến bản"),
        Language::German => ("Von", "Bis"),
        Language::Russian => ("С версии", "До версии"),
        Language::Spanish => ("Desde", "Hasta"),
        Language::ChineseSimplified => ("从版本", "到版本"),
        Language::English => ("From", "To"),
    };

    // Clean inline selector bar (zero `< [pill] >` steppers, zero 8-chip pill wall, zero popup z-order bugs)
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        ui.label(
            egui::RichText::new(old_lbl)
                .font(regular(12.0))
                .color(ui_text_muted()),
        );
        if version_picker_trigger(
            ui,
            RELEASES[state.compare_from_idx].short_label(lang),
            state.picker_open == ComparePickerOpen::From,
            false,
            accent,
        ) {
            state.picker_open = if state.picker_open == ComparePickerOpen::From {
                ComparePickerOpen::None
            } else {
                ComparePickerOpen::From
            };
        }

        let (ar, _) = ui.allocate_exact_size(vec2(14.0, 26.0), Sense::hover());
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_ARROW_RIGHT,
            ar.center(),
            12.0,
            ui_text_muted(),
        );

        ui.label(
            egui::RichText::new(new_lbl)
                .font(regular(12.0))
                .color(ui_text_muted()),
        );
        if version_picker_trigger(
            ui,
            RELEASES[state.compare_to_idx].short_label(lang),
            state.picker_open == ComparePickerOpen::To,
            true,
            accent,
        ) {
            state.picker_open = if state.picker_open == ComparePickerOpen::To {
                ComparePickerOpen::None
            } else {
                ComparePickerOpen::To
            };
        }
    });

    // Inline collapsible version list when From or To trigger is open
    if state.picker_open != ComparePickerOpen::None {
        ui.add_space(6.0);
        let light = is_light_theme();
        let bg = if light {
            Color32::from_rgba_unmultiplied(18, 22, 34, 10)
        } else {
            glass(0.05)
        };
        let border = if light {
            Color32::from_rgba_unmultiplied(18, 22, 34, 20)
        } else {
            glass(0.10)
        };
        egui::Frame::NONE
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(RADIUS_CTRL))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let picking_from = state.picker_open == ComparePickerOpen::From;
                for (idx, rel) in RELEASES.iter().enumerate() {
                    let allowed = if picking_from { idx > 0 } else { idx < max_idx };
                    if !allowed {
                        continue;
                    }
                    let selected = if picking_from {
                        state.compare_from_idx == idx
                    } else {
                        state.compare_to_idx == idx
                    };
                    if version_picker_option(ui, rel.short_label(lang), rel.date, selected, accent)
                    {
                        if picking_from {
                            state.compare_from_idx = idx;
                            if state.compare_to_idx >= idx {
                                state.compare_to_idx = 0;
                            }
                        } else {
                            state.compare_to_idx = idx;
                            if state.compare_from_idx <= idx {
                                state.compare_from_idx = (idx + 1).min(max_idx);
                            }
                        }
                        state.picker_open = ComparePickerOpen::None;
                    }
                }
            });
    }

    card_divider(ui);

    // Calm typographic diff metric summary (dots + counts, zero bordered pills)
    let diff = summarize_changes_between(state.compare_from_idx, state.compare_to_idx);
    let span_txt = match lang {
        Language::Vietnamese => format!("{} phiên bản nâng cấp", diff.releases),
        Language::German => format!("{} Versionen neuer", diff.releases),
        Language::Russian => format!("{} обновлений", diff.releases),
        Language::Spanish => format!("{} versiones de diferencia", diff.releases),
        Language::ChineseSimplified => format!("跨越 {} 个版本", diff.releases),
        Language::English => format!("{} release(s) ahead", diff.releases),
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 4.0);
        ui.label(
            egui::RichText::new(span_txt)
                .font(semibold(12.5))
                .color(ui_text_primary()),
        );
        for tag in ChangeTag::ALL {
            let count = diff.count_for(tag);
            if count > 0 {
                render_dot_metric(
                    ui,
                    tag.dot_color(accent),
                    &format!("+{count} {}", tag.label(lang)),
                );
            }
        }
    });
    ui.add_space(10.0);

    // Flat editorial list per release separated by hairline dividers
    let slice = &RELEASES[state.compare_to_idx..state.compare_from_idx];
    for (i, rel) in slice.iter().enumerate() {
        render_editorial_release(
            ui,
            *rel,
            accent,
            lang,
            i == 0 && state.compare_to_idx == 0,
            None,
        );
        if i + 1 < slice.len() {
            card_divider(ui);
        }
    }
}

fn render_history_tab(
    ui: &mut Ui,
    state: &mut ChangelogModalState,
    accent: Color32,
    lang: Language,
) {
    for (idx, rel) in RELEASES.iter().enumerate() {
        let mut compare_clicked = false;
        let cmp_target = (idx > 0).then_some(&mut compare_clicked);
        render_editorial_release(ui, *rel, accent, lang, idx == 0, cmp_target);
        if compare_clicked {
            state.compare_from_idx = idx;
            state.compare_to_idx = 0;
            state.picker_open = ComparePickerOpen::None;
            state.tab = ChangelogTab::Compare;
        }
        if idx + 1 < RELEASES.len() {
            card_divider(ui);
        }
    }
}

/// Editorial flat release section (zero outer rounded card box, zero bordered rainbow pills).
fn render_editorial_release(
    ui: &mut Ui,
    rel: ReleaseNote,
    accent: Color32,
    lang: Language,
    is_latest: bool,
    compare_out: Option<&mut bool>,
) {
    // Eyebrow row: version stamp + date + optional inline Compare link
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        version_stamp(ui, rel.short_label(lang), accent, is_latest);
        ui.label(
            egui::RichText::new(rel.date)
                .font(regular(11.5))
                .color(ui_text_muted()),
        );
        if let Some(clicked_flag) = compare_out {
            let cmp_lbl = match lang {
                Language::Vietnamese => "So với bản mới nhất",
                Language::German => "Mit Aktuell vergleichen",
                Language::Russian => "Сравнить с последней",
                Language::Spanish => "Comparar con última",
                Language::ChineseSimplified => "与最新版对比",
                Language::English => "Compare with Latest",
            };
            let link_galley = ui.painter().layout_no_wrap(
                cmp_lbl.to_string(),
                semibold(11.5),
                Color32::PLACEHOLDER,
            );
            let link_w = link_galley.size().x + 16.0;
            if ui.available_size_before_wrap().x >= link_w + 4.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if inline_link_action_galley(ui, link_galley, accent) {
                        *clicked_flag = true;
                    }
                });
            } else if inline_link_action_galley(ui, link_galley, accent) {
                *clicked_flag = true;
            }
        }
    });

    ui.add_space(5.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(rel.title(lang))
                .font(bold(14.5))
                .color(ui_text_primary()),
        )
        .wrap(),
    );
    ui.add_space(3.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(rel.summary(lang))
                .font(regular(12.0))
                .color(ui_text_secondary()),
        )
        .wrap(),
    );
    ui.add_space(8.0);

    // Editorial items grouped cleanly by ChangeTag (dot + quiet label + breathable copy)
    for tag in ChangeTag::ALL {
        if !rel.items.iter().any(|item| item.tag == tag) {
            continue;
        }
        let dot_col = tag.dot_color(accent);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (dr, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
            ui.painter().circle_filled(dr.center(), 3.0, dot_col);
            ui.label(
                egui::RichText::new(tag.label(lang))
                    .font(semibold(11.5))
                    .color(ui_text_secondary()),
            );
        });
        ui.add_space(3.0);
        for item in rel.items {
            if item.tag != tag {
                continue;
            }
            ui.horizontal_top(|ui| {
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(item.text(lang))
                                .font(regular(12.0))
                                .color(ui_text_primary()),
                        )
                        .wrap(),
                    );
                    for pr in item.prs {
                        pr_link(ui, *pr);
                    }
                });
            });
            ui.add_space(4.0);
        }
        ui.add_space(4.0);
    }
}

/// GitHub-style blue `#123` pull request link (opens the PR in the default browser).
fn pr_link(ui: &mut Ui, pr: u16) {
    let col = if is_light_theme() {
        Color32::from_rgb(9, 105, 218)
    } else {
        Color32::from_rgb(88, 166, 255)
    };
    let resp = ui
        .add(
            egui::Label::new(
                egui::RichText::new(format!("#{pr}"))
                    .font(regular(12.0))
                    .color(col),
            )
            .sense(Sense::click()),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        let _ = crate::api::open_safe_https_url(&format!(
            "https://github.com/motly-suana/MotlySCL/pull/{pr}"
        ));
    }
}

fn version_stamp(ui: &mut Ui, text: &str, accent: Color32, highlighted: bool) {
    let (bg, fg) = if highlighted {
        (accent, contrasting_fg(accent))
    } else if is_light_theme() {
        (
            Color32::from_rgba_unmultiplied(18, 22, 34, 16),
            ui_text_primary(),
        )
    } else {
        (glass(0.10), ui_text_primary())
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), semibold(11.0), fg);
    let sz = galley.size() + vec2(12.0, 5.0);
    let (r, _) = ui.allocate_exact_size(sz, Sense::hover());
    ui.painter()
        .rect_filled(r, CornerRadius::same(RADIUS_MICRO), bg);
    ui.painter()
        .galley(r.center() - galley.size() * 0.5, galley, fg);
}

fn render_dot_metric(ui: &mut Ui, col: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (dr, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
        ui.painter().circle_filled(dr.center(), 2.8, col);
        ui.label(
            egui::RichText::new(text)
                .font(regular(11.5))
                .color(ui_text_secondary()),
        );
    });
}

fn changelog_footer_metrics(inner_w: f32) -> (bool, f32) {
    if inner_w < 340.0 {
        (true, 118.0)
    } else if inner_w < 560.0 {
        (true, 102.0)
    } else {
        (false, 58.0)
    }
}

fn inline_link_action(ui: &mut Ui, label: &str, accent: Color32) -> bool {
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), semibold(11.5), Color32::PLACEHOLDER);
    inline_link_action_galley(ui, galley, accent)
}

fn inline_link_action_galley(
    ui: &mut Ui,
    galley: std::sync::Arc<egui::Galley>,
    accent: Color32,
) -> bool {
    let link_col = accent_ink(accent);
    let sz = vec2(galley.size().x + 16.0, 20.0);
    let (r, resp) = ui.allocate_exact_size(sz, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let col = if resp.hovered() {
        ui_text_primary()
    } else {
        link_col
    };
    ui.painter().galley(
        pos2(r.left(), r.center().y - galley.size().y * 0.5),
        galley,
        col,
    );
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        LUCIDE_ARROW_RIGHT,
        pos2(r.right() - 6.0, r.center().y),
        12.0,
        col,
    );
    resp.clicked()
}

fn version_picker_trigger(
    ui: &mut Ui,
    label: &str,
    open: bool,
    highlighted: bool,
    accent: Color32,
) -> bool {
    let font = semibold(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, ui_text_primary());
    let sz = vec2(galley.size().x + 30.0, 28.0);
    let (r, resp) = ui.allocate_exact_size(sz, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12));
    let light = is_light_theme();
    let bg = if open {
        with_alpha(accent, if light { 0.15 } else { 0.22 })
    } else if highlighted {
        with_alpha(accent, if light { 0.11 } else { 0.16 })
    } else if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, (10.0 + 10.0 * h) as u8)
    } else {
        glass(0.06 + 0.05 * h)
    };
    let border = if open || highlighted {
        with_alpha(accent, 0.52)
    } else if light {
        Color32::from_rgba_unmultiplied(18, 22, 34, 24)
    } else {
        glass(0.11)
    };
    ui.painter()
        .rect_filled(r, CornerRadius::same(RADIUS_CTRL), bg);
    ui.painter().rect_stroke(
        r,
        CornerRadius::same(RADIUS_CTRL),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(r.left() + 10.0, r.center().y - galley.size().y * 0.5),
        galley,
        ui_text_primary(),
    );
    let chev = if open {
        LUCIDE_CHEVRON_DOWN
    } else {
        LUCIDE_CHEVRON_RIGHT
    };
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        chev,
        pos2(r.right() - 11.0, r.center().y),
        12.0,
        if open {
            accent_ink(accent)
        } else {
            ui_text_muted()
        },
    );
    resp.clicked()
}

fn version_picker_option(
    ui: &mut Ui,
    label: &str,
    date: &str,
    selected: bool,
    accent: Color32,
) -> bool {
    let w = ui.available_width().max(140.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let light = is_light_theme();
    if selected {
        ui.painter().rect_filled(
            r,
            CornerRadius::same(RADIUS_MICRO),
            with_alpha(accent, if light { 0.13 } else { 0.18 }),
        );
    } else if resp.hovered() {
        ui.painter().rect_filled(
            r,
            CornerRadius::same(RADIUS_MICRO),
            if light {
                Color32::from_rgba_unmultiplied(18, 22, 34, 12)
            } else {
                glass(0.06)
            },
        );
    }
    if selected {
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_CHECK,
            pos2(r.left() + 12.0, r.center().y),
            12.0,
            accent_ink(accent),
        );
    }
    let g_date = ui
        .painter()
        .layout_no_wrap(date.to_string(), regular(11.0), ui_text_muted());
    let max_lbl_w = (r.width() - g_date.size().x - 42.0).max(40.0);
    let lbl_font = if selected {
        semibold(12.0)
    } else {
        regular(12.0)
    };
    text_elided(
        ui,
        pos2(r.left() + 26.0, r.center().y - 7.5),
        label,
        lbl_font,
        ui_text_primary(),
        max_lbl_w,
    );
    ui.painter().galley(
        pos2(
            r.right() - g_date.size().x - 8.0,
            r.center().y - g_date.size().y * 0.5,
        ),
        g_date,
        ui_text_muted(),
    );
    resp.clicked()
}

fn render_apple_checkbox(
    ui: &mut Ui,
    checked: &mut bool,
    label: &str,
    max_width: f32,
    accent: Color32,
) -> bool {
    let mut changed = false;
    let text_w = (max_width - 28.0).max(80.0);
    horizontal_bar_row(ui, 18.0, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (box_r, box_resp) = ui.allocate_exact_size(Vec2::splat(17.0), Sense::click());
        let box_resp = box_resp.on_hover_cursor(CursorIcon::PointingHand);
        let bg = if *checked {
            accent
        } else if box_resp.hovered() {
            glass(0.14)
        } else {
            glass(0.08)
        };
        ui.painter()
            .rect_filled(box_r, CornerRadius::same(RADIUS_MICRO), bg);
        ui.painter().rect_stroke(
            box_r,
            CornerRadius::same(RADIUS_MICRO),
            Stroke::new(
                1.0_f32,
                if *checked {
                    accent
                } else if is_light_theme() {
                    Color32::from_rgba_unmultiplied(24, 30, 44, 64)
                } else {
                    glass(0.28)
                },
            ),
            StrokeKind::Inside,
        );
        if *checked {
            paint_lucide(
                ui.ctx(),
                ui.painter(),
                LUCIDE_CHECK,
                box_r.center(),
                12.0,
                contrasting_fg(accent),
            );
        }
        let lbl_resp = ui
            .allocate_ui_with_layout(
                vec2(text_w, 18.0),
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    ui.set_max_width(text_w);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(label)
                                .font(regular(12.0))
                                .color(ui_text_secondary()),
                        )
                        .wrap()
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                },
            )
            .inner;
        if box_resp.clicked() || lbl_resp.clicked() {
            *checked = !*checked;
            changed = true;
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::changelog_footer_metrics;

    #[test]
    fn changelog_footer_stacks_and_reserves_enough_vertical_room() {
        // Ultra-narrow modal (mw=300 => inner_w=260) needs 118px for 3-line DE/RU checkbox + buttons
        assert_eq!(changelog_footer_metrics(260.0), (true, 118.0));
        assert_eq!(changelog_footer_metrics(339.0), (true, 118.0));
        // Mid-narrow (340..560) stacks cleanly within 102px
        assert_eq!(changelog_footer_metrics(510.0), (true, 102.0));
        assert_eq!(changelog_footer_metrics(559.0), (true, 102.0));
        // Wide modal (>= 560px) fits checkbox + both localized buttons on one clean row
        assert_eq!(changelog_footer_metrics(560.0), (false, 58.0));
        assert_eq!(changelog_footer_metrics(660.0), (false, 58.0));
    }
}
