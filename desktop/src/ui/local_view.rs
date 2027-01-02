// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Local Music Library tab view: folder management chips, native OS folder picker trigger,
//! manual path fallback input, instant zero-alloc filter, and virtualized track list
//! reusing MotlySCL's unified List / Grid / Wave widgets.

use std::path::Path;

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::config::TrackLayout;
use crate::i18n::{tr, tracks_count, Language};
use crate::models::Track;
use crate::ui::icons::{paint_lucide, LUCIDE_FOLDER, LUCIDE_REFRESH, LUCIDE_SEARCH, LUCIDE_X};
use crate::ui::main_view::matches_filter;
use crate::ui::theme::{bold, glass, regular, ui_text_muted, ui_text_primary, ui_text_secondary};
use crate::ui::widgets::{
    bounded_header_title, empty_state, horizontal_bar_row, layout_mode_toggle, layout_pill_button,
    paint_spinner, pill_button_with_galley, pill_button_with_galley_enabled, pill_input_box,
    render_tracks_virtualized, TrackListActions,
};
use crate::waveform::WaveformCache;

/// Memoized local filter cache: `(raw_filter, local_tracks_rev, filtered_indices)`.
pub type LocalFilterCache = Option<(String, u64, Vec<usize>)>;

pub struct LocalViewProps<'a> {
    pub dirs: &'a [String],
    pub tracks: &'a [Track],
    pub tracks_rev: u64,
    pub filter: &'a mut String,
    pub filter_cache: &'a mut LocalFilterCache,
    pub path_input: &'a mut String,
    pub scan_busy: bool,
    pub picker_open: bool,
    pub current_id: Option<u64>,
    pub is_playing: bool,
    pub active_pos_secs: f64,
    pub compact: bool,
    pub track_layout: &'a mut TrackLayout,
    pub artwork: &'a mut ArtworkCache,
    pub waveform: &'a mut WaveformCache,
    pub accent: Color32,
    pub time: f64,
    pub lang: Language,
}

#[derive(Default)]
pub struct LocalViewAction {
    pub add_folder_dialog: bool,
    pub add_folder_path: Option<String>,
    pub remove_folder_index: Option<usize>,
    pub rescan: bool,
    pub play_all: bool,
    pub play_shuffled: bool,
    pub play_unfiltered_index: Option<(usize, Option<f64>)>,
    pub layout_changed: bool,
    pub remove_track_index: Option<usize>,
    pub track: TrackListActions,
}

fn folder_chip_label(raw: &str) -> String {
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if let Some(name) = Path::new(trimmed).file_name().and_then(|s| s.to_str()) {
        if !name.is_empty() {
            return name.to_string();
        }
    }
    raw.to_string()
}

pub fn render_local_view(ui: &mut Ui, props: LocalViewProps<'_>) -> LocalViewAction {
    let mut action = LocalViewAction::default();
    let s = tr(props.lang);

    // ── Header row (responsive: keeps title & action buttons collision-free and vertically centered) ──
    let tracks_cnt_str = tracks_count(props.lang, props.tracks.len());
    let title_w = ui
        .painter()
        .layout_no_wrap(s.local_title.to_string(), bold(22.0), Color32::PLACEHOLDER)
        .size()
        .x;
    let count_w = ui
        .painter()
        .layout_no_wrap(tracks_cnt_str.clone(), regular(13.0), Color32::PLACEHOLDER)
        .size()
        .x;
    let (add_galley, add_sz, add_fg) = layout_pill_button(
        ui,
        s.local_add_folder_btn,
        props.tracks.is_empty(),
        props.accent,
    );
    let play_shuffle = if !props.tracks.is_empty() {
        let p = layout_pill_button(ui, s.play_btn, true, props.accent);
        let sh = layout_pill_button(ui, s.shuffle_btn, false, props.accent);
        Some((p, sh))
    } else {
        None
    };

    // Layout: left = title + 8px + count (with item_spacing 10px each side);
    // right = layout_mode_toggle (92) + 16px + rescan (30) + 10px + add_btn + optional [10px + shuffle + 10px + play].
    let left_header_w = title_w + 18.0 + count_w;
    let right_pills_w = add_sz.x
        + play_shuffle
            .as_ref()
            .map_or(0.0, |((_, p_sz, _), (_, s_sz, _))| p_sz.x + s_sz.x + 20.0);
    let header_avail = ui.available_width().max(120.0);
    let fixed_right_w = 92.0 + 16.0 + 30.0;
    let single_row_needed_w = left_header_w + 18.0 + fixed_right_w + 10.0 + right_pills_w;
    let single_row_header = header_avail >= single_row_needed_w;

    horizontal_bar_row(ui, 32.0, |ui| {
        if single_row_header {
            ui.label(
                egui::RichText::new(s.local_title)
                    .font(bold(22.0))
                    .color(ui_text_primary()),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(&tracks_cnt_str)
                    .font(regular(13.0))
                    .color(ui_text_muted()),
            );
        } else {
            // Bound left title+count slot so verbose locales (VI/DE/RU) never collide with
            // the trailing Rescan + Layout toggle on narrow windows.
            bounded_header_title(
                ui,
                header_avail - fixed_right_w - 12.0,
                32.0,
                s.local_title,
                22.0,
                title_w,
                Some((&tracks_cnt_str, count_w)),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if layout_mode_toggle(ui, props.track_layout, props.accent, props.lang) {
                action.layout_changed = true;
            }
            ui.add_space(6.0);

            // Manual Rescan button (30×30 matching circle diameter 15×2, vertically centered in 32px bar)
            let rescan_sense = if props.scan_busy {
                Sense::hover()
            } else {
                Sense::click()
            };
            let (rr, mut rresp) = ui.allocate_exact_size(Vec2::splat(30.0), rescan_sense);
            if !props.scan_busy {
                rresp = rresp.on_hover_cursor(CursorIcon::PointingHand);
            }
            rresp = rresp.on_hover_text(if props.scan_busy {
                s.local_scanning_lbl
            } else {
                s.local_rescan_btn
            });
            ui.painter().circle_filled(
                rr.center(),
                15.0,
                glass(if rresp.hovered() { 0.14 } else { 0.06 }),
            );
            if props.scan_busy {
                paint_spinner(ui.painter(), rr.center(), 7.5, props.time, props.accent);
            } else {
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_REFRESH,
                    rr.center(),
                    15.0,
                    ui_text_primary(),
                );
                if rresp.clicked() {
                    action.rescan = true;
                }
            }

            if single_row_header {
                if pill_button_with_galley_enabled(
                    ui,
                    add_galley.clone(),
                    add_sz,
                    add_fg,
                    props.tracks.is_empty(),
                    props.accent,
                    !props.picker_open,
                )
                .clicked()
                {
                    action.add_folder_dialog = true;
                }

                if let Some(((p_g, p_sz, p_fg), (s_g, s_sz, s_fg))) = play_shuffle.as_ref() {
                    if pill_button_with_galley(ui, s_g.clone(), *s_sz, *s_fg, false, props.accent)
                        .clicked()
                    {
                        action.play_shuffled = true;
                    }
                    if pill_button_with_galley(ui, p_g.clone(), *p_sz, *p_fg, true, props.accent)
                        .clicked()
                    {
                        action.play_all = true;
                    }
                }
            }
        });
    });

    if !single_row_header {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if let Some(((p_g, p_sz, p_fg), (s_g, s_sz, s_fg))) = play_shuffle {
                if pill_button_with_galley(ui, p_g, p_sz, p_fg, true, props.accent).clicked() {
                    action.play_all = true;
                }
                if pill_button_with_galley(ui, s_g, s_sz, s_fg, false, props.accent).clicked() {
                    action.play_shuffled = true;
                }
            }
            if pill_button_with_galley_enabled(
                ui,
                add_galley,
                add_sz,
                add_fg,
                props.tracks.is_empty(),
                props.accent,
                !props.picker_open,
            )
            .clicked()
            {
                action.add_folder_dialog = true;
            }
        });
    }

    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(s.local_sub)
            .font(regular(12.5))
            .color(ui_text_secondary()),
    );

    // ── Configured folder chips ─────────────────────────────────────────────
    if !props.dirs.is_empty() {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (idx, dir) in props.dirs.iter().enumerate() {
                let label = folder_chip_label(dir);
                let chip_galley =
                    ui.painter()
                        .layout_no_wrap(label, regular(12.0), ui_text_primary());
                let chip_w = (chip_galley.size().x + 48.0).clamp(72.0, 260.0);
                let (rect, resp) = ui.allocate_exact_size(vec2(chip_w, 26.0), Sense::hover());
                let resp = resp.on_hover_text(dir);
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(13),
                    glass(if resp.hovered() { 0.12 } else { 0.07 }),
                );
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(13),
                    Stroke::new(1.0_f32, glass(0.10)),
                    StrokeKind::Inside,
                );
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_FOLDER,
                    pos2(rect.left() + 14.0, rect.center().y),
                    12.5,
                    props.accent,
                );
                let text_rect = Rect::from_min_max(
                    pos2(rect.left() + 25.0, rect.top()),
                    pos2(rect.right() - 22.0, rect.bottom()),
                );
                ui.painter().with_clip_rect(text_rect).galley(
                    pos2(
                        text_rect.left(),
                        rect.center().y - chip_galley.size().y * 0.5,
                    ),
                    chip_galley,
                    ui_text_primary(),
                );

                let close_rect = Rect::from_center_size(
                    pos2(rect.right() - 12.0, rect.center().y),
                    vec2(18.0, 18.0),
                );
                let close_resp = ui
                    .interact(
                        close_rect,
                        ui.id().with(("local_dir_rm", idx)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.local_remove_folder_tip);
                if close_resp.hovered() {
                    ui.painter()
                        .circle_filled(close_rect.center(), 8.0, glass(0.16));
                }
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_X,
                    close_rect.center(),
                    10.5,
                    if close_resp.hovered() {
                        ui_text_primary()
                    } else {
                        ui_text_secondary()
                    },
                );
                if close_resp.clicked() {
                    action.remove_folder_index = Some(idx);
                }
            }
        });
    }

    // ── Filter + manual folder path fallback row ────────────────────────────
    ui.add_space(8.0);
    let avail = ui.available_width().max(120.0);
    let (path_add_galley, path_add_sz, path_add_fg) =
        layout_pill_button(ui, s.local_path_add_btn, false, props.accent);
    let has_tracks = !props.tracks.is_empty();
    // Single-row budget: [filter 180..260] + 8px + [path 180..260] + 8px + [add_btn]
    let inline_all = has_tracks && avail >= 360.0 + 16.0 + path_add_sz.x;

    let mut render_path_and_add = |ui: &mut Ui, path_w: f32| {
        let p_edit = pill_input_box(
            ui,
            path_w,
            "motly_local_path_input",
            LUCIDE_FOLDER,
            13.5,
            props.path_input,
            s.local_path_hint,
            props.accent,
        );
        let submitted_enter = p_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let add_clicked = pill_button_with_galley(
            ui,
            path_add_galley.clone(),
            path_add_sz,
            path_add_fg,
            false,
            props.accent,
        )
        .clicked();
        if (submitted_enter || add_clicked) && !props.path_input.trim().is_empty() {
            action.add_folder_path = Some(props.path_input.trim().to_string());
        }
    };

    if inline_all {
        let boxes_budget = (avail - path_add_sz.x - 16.0).max(160.0);
        let filter_w = (boxes_budget * 0.5).clamp(180.0, 260.0);
        let path_w = (boxes_budget - filter_w).clamp(180.0, 260.0);
        horizontal_bar_row(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let _ = pill_input_box(
                ui,
                filter_w,
                "motly_local_filter_input",
                LUCIDE_SEARCH,
                14.0,
                props.filter,
                s.local_filter_hint,
                props.accent,
            );
            render_path_and_add(ui, path_w);
        });
    } else {
        if has_tracks {
            let filter_w = avail.clamp(avail.min(120.0), 320.0);
            let _ = pill_input_box(
                ui,
                filter_w,
                "motly_local_filter_input",
                LUCIDE_SEARCH,
                14.0,
                props.filter,
                s.local_filter_hint,
                props.accent,
            );
            ui.add_space(6.0);
        }
        // Keep `[Path input + Add button]` paired on one level 32px row whenever >= 80px fits;
        // stack cleanly on ultra-narrow panes so `Add` never overflows past `avail`.
        if avail >= 80.0 + 8.0 + path_add_sz.x {
            let path_w = (avail - path_add_sz.x - 8.0).clamp(80.0, 320.0);
            horizontal_bar_row(ui, 32.0, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                render_path_and_add(ui, path_w);
            });
        } else {
            let p_edit = pill_input_box(
                ui,
                avail,
                "motly_local_path_input",
                LUCIDE_FOLDER,
                13.5,
                props.path_input,
                s.local_path_hint,
                props.accent,
            );
            let submitted_enter =
                p_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(6.0);
            let add_clicked = pill_button_with_galley(
                ui,
                path_add_galley,
                path_add_sz,
                path_add_fg,
                false,
                props.accent,
            )
            .clicked();
            if (submitted_enter || add_clicked) && !props.path_input.trim().is_empty() {
                action.add_folder_path = Some(props.path_input.trim().to_string());
            }
        }
    }

    ui.add_space(8.0);

    // ── Empty / Scanning states ─────────────────────────────────────────────
    if props.tracks.is_empty() {
        if props.scan_busy {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 11.0, props.time, props.accent);
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(s.local_scanning_lbl)
                        .font(regular(13.0))
                        .color(ui_text_secondary()),
                );
            });
        } else {
            empty_state(ui, s.local_empty_title, s.local_empty_sub);
        }
        return action;
    }

    // ── Memoized zero-idle-alloc filter ─────────────────────────────────────
    let valid = props
        .filter_cache
        .as_ref()
        .is_some_and(|(f, rev, _)| f == props.filter && *rev == props.tracks_rev);
    if !valid {
        let needle = props.filter.trim().to_lowercase();
        let needle_ascii = needle.is_ascii();
        let new_indices: Vec<usize> = props
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                needle.is_empty()
                    || matches_filter(&t.title, &needle, needle_ascii)
                    || matches_filter(&t.artist, &needle, needle_ascii)
                    || t.uploader_name
                        .as_deref()
                        .is_some_and(|alb| matches_filter(alb, &needle, needle_ascii))
            })
            .map(|(i, _)| i)
            .collect();
        *props.filter_cache = Some((props.filter.clone(), props.tracks_rev, new_indices));
    }
    let visible_indices: &[usize] = props
        .filter_cache
        .as_ref()
        .map(|(_, _, v)| v.as_slice())
        .unwrap_or(&[]);

    if visible_indices.is_empty() {
        empty_state(ui, s.likes_empty_match_title, s.likes_empty_match_sub);
        return action;
    }

    // ── Virtualized List / Grid / Wave track renderer ───────────────────────
    let virt = render_tracks_virtualized(
        ui,
        *props.track_layout,
        "motly_local_virt_scroll",
        "loc_virt",
        visible_indices.len(),
        |display_idx| {
            visible_indices
                .get(display_idx)
                .and_then(|&orig_idx| props.tracks.get(orig_idx))
                .map(|t| (t, None, None))
        },
        props.current_id,
        props.is_playing,
        props.active_pos_secs,
        props.compact,
        props.artwork,
        props.waveform,
        props.accent,
        props.time,
        props.lang,
        None,
        false,
    );
    if let Some((display_idx, r)) = virt.hit {
        if let Some((orig_idx, track)) = visible_indices
            .get(display_idx)
            .and_then(|&orig_idx| props.tracks.get(orig_idx).map(|track| (orig_idx, track)))
        {
            if r.remove {
                action.remove_track_index = Some(orig_idx);
            }
            let unfiltered = props.filter.trim().is_empty();
            if unfiltered && !r.toggle_play_pause {
                if let Some(secs) = r.resolved_seek_secs(track) {
                    if props.current_id == Some(track.id) {
                        action.track.seek_current_secs = Some(secs);
                    } else {
                        action.play_unfiltered_index = Some((orig_idx, Some(secs)));
                    }
                    let mut aux = r;
                    aux.play = false;
                    aux.seek_fraction = None;
                    aux.seek_secs = None;
                    action.track.apply(track, props.current_id, aux, || {
                        (display_idx, Vec::new())
                    });
                } else if r.play {
                    action.play_unfiltered_index = Some((orig_idx, None));
                    let mut aux = r;
                    aux.play = false;
                    action.track.apply(track, props.current_id, aux, || {
                        (display_idx, Vec::new())
                    });
                } else {
                    action.track.apply(track, props.current_id, r, || {
                        (display_idx, Vec::new())
                    });
                }
            } else {
                action.track.apply(track, props.current_id, r, || {
                    let list: Vec<Track> = visible_indices
                        .iter()
                        .filter_map(|&i| props.tracks.get(i).cloned())
                        .collect();
                    (display_idx, list)
                });
            }
        }
    }

    action
}
