//! Compact floating always-on-top Miniplayer (`Ctrl+M` or player bar toggle).

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, Sense, Vec2,
    ViewportCommand,
};

use crate::artwork::ArtworkCache;
use crate::audio::PlaybackSnapshot;
use crate::i18n::Language;
use crate::models::Track;
use crate::ui::icons::{
    paint_heart, paint_lucide, paint_pause, paint_play, LUCIDE_CHEVRON_UP, LUCIDE_SKIP_BACK,
    LUCIDE_SKIP_FORWARD, LUCIDE_X,
};
use crate::ui::theme::{
    anim_bool, format_duration_secs, glass, lerp_color, regular, semibold, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{paint_artwork_active, paint_liquid_glass_panel, text_elided};

pub struct MiniplayerProps<'a> {
    pub artwork: &'a mut ArtworkCache,
    pub current_track: Option<&'a Track>,
    pub snap: &'a PlaybackSnapshot,
    pub accent: Color32,
    pub dominant_tint: Color32,
    pub lang: Language,
}

#[derive(Default)]
pub struct MiniplayerAction {
    pub toggle_play: bool,
    pub next: bool,
    pub prev: bool,
    pub seek_secs: Option<f64>,
    pub toggle_like: Option<(u64, bool)>,
    pub exit_miniplayer: bool,
}

pub fn render_miniplayer(ctx: &egui::Context, props: MiniplayerProps<'_>) -> MiniplayerAction {
    let mut action = MiniplayerAction::default();
    let frame = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin::same(6));

    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let card = ui.max_rect();
        paint_liquid_glass_panel(ui.painter(), card, 18, 220, props.dominant_tint, false);

        // Make the background of the miniplayer draggable so user can place it anywhere on screen
        let drag_resp = ui.interact(card, Id::new("motly_mini_drag"), Sense::click_and_drag());
        if drag_resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        let inner = card.shrink2(vec2(12.0, 10.0));
        let art_size = 64.0;
        let art_rect = Rect::from_min_size(inner.min, Vec2::splat(art_size));

        if let Some(track) = props.current_track {
            paint_artwork_active(
                ui,
                props.artwork,
                track
                    .artwork_url
                    .as_deref()
                    .or(track.artist_avatar_url.as_deref()),
                art_rect,
                12.0,
            );
        } else {
            ui.painter()
                .rect_filled(art_rect, CornerRadius::same(12), glass(0.08));
        }

        // Top-right Expand & Close buttons
        let close_r = Rect::from_min_size(pos2(inner.right() - 24.0, inner.top()), Vec2::splat(24.0));
        let close_resp = ui
            .interact(close_r, Id::new("motly_mini_close"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(match props.lang {
                Language::Vietnamese => "Đóng / Ẩn",
                Language::German => "Schließen",
                Language::Russian => "Закрыть",
                Language::Spanish => "Cerrar",
                Language::ChineseSimplified => "关闭",
                Language::English => "Close",
            });
        if close_resp.hovered() {
            ui.painter()
                .circle_filled(close_r.center(), 11.0, Color32::from_rgb(0xE8, 0x11, 0x23));
        }
        paint_lucide(
            ctx,
            ui.painter(),
            LUCIDE_X,
            close_r.center(),
            12.0,
            if close_resp.hovered() { Color32::WHITE } else { TEXT_SECONDARY },
        );
        if close_resp.clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        let expand_r = Rect::from_min_size(pos2(close_r.left() - 28.0, inner.top()), Vec2::splat(24.0));
        let expand_tip = crate::i18n::keys(match props.lang {
            Language::Vietnamese => "Mở rộng cửa sổ đầy đủ (Ctrl+M)",
            Language::German => "Vollbildfenster öffnen (Ctrl+M)",
            Language::Russian => "Развернуть окно (Ctrl+M)",
            Language::Spanish => "Expandir ventana completa (Ctrl+M)",
            Language::ChineseSimplified => "展开完整窗口 (Ctrl+M)",
            Language::English => "Expand to full window (Ctrl+M)",
        });
        let expand_resp = ui
            .interact(expand_r, Id::new("motly_mini_expand"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(&expand_tip);
        if expand_resp.hovered() {
            ui.painter().circle_filled(expand_r.center(), 11.0, glass(0.14));
        }
        paint_lucide(
            ctx,
            ui.painter(),
            LUCIDE_CHEVRON_UP,
            expand_r.center(),
            14.0,
            if expand_resp.hovered() { Color32::WHITE } else { TEXT_SECONDARY },
        );
        if expand_resp.clicked() {
            action.exit_miniplayer = true;
        }

        // Track title & artist
        let text_left = art_rect.right() + 12.0;
        let text_w = (expand_r.left() - text_left - 6.0).max(60.0);
        if let Some(track) = props.current_track {
            text_elided(
                ui,
                pos2(text_left, inner.top() + 4.0),
                &track.title,
                semibold(13.5),
                TEXT_PRIMARY,
                text_w,
            );
            text_elided(
                ui,
                pos2(text_left, inner.top() + 22.0),
                &track.artist,
                regular(11.5),
                TEXT_SECONDARY,
                text_w,
            );
        } else {
            text_elided(
                ui,
                pos2(text_left, inner.top() + 14.0),
                "MotlySCL Mini",
                semibold(13.5),
                TEXT_MUTED,
                text_w,
            );
        }

        // Transport controls row (Prev, Play/Pause, Next, Like)
        let ctrl_y = inner.top() + 52.0;
        let play_c = pos2(text_left + 44.0, ctrl_y);
        let prev_c = pos2(text_left + 12.0, ctrl_y);
        let next_c = pos2(text_left + 76.0, ctrl_y);

        // Prev
        let prev_resp = ui
            .interact(Rect::from_center_size(prev_c, Vec2::splat(26.0)), Id::new("mini_prev"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        paint_lucide(
            ctx,
            ui.painter(),
            LUCIDE_SKIP_BACK,
            prev_c,
            15.0,
            if prev_resp.hovered() { Color32::WHITE } else { TEXT_SECONDARY },
        );
        if prev_resp.clicked() {
            action.prev = true;
        }

        // Play / Pause circle
        let play_resp = ui
            .interact(Rect::from_center_size(play_c, Vec2::splat(30.0)), Id::new("mini_play"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let ph = anim_bool(ctx, play_resp.id.with("h"), play_resp.hovered(), 0.12);
        ui.painter()
            .circle_filled(play_c, 14.0 + 1.0 * ph, lerp_color(props.accent, Color32::WHITE, 0.15 * ph));
        if props.snap.is_playing {
            paint_pause(ui.painter(), play_c, 12.0, Color32::BLACK);
        } else {
            paint_play(ui.painter(), play_c + vec2(1.0, 0.0), 12.0, Color32::BLACK);
        }
        if play_resp.clicked() {
            action.toggle_play = true;
        }

        // Next
        let next_resp = ui
            .interact(Rect::from_center_size(next_c, Vec2::splat(26.0)), Id::new("mini_next"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        paint_lucide(
            ctx,
            ui.painter(),
            LUCIDE_SKIP_FORWARD,
            next_c,
            15.0,
            if next_resp.hovered() { Color32::WHITE } else { TEXT_SECONDARY },
        );
        if next_resp.clicked() {
            action.next = true;
        }

        // Like heart
        if let Some(track) = props.current_track {
            let heart_c = pos2(inner.right() - 16.0, ctrl_y);
            let hresp = ui
                .interact(Rect::from_center_size(heart_c, Vec2::splat(26.0)), Id::new("mini_like"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            paint_heart(
                ctx,
                ui.painter(),
                heart_c,
                14.5,
                track.liked,
                if track.liked { props.accent } else { TEXT_SECONDARY },
            );
            if hresp.clicked() {
                action.toggle_like = Some((track.id, !track.liked));
            }
        }

        // Bottom interactive progress bar + time
        let dur = props.snap.duration_secs.max(0.0);
        let pos = props.snap.position_secs.clamp(0.0, dur.max(1.0));
        let bar_y = inner.bottom() - 12.0;
        let bar_rect = Rect::from_min_max(
            pos2(inner.left(), bar_y - 6.0),
            pos2(inner.right() - 78.0, bar_y + 6.0),
        );
        let seek_resp = ui
            .interact(bar_rect, Id::new("mini_seek"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let track_r = Rect::from_center_size(bar_rect.center(), vec2(bar_rect.width(), 4.0));
        ui.painter()
            .rect_filled(track_r, CornerRadius::same(2), glass(0.14));
        if dur > 0.1 {
            let frac = (pos / dur).clamp(0.0, 1.0) as f32;
            let fill = Rect::from_min_size(track_r.min, vec2(track_r.width() * frac, 4.0));
            ui.painter()
                .rect_filled(fill, CornerRadius::same(2), props.accent);
            if let Some(pt) = seek_resp.interact_pointer_pos() {
                if seek_resp.clicked() || seek_resp.drag_stopped() {
                    let nf = ((pt.x - track_r.left()) / track_r.width().max(1.0)).clamp(0.0, 1.0);
                    action.seek_secs = Some(f64::from(nf) * dur);
                }
            }
            ui.painter().text(
                pos2(inner.right(), bar_y),
                Align2::RIGHT_CENTER,
                format!("{} / {}", format_duration_secs(pos), format_duration_secs(dur)),
                regular(10.5),
                TEXT_MUTED,
            );
        }
    });

    action
}
