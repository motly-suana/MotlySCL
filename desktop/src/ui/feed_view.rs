// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Dedicated Following Feed UI view (Uploads + Reposts).
//! - Uses `ScrollArea::vertical().show_rows(...)` so layout & paint cost stay strictly O(visible rows).
//! - Pure in-memory filter (`All` vs `UploadsOnly`) with zero extra network calls.
//! - Zero background polling: refreshes only when explicitly opened or clicked by the user.

use egui::{Color32, Sense, Ui, Vec2};

use crate::artwork::ArtworkCache;
use crate::config::TrackLayout;
use crate::i18n::{tr, Language};
use crate::models::{FeedFilter, FeedItem};
use crate::ui::theme::{bold, regular, ERROR_RED, ui_text_primary, ui_text_secondary};
use crate::ui::widgets::{
    bounded_header_title, chip_toggle, empty_state, horizontal_bar_row, layout_mode_toggle,
    layout_pill_button, paint_spinner, pill_button, pill_button_with_galley,
    render_tracks_virtualized, TrackListActions,
};
use crate::waveform::WaveformCache;

#[derive(Default)]
pub struct FeedViewAction {
    pub track: TrackListActions,
    pub remove_item_index: Option<usize>,
    pub open_sign_in: bool,
    pub refresh: bool,
    pub load_more: bool,
    pub layout_changed: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn render_following_view(
    ui: &mut Ui,
    signed_in: bool,
    items: &[FeedItem],
    filter: &mut FeedFilter,
    has_more: bool,
    busy: bool,
    error: Option<&str>,
    current_id: Option<u64>,
    is_playing: bool,
    active_pos_secs: f64,
    compact: bool,
    track_layout: &mut TrackLayout,
    artwork: &mut ArtworkCache,
    waveform: &mut WaveformCache,
    accent: Color32,
    time: f64,
    lang: Language,
) -> FeedViewAction {
    let mut action = FeedViewAction::default();
    let s = tr(lang);

    if !signed_in {
        ui.add_space(48.0);
        empty_state(ui, s.feed_signin_title, s.feed_signin_sub);
        ui.add_space(14.0);
        ui.vertical_centered(|ui| {
            if pill_button(ui, s.signin_btn, true, accent).clicked() {
                action.open_sign_in = true;
            }
        });
        return action;
    }

    // Header: Title + Refresh button (responsive 1-row / 2-row so narrow windows never collide)
    let feed_title_w = ui
        .painter()
        .layout_no_wrap(s.feed_title.to_string(), bold(24.0), Color32::PLACEHOLDER)
        .size()
        .x;
    let ref_lbl = if busy { s.loading } else { s.feed_refresh_btn };
    let (ref_g, ref_sz, ref_fg) = layout_pill_button(ui, ref_lbl, false, accent);
    let feed_avail = ui.available_width().max(120.0);
    let feed_single_row = feed_avail >= feed_title_w + 18.0 + 92.0 + 16.0 + ref_sz.x;

    horizontal_bar_row(ui, 34.0, |ui| {
        if feed_single_row {
            ui.label(
                egui::RichText::new(s.feed_title)
                    .font(bold(24.0))
                    .color(ui_text_primary()),
            );
        } else {
            bounded_header_title(
                ui,
                feed_avail - 92.0 - 12.0,
                34.0,
                s.feed_title,
                24.0,
                feed_title_w,
                None,
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if layout_mode_toggle(ui, track_layout, accent, lang) {
                action.layout_changed = true;
            }
            if feed_single_row {
                ui.add_space(6.0);
                if pill_button_with_galley(ui, ref_g.clone(), ref_sz, ref_fg, false, accent)
                    .clicked()
                    && !busy
                {
                    action.refresh = true;
                }
            }
        });
    });
    if !feed_single_row {
        ui.add_space(6.0);
        if pill_button_with_galley(ui, ref_g, ref_sz, ref_fg, false, accent).clicked() && !busy {
            action.refresh = true;
        }
    }
    ui.add_space(3.0);
    ui.label(
        egui::RichText::new(s.feed_sub)
            .font(regular(12.5))
            .color(ui_text_secondary()),
    );
    ui.add_space(10.0);

    // Filter chips: All (Uploads + Reposts) vs Uploads only (pure in-memory, 0 API calls)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if chip_toggle(ui, s.feed_filter_all, *filter == FeedFilter::All, accent).clicked() {
            *filter = FeedFilter::All;
        }
        if chip_toggle(
            ui,
            s.feed_filter_uploads,
            *filter == FeedFilter::UploadsOnly,
            accent,
        )
        .clicked()
        {
            *filter = FeedFilter::UploadsOnly;
        }
    });

    if let Some(err) = error {
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(err)
                .font(regular(13.0))
                .color(ERROR_RED),
        );
    }
    ui.add_space(10.0);

    // Collect indices matching active filter (max 200 items -> tiny stack-friendly slice).
    let visible: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| *filter == FeedFilter::All || !it.is_repost)
        .map(|(idx, _)| idx)
        .collect();

    if visible.is_empty() {
        if busy {
            ui.add_space(48.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
            });
        } else {
            ui.add_space(28.0);
            empty_state(ui, s.feed_empty_title, s.feed_empty_sub);
        }
        return action;
    }

    let load_more_label = has_more.then_some(if busy { s.loading } else { s.feed_load_more });
    let virt = render_tracks_virtualized(
        ui,
        *track_layout,
        "motly_following_feed_virt_scroll",
        "ff_virt",
        visible.len(),
        |display_idx| {
            visible
                .get(display_idx)
                .and_then(|&idx| items.get(idx))
                .map(|item| {
                    (
                        &item.track,
                        item.is_repost.then_some(s.feed_repost_badge),
                        item.reposter.as_deref(),
                    )
                })
        },
        current_id,
        is_playing,
        active_pos_secs,
        compact,
        artwork,
        waveform,
        accent,
        time,
        lang,
        load_more_label,
        busy,
    );
    if let Some((row_idx, r)) = virt.hit {
        if let Some((orig_idx, item)) = visible
            .get(row_idx)
            .and_then(|&orig_idx| items.get(orig_idx).map(|item| (orig_idx, item)))
        {
            if r.remove {
                action.remove_item_index = Some(orig_idx);
            }
            action.track.apply(&item.track, current_id, r, || {
                let list = visible.iter().map(|&i| items[i].track.clone()).collect();
                (row_idx, list)
            });
        }
    }
    if virt.load_more_clicked {
        action.load_more = true;
    }

    action
}
