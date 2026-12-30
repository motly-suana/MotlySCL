// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Local Music Library tab view: folder management chips, native OS folder picker trigger,
//! manual path fallback input, instant zero-alloc filter, and virtualized track list
//! reusing MotlySCL's unified List / Grid / Wave widgets.

use std::path::Path;

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::config::TrackLayout;
use crate::i18n::{tr, tracks_count, Language};
use crate::models::Track;
use crate::ui::icons::{paint_lucide, LUCIDE_FOLDER, LUCIDE_REFRESH, LUCIDE_SEARCH, LUCIDE_X};
use crate::ui::main_view::matches_filter;
use crate::ui::theme::{
    bold, glass, regular, ui_text_muted, ui_text_primary, ui_text_secondary, with_alpha,
};
use crate::ui::widgets::{
    empty_state, layout_mode_toggle, paint_spinner, pill_button, render_tracks_virtualized,
    TrackListActions,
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

    // ── Header row ──────────────────────────────────────────────────────────
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(s.local_title)
                .font(bold(22.0))
                .color(ui_text_primary()),
        );
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(tracks_count(props.lang, props.tracks.len()))
                .font(regular(13.0))
                .color(ui_text_muted()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if layout_mode_toggle(ui, props.track_layout, props.accent, props.lang) {
                action.layout_changed = true;
            }
            ui.add_space(6.0);

            // Manual Rescan button (or inline spinner while scanning)
            let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
            let rresp = rresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if props.scan_busy {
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

            if ui
                .add_enabled_ui(!props.picker_open, |ui| {
                    pill_button(
                        ui,
                        s.local_add_folder_btn,
                        props.tracks.is_empty(),
                        props.accent,
                    )
                })
                .inner
                .clicked()
            {
                action.add_folder_dialog = true;
            }

            if !props.tracks.is_empty() {
                if pill_button(ui, s.shuffle_btn, false, props.accent).clicked() {
                    action.play_shuffled = true;
                }
                if pill_button(ui, s.play_btn, true, props.accent).clicked() {
                    action.play_all = true;
                }
            }
        });
    });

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
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);

        // Filter box (when tracks exist)
        if !props.tracks.is_empty() {
            let avail = ui.available_width().max(0.0);
            let filter_w = avail.clamp(avail.min(80.0), 260.0);
            let (fr, fclick) = ui.allocate_exact_size(vec2(filter_w, 32.0), Sense::click());
            let fclick = fclick.on_hover_cursor(CursorIcon::Text);
            let fid = Id::new("motly_local_filter_input");
            let f_focused = ui.ctx().memory(|m| m.has_focus(fid));
            ui.painter().rect_filled(
                fr,
                CornerRadius::same(16),
                glass(if f_focused { 0.11 } else { 0.065 }),
            );
            ui.painter().rect_stroke(
                fr,
                CornerRadius::same(16),
                Stroke::new(
                    1.0_f32,
                    if f_focused {
                        with_alpha(props.accent, 0.65)
                    } else {
                        glass(0.09)
                    },
                ),
                StrokeKind::Inside,
            );
            paint_lucide(
                ui.ctx(),
                ui.painter(),
                LUCIDE_SEARCH,
                pos2(fr.left() + 16.0, fr.center().y),
                14.0,
                if f_focused {
                    ui_text_primary()
                } else {
                    ui_text_secondary()
                },
            );
            let f_inner_left = fr.left() + 32.0;
            let f_inner = Rect::from_min_max(
                pos2(f_inner_left, fr.top() + 4.0),
                pos2((fr.right() - 12.0).max(f_inner_left), fr.bottom() - 4.0),
            );
            let f_edit = ui.put(
                f_inner,
                egui::TextEdit::singleline(props.filter)
                    .id(fid)
                    .frame(false)
                    .font(regular(13.0))
                    .text_color(ui_text_primary())
                    .hint_text(
                        egui::RichText::new(s.local_filter_hint)
                            .font(regular(13.0))
                            .color(ui_text_secondary()),
                    ),
            );
            if fclick.clicked() {
                f_edit.request_focus();
            }
        }

        // Manual folder path fallback input + Add button
        let path_avail = ui.available_width().max(0.0);
        let path_w = path_avail.clamp(path_avail.min(80.0), 260.0);
        let (pr, pclick) = ui.allocate_exact_size(vec2(path_w, 32.0), Sense::click());
        let pclick = pclick.on_hover_cursor(CursorIcon::Text);
        let pid = Id::new("motly_local_path_input");
        let p_focused = ui.ctx().memory(|m| m.has_focus(pid));
        ui.painter().rect_filled(
            pr,
            CornerRadius::same(16),
            glass(if p_focused { 0.11 } else { 0.065 }),
        );
        ui.painter().rect_stroke(
            pr,
            CornerRadius::same(16),
            Stroke::new(
                1.0_f32,
                if p_focused {
                    with_alpha(props.accent, 0.65)
                } else {
                    glass(0.09)
                },
            ),
            StrokeKind::Inside,
        );
        paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_FOLDER,
            pos2(pr.left() + 16.0, pr.center().y),
            13.5,
            if p_focused {
                ui_text_primary()
            } else {
                ui_text_secondary()
            },
        );
        let p_inner_left = pr.left() + 32.0;
        let p_inner = Rect::from_min_max(
            pos2(p_inner_left, pr.top() + 4.0),
            pos2((pr.right() - 12.0).max(p_inner_left), pr.bottom() - 4.0),
        );
        let p_edit = ui.put(
            p_inner,
            egui::TextEdit::singleline(props.path_input)
                .id(pid)
                .frame(false)
                .font(regular(13.0))
                .text_color(ui_text_primary())
                .hint_text(
                    egui::RichText::new(s.local_path_hint)
                        .font(regular(13.0))
                        .color(ui_text_secondary()),
                ),
        );
        if pclick.clicked() {
            p_edit.request_focus();
        }
        let submitted_enter = p_edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let add_clicked = pill_button(ui, s.local_path_add_btn, false, props.accent).clicked();
        if (submitted_enter || add_clicked) && !props.path_input.trim().is_empty() {
            action.add_folder_path = Some(props.path_input.trim().to_string());
        }
    });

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
            action.track.apply(track, props.current_id, r, || {
                let list: Vec<Track> = visible_indices
                    .iter()
                    .filter_map(|&i| props.tracks.get(i).cloned())
                    .collect();
                (display_idx, list)
            });
        }
    }

    action
}
