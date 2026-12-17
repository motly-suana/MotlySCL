// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! SoundCloud Web-style horizontal Discover shelves (`<` / `>` carousel controls,
//! borderless square artwork cards, and 2D horizontal+vertical viewport culling).

use egui::scroll_area::ScrollBarVisibility;
use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::i18n::{tracks_count, Language};
use crate::models::Track;
use crate::ui::icons::paint_play;
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, is_light_theme, lerp_color, regular, semibold, shade,
    spring_scale, ui_text_muted, ui_text_primary, ui_text_secondary, with_alpha,
};
use crate::ui::widgets::{paint_artwork, paint_liquid_glass_card, soft_shadow, text_elided};

pub const SHELF_CARD_W: f32 = 172.0;
pub const SHELF_CARD_GAP: f32 = 16.0;
const SHELF_VIEWPORT_BUFFER_Y: f32 = 220.0;

fn paint_chevron(painter: &egui::Painter, center: Pos2, size: f32, right: bool, color: Color32) {
    let dx = if right { size * 0.45 } else { -size * 0.45 };
    let stroke = Stroke::new(1.9_f32, color);
    painter.line_segment(
        [
            pos2(center.x - dx * 0.5, center.y - size * 0.72),
            pos2(center.x + dx, center.y),
        ],
        stroke,
    );
    painter.line_segment(
        [
            pos2(center.x + dx, center.y),
            pos2(center.x - dx * 0.5, center.y + size * 0.72),
        ],
        stroke,
    );
}

fn header_arrow_button(
    ui: &mut Ui,
    id: Id,
    right: bool,
    enabled: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    let resp = if enabled {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    let h = ease_out_cubic(anim_bool(
        ui.ctx(),
        id.with("h"),
        enabled && resp.hovered(),
        0.12,
    ));
    if h > 0.01 {
        ui.painter()
            .circle_filled(rect.center(), 12.0, glass(0.11 * h));
    }
    let col = if !enabled {
        with_alpha(ui_text_muted(), 0.45)
    } else {
        lerp_color(ui_text_secondary(), ui_text_primary(), h)
    };
    paint_chevron(ui.painter(), rect.center(), 4.8, right, col);
    enabled && resp.clicked()
}

/// Renders a PureTune / Apple Music horizontal shelf with bold section title, inline
/// `<` / `>` controls on the right of the header, hidden scrollbar, and 2D culling.
pub fn render_horizontal_shelf<R>(
    ui: &mut Ui,
    shelf_id: impl std::hash::Hash + Copy,
    title: &str,
    subtitle: Option<&str>,
    _accent: Color32,
    add_cards: impl FnOnce(&mut Ui) -> R,
) -> R {
    let pending_key = Id::new(("motly_shelf_target_x", shelf_id));
    let metrics_key = Id::new(("motly_shelf_metrics", shelf_id));
    let (prev_scroll_x, prev_max_scroll) = ui
        .ctx()
        .data(|d| d.get_temp::<(f32, f32)>(metrics_key).unwrap_or((0.0, 0.0)));
    let step = (SHELF_CARD_W + SHELF_CARD_GAP) * 3.0;

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                egui::RichText::new(title)
                    .font(bold(18.5))
                    .color(ui_text_primary()),
            );
            if let Some(sub) = subtitle {
                ui.add_space(1.0);
                ui.label(
                    egui::RichText::new(sub)
                        .font(regular(12.0))
                        .color(ui_text_secondary()),
                );
            }
        });
        if prev_max_scroll > 4.0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if header_arrow_button(
                    ui,
                    Id::new(("motly_shelf_next", shelf_id)),
                    true,
                    prev_scroll_x + 4.0 < prev_max_scroll,
                ) {
                    let next_x = (prev_scroll_x + step).min(prev_max_scroll);
                    ui.ctx().data_mut(|d| d.insert_temp(pending_key, next_x));
                    ui.ctx().request_repaint();
                }
                if header_arrow_button(
                    ui,
                    Id::new(("motly_shelf_prev", shelf_id)),
                    false,
                    prev_scroll_x > 4.0,
                ) {
                    let next_x = (prev_scroll_x - step).max(0.0);
                    ui.ctx().data_mut(|d| d.insert_temp(pending_key, next_x));
                    ui.ctx().request_repaint();
                }
            });
        }
    });
    ui.add_space(10.0);

    let target_x = ui.ctx().data_mut(|d| d.remove_temp::<f32>(pending_key));

    let mut sa = ScrollArea::horizontal()
        .id_salt(("motly_shelf_scroll", shelf_id))
        .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, true]);
    if let Some(x) = target_x {
        sa = sa.horizontal_scroll_offset(x);
    }

    let out = sa.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SHELF_CARD_GAP;
            add_cards(ui)
        })
        .inner
    });

    let scroll_x = out.state.offset.x;
    let max_scroll = (out.content_size.x - out.inner_rect.width()).max(0.0);
    ui.ctx()
        .data_mut(|d| d.insert_temp(metrics_key, (scroll_x, max_scroll)));

    ui.add_space(22.0);
    out.inner
}

/// Renders a clean borderless SoundCloud Web-style square artwork card with 2-line title +
/// subtitle underneath and 2D viewport culling (zero artwork fetches/textures offscreen).
/// Returns `(open_clicked, play_clicked, card_response)`.
#[allow(clippy::too_many_arguments)]
pub fn web_shelf_card(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    width: f32,
    title: &str,
    subtitle: &str,
    artwork_url: Option<&str>,
    is_active: bool,
    artwork: &mut ArtworkCache,
    accent: Color32,
) -> (bool, bool, egui::Response) {
    let art_sz = width;
    let card_h = art_sz + 48.0;
    let (card_r, resp) = ui.allocate_exact_size(vec2(width, card_h), Sense::click());

    // Strict 2D culling (1 buffered card horizontally + 1 row vertically) so offscreen
    // shelf cards allocate 0 bytes in ArtworkCache.
    if !ui.is_rect_visible(card_r.expand2(vec2(width + SHELF_CARD_GAP, SHELF_VIEWPORT_BUFFER_Y))) {
        return (false, false, resp);
    }

    let art_r = Rect::from_min_size(card_r.min, Vec2::splat(art_sz));
    if is_light_theme() {
        soft_shadow(ui.painter(), art_r, 16.0, 10.0, 0.14);
    }
    paint_artwork(ui, artwork, artwork_url, art_r, 16.0);

    if !ui.is_rect_visible(card_r) {
        return (false, false, resp);
    }

    let id = ui.id().with(id_salt);
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let play_c = pos2(art_r.right() - 24.0, art_r.bottom() - 24.0);
    let play_hit = Rect::from_center_size(play_c, Vec2::splat(36.0));
    let play_resp = ui
        .interact(play_hit, id.with("play"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered() || play_resp.hovered();
    let h = ease_out_cubic(anim_bool(ui.ctx(), id.with("h"), hovered, 0.14));

    if h > 0.02 {
        ui.painter()
            .rect_filled(art_r, CornerRadius::same(16), shade(0.16 * h));
    }
    if is_active {
        ui.painter().rect_stroke(
            art_r,
            CornerRadius::same(16),
            Stroke::new(1.5_f32, with_alpha(accent, 0.85)),
            StrokeKind::Inside,
        );
    } else if h > 0.02 {
        ui.painter().rect_stroke(
            art_r,
            CornerRadius::same(16),
            Stroke::new(1.0_f32, glass(0.14 * h)),
            StrokeKind::Inside,
        );
    }

    if is_active || h > 0.04 {
        let a = if is_active { 0.96 } else { h };
        ui.painter().circle_filled(play_c, 17.5, shade(0.32 * a));
        ui.painter()
            .circle_filled(play_c, 16.5 * (0.92 + 0.08 * a), with_alpha(accent, 0.96 * a));
        paint_play(
            ui.painter(),
            play_c + vec2(1.0, 0.0),
            7.0,
            with_alpha(Color32::WHITE, a),
        );
    }

    let title_y = art_r.bottom() + 8.0;
    let title_col = if is_active { accent } else { ui_text_primary() };
    text_elided(ui, pos2(card_r.left(), title_y), title, bold(13.5), title_col, width);
    text_elided(
        ui,
        pos2(card_r.left(), title_y + 19.0),
        subtitle,
        regular(12.0),
        ui_text_secondary(),
        width,
    );

    let play = play_resp.clicked();
    let open = resp.clicked() && !play;
    (open, play, resp)
}

/// Renders the signature PureTune / Apple Music "Daily Mix / Made For You" hero banner card
/// at the top of Discover: elevated white/frosted card, ghost date watermark, crimson Play pill,
/// 3 clickable numbered preview tracks (`01` / `02` / `03`), and stacked dual rounded covers.
/// Returns `Some(track_index)` when Play or a preview row is clicked.
#[allow(clippy::too_many_arguments)]
pub fn render_daily_mix_hero(
    ui: &mut Ui,
    eyebrow: &str,
    title: &str,
    watermark: &str,
    play_label: &str,
    tracks: &[Track],
    artwork: &mut ArtworkCache,
    accent: Color32,
    lang: Language,
) -> Option<usize> {
    if tracks.is_empty() {
        return None;
    }
    let mut clicked_index = None;
    let card_h = 148.0;
    let avail_w = ui.available_width().max(260.0);
    let (card_r, _) = ui.allocate_exact_size(vec2(avail_w, card_h), Sense::hover());

    // Elevated crisp PureTune card surface (luminous white in Light Pearl, sleek dark glass in Dark)
    let light = is_light_theme();
    if light {
        soft_shadow(ui.painter(), card_r, 20.0, 18.0, 0.13);
        ui.painter().rect_filled(
            card_r,
            CornerRadius::same(20),
            Color32::from_rgba_unmultiplied(255, 255, 255, 246),
        );
        ui.painter().rect_stroke(
            card_r,
            CornerRadius::same(20),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(18, 22, 34, 18)),
            StrokeKind::Inside,
        );
    } else {
        paint_liquid_glass_card(ui.painter(), card_r, 20, 0.30, Some(accent));
    }

    // Subtle decorative ghost date watermark ("12/11") in the center background
    if avail_w >= 540.0 {
        let wm_col = if light {
            Color32::from_rgba_unmultiplied(20, 24, 38, 13)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 13)
        };
        ui.painter().text(
            pos2(card_r.center().x - 10.0, card_r.center().y + 4.0),
            egui::Align2::CENTER_CENTER,
            watermark,
            bold(72.0),
            wm_col,
        );
    }

    // Far-right stacked dual rounded square covers (when card has width)
    let show_covers = avail_w >= 460.0;
    let covers_left = if show_covers {
        let front_sz = 94.0;
        let front_r = Rect::from_min_size(
            pos2(card_r.right() - 22.0 - front_sz, card_r.center().y - front_sz * 0.5),
            Vec2::splat(front_sz),
        );
        if let Some(second) = tracks.get(1) {
            let back_sz = 76.0;
            let back_r = Rect::from_min_size(
                pos2(front_r.left() - 24.0, card_r.center().y - back_sz * 0.5),
                Vec2::splat(back_sz),
            );
            soft_shadow(ui.painter(), back_r, 12.0, 10.0, 0.22);
            paint_artwork(
                ui,
                artwork,
                second
                    .artwork_url
                    .as_deref()
                    .or(second.artist_avatar_url.as_deref()),
                back_r,
                12.0,
            );
            ui.painter()
                .rect_filled(back_r, CornerRadius::same(12), shade(0.18));
        }
        soft_shadow(ui.painter(), front_r, 16.0, 16.0, if light { 0.22 } else { 0.42 });
        let first = &tracks[0];
        paint_artwork(
            ui,
            artwork,
            first
                .artwork_url
                .as_deref()
                .or(first.artist_avatar_url.as_deref()),
            front_r,
            16.0,
        );
        front_r.left() - 36.0
    } else {
        card_r.right() - 20.0
    };

    // Left column: eyebrow pill + bold title + artist summary + crimson-accent Play pill
    let left_x = card_r.left() + 24.0;
    let show_preview_list = avail_w >= 680.0;
    let left_max_w = if show_preview_list {
        ((covers_left - left_x) * 0.44).clamp(190.0, 320.0)
    } else {
        (covers_left - left_x - 10.0).max(150.0)
    };

    // Eyebrow badge
    let eg = ui.painter().layout_no_wrap(eyebrow.to_string(), semibold(10.5), accent);
    let eb_r = Rect::from_min_size(
        pos2(left_x, card_r.top() + 18.0),
        vec2((eg.size().x + 16.0).min(left_max_w), 21.0),
    );
    ui.painter()
        .rect_filled(eb_r, CornerRadius::same(10), with_alpha(accent, 0.13));
    ui.painter()
        .galley(pos2(eb_r.left() + 8.0, eb_r.center().y - eg.size().y * 0.5), eg, accent);

    // Bold title
    text_elided(
        ui,
        pos2(left_x, eb_r.bottom() + 8.0),
        title,
        bold(22.0),
        ui_text_primary(),
        left_max_w,
    );

    // Artists summary + total track count
    let mut artists: Vec<&str> = Vec::with_capacity(3);
    for t in tracks {
        if !t.artist.is_empty() && !artists.contains(&t.artist.as_str()) {
            artists.push(&t.artist);
            if artists.len() == 3 {
                break;
            }
        }
    }
    let summary = if artists.is_empty() {
        tracks_count(lang, tracks.len())
    } else {
        format!("{} · {}", artists.join(" / "), tracks_count(lang, tracks.len()))
    };
    text_elided(
        ui,
        pos2(left_x, eb_r.bottom() + 36.0),
        &summary,
        regular(12.0),
        ui_text_secondary(),
        left_max_w,
    );

    // Bold crimson/accent Play pill button
    let play_g = ui
        .painter()
        .layout_no_wrap(play_label.to_string(), semibold(13.0), Color32::WHITE);
    let play_w = (play_g.size().x + 42.0).clamp(92.0, 148.0);
    let play_base = Rect::from_min_size(pos2(left_x, card_r.bottom() - 46.0), vec2(play_w, 32.0));
    let play_resp = ui
        .interact(play_base, Id::new("motly_daily_hero_play"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let ph = ease_out_cubic(anim_bool(ui.ctx(), play_resp.id.with("h"), play_resp.hovered(), 0.14));
    let psc = spring_scale(
        ui.ctx(),
        play_resp.id,
        play_resp.hovered(),
        play_resp.is_pointer_button_down_on(),
    );
    let play_r = Rect::from_center_size(play_base.center(), play_base.size() * psc);
    ui.painter().rect_filled(
        play_r,
        CornerRadius::same(16),
        lerp_color(accent, Color32::WHITE, 0.12 * ph),
    );
    paint_play(
        ui.painter(),
        pos2(play_r.left() + 18.0, play_r.center().y),
        5.5,
        Color32::WHITE,
    );
    ui.painter().galley(
        pos2(play_r.left() + 28.0, play_r.center().y - play_g.size().y * 0.5),
        play_g,
        Color32::WHITE,
    );
    if play_resp.clicked() {
        clicked_index = Some(0);
    }

    // Center-right clickable numbered preview tracks ("01", "02", "03")
    if show_preview_list {
        let list_left = left_x + left_max_w + 26.0;
        let list_w = (covers_left - list_left - 12.0).max(120.0);
        let row_h = 28.0;
        let list_top = card_r.center().y - (row_h * 3.0) * 0.5;
        for (idx, trk) in tracks.iter().take(3).enumerate() {
            let row_r = Rect::from_min_size(
                pos2(list_left, list_top + idx as f32 * row_h),
                vec2(list_w, row_h - 2.0),
            );
            let rresp = ui
                .interact(row_r, Id::new(("motly_daily_hero_row", idx, trk.id)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let rh = ease_out_cubic(anim_bool(
                ui.ctx(),
                rresp.id.with("h"),
                rresp.hovered(),
                0.12,
            ));
            if rh > 0.01 {
                ui.painter()
                    .rect_filled(row_r, CornerRadius::same(8), glass(0.08 * rh));
            }
            let num_col = if idx == 0 {
                ui_text_primary()
            } else {
                ui_text_muted()
            };
            ui.painter().text(
                pos2(row_r.left() + 8.0, row_r.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{:02}", idx + 1),
                if idx == 0 { bold(12.0) } else { semibold(11.5) },
                num_col,
            );
            let line = format!("{} - {}", trk.title, trk.artist);
            let txt_col = if idx == 0 {
                ui_text_primary()
            } else if idx == 1 {
                ui_text_secondary()
            } else {
                ui_text_muted()
            };
            let font = if idx == 0 { semibold(12.5) } else { regular(12.0) };
            text_elided(
                ui,
                pos2(row_r.left() + 30.0, row_r.center().y - 7.5),
                &line,
                font,
                lerp_color(txt_col, ui_text_primary(), rh),
                (list_w - 36.0).max(40.0),
            );
            if rresp.clicked() {
                clicked_index = Some(idx);
            }
        }
    }

    ui.add_space(20.0);
    clicked_index
}
