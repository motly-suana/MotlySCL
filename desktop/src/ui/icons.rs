// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Pure-Rust Lucide SVG path rasterizer (4× supersampled AA textures cached per pixel size,
//! modeled on `ytm-rs`'s `vector.rs`) plus crisp parametric Heart & transport glyphs.

use std::sync::OnceLock;

use egui::{
    pos2, Color32, ColorImage, Id, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
};

// ── Lucide 24×24 SVG paths (ISC license) ──────────────────────────────────────
pub const LUCIDE_SEARCH: &str = "M11 3a8 8 0 1 0 0 16a8 8 0 1 0 0-16zM21 21l-4.35-4.35";
pub const LUCIDE_PLAYLISTS: &str =
    "M21 15V6M18.5 18a2.5 2.5 0 1 0 0-5a2.5 2.5 0 1 0 0 5zM12 12H3M16 6H3M12 18H3";
pub const LUCIDE_QUEUE: &str = "M3 12h12M3 6h18M3 18h8M19 14v8M15 18h8";
pub const LUCIDE_SETTINGS: &str = "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2zM12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z";
pub const LUCIDE_SLIDERS: &str =
    "M21 4h-7M10 4H3M21 12h-9M8 12H3M21 20h-5M12 20H3M14 2v4M8 10v4M16 18v4";
pub const LUCIDE_SHUFFLE: &str = "M2 18h1.4c1.3 0 2.5-.6 3.3-1.7l6.1-8.6c.7-1.1 2-1.7 3.3-1.7H22M18 2l4 4-4 4M2 6h1.9c1.5 0 2.9.9 3.6 2.2M22 18h-5.9c-1.3 0-2.6-.7-3.3-1.8l-.5-.8M18 14l4 4-4 4";
pub const LUCIDE_REPEAT: &str =
    "M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3";
const LUCIDE_REPEAT_1: &str =
    "M17 2l4 4-4 4M3 11v-1a4 4 0 0 1 4-4h14M7 22l-4-4 4-4M21 13v1a4 4 0 0 1-4 4H3M11 10h1v4";
pub const LUCIDE_SKIP_BACK: &str = "M19 20L9 12l10-8v16zM5 19V5";
pub const LUCIDE_SKIP_FORWARD: &str = "M5 4l10 8-10 8V4zM19 5v14";
pub const LUCIDE_VOLUME_HIGH: &str =
    "M11 5L6 9H2v6h4l5 4V5zM15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14";
pub const LUCIDE_VOLUME_LOW: &str = "M11 5L6 9H2v6h4l5 4V5zM15.54 8.46a5 5 0 0 1 0 7.07";
pub const LUCIDE_VOLUME_MUTE: &str = "M11 5L6 9H2v6h4l5 4V5zM22 9l-6 6M16 9l6 6";
pub const LUCIDE_CHEVRON_UP: &str = "M18 15l-6-6-6 6";
pub const LUCIDE_CHEVRON_DOWN: &str = "M6 9l6 6 6-6";
pub const LUCIDE_CHEVRON_LEFT: &str = "M15 18l-6-6 6-6";
pub const LUCIDE_CHEVRON_RIGHT: &str = "M9 18l6-6-6-6";
pub const LUCIDE_ARROW_RIGHT: &str = "M5 12h14M12 5l7 7-7 7";
pub const LUCIDE_PLUS: &str = "M12 5v14M5 12h14";
pub const LUCIDE_X: &str = "M18 6L6 18M6 6l12 12";
pub const LUCIDE_REFRESH: &str = "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5";
pub const LUCIDE_MENU: &str = "M4 6h16M4 12h16M4 18h16";
pub const LUCIDE_USER: &str =
    "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2M12 3a4 4 0 1 0 0 8a4 4 0 1 0 0-8z";
pub const LUCIDE_COPY: &str =
    "M8 8h12v12H8zM4 16H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v1";
pub const LUCIDE_TRASH: &str =
    "M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2";
pub const LUCIDE_SPEAKER: &str = "M4 4h16v16H4zM12 6h.01M12 10a4 4 0 1 0 0 8a4 4 0 1 0 0-8z";
const LUCIDE_MUSIC: &str =
    "M9 18V5l12-2v13M6 21a3 3 0 1 0 0-6a3 3 0 1 0 0 6zM18 19a3 3 0 1 0 0-6a3 3 0 1 0 0 6z";
pub const LUCIDE_CHECK: &str = "M20 6L9 17l-5-5";
pub const LUCIDE_EXTERNAL_LINK: &str =
    "M15 3h6v6M10 14L21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6";
pub const LUCIDE_COMPASS: &str =
    "M12 2a10 10 0 1 0 0 20a10 10 0 1 0 0-20zM16.24 7.76l-2.12 6.36-6.36 2.12 2.12-6.36 6.36-2.12z";
pub const LUCIDE_MIC: &str =
    "M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3zM19 10v2a7 7 0 0 1-14 0v-2M12 19v3M8 22h8";
pub const LUCIDE_PIP: &str =
    "M8 4.5v5H3M3 4.5l5 5M21 10V6a2 2 0 0 0-2-2h-7M3 14v4a2 2 0 0 0 2 2h4M12 13h9v7h-9z";
pub const LUCIDE_CAST: &str =
    "M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6M2 12a9 9 0 0 1 8 8M2 16a5 5 0 0 1 4 4M2 20h.01";
pub const LUCIDE_RSS: &str =
    "M4 11a9 9 0 0 1 9 9M4 4a16 16 0 0 1 16 16M5 19a1 1 0 1 0 0.01 0";
pub const LUCIDE_BOOKMARK: &str = "M19 21l-7-4-7 4V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2v16z";
pub const LUCIDE_EDIT: &str = "M12 20h9M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4z";
pub const LUCIDE_LIST: &str = "M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01";
pub const LUCIDE_LAYOUT_GRID: &str = "M3 3h7v7H3zM14 3h7v7h-7zM14 14h7v7h-7zM3 14h7v7H3z";
pub const LUCIDE_AUDIO_LINES: &str = "M2 10v3M6 6v11M10 3v18M14 8v7M18 5v13M22 10v3";
pub const LUCIDE_REPEAT_2: &str =
    "M2 9l3-3 3 3M5 6v9a3 3 0 0 0 3 3h3M22 15l-3 3-3-3M19 18V9a3 3 0 0 0-3-3h-3";
pub const LUCIDE_MESSAGE_SQUARE: &str =
    "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z";
pub const LUCIDE_BELL: &str =
    "M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10.3 21a1.94 1.94 0 0 0 3.4 0";
pub const LUCIDE_POWER: &str = "M12 2v10M18.36 6.64a9 9 0 1 1-12.73 0";
pub const LUCIDE_FOLDER: &str =
    "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z";

// ── SVG Path Flattening + 4× Supersampled Coverage Rasterizer ─────────────────

struct Tokens<'a> {
    s: &'a [u8],
    i: usize,
}

impl Tokens<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',')
        {
            self.i += 1;
        }
    }

    fn command_or_number(&mut self) -> Option<Option<u8>> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(Some(c))
        } else {
            Some(None)
        }
    }

    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        Some(c == b'1')
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let begin = self.i;
        let (mut dot, mut digits) = (false, false);
        while let Some(&c) = self.s.get(self.i) {
            let at_start = self.i == begin;
            match c {
                b'+' | b'-' if at_start => {}
                b'+' | b'-' if matches!(self.s[self.i - 1], b'e' | b'E') => {}
                b'0'..=b'9' => digits = true,
                b'.' if !dot => dot = true,
                b'e' | b'E' if digits => {}
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[begin..self.i])
            .ok()?
            .parse()
            .ok()
    }
}

#[allow(clippy::too_many_arguments)]
fn flatten_arc(
    out: &mut Vec<[f32; 2]>,
    from: [f32; 2],
    to: [f32; 2],
    rx: f32,
    ry: f32,
    rot: f32,
    large: bool,
    sweep: bool,
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 || from == to {
        out.push(to);
        return;
    }
    let (sin, cos) = rot.to_radians().sin_cos();
    let (dx, dy) = ((from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let k = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if k > 1.0 {
        let s = k.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = (rx * rx * y1 * y1 + ry * ry * x1 * x1).max(1e-9);
    let co = (num / den).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cxp, cyp) = (co * rx * y1 / ry, -co * ry * x1 / rx);
    let (cx, cy) = (
        cos * cxp - sin * cyp + (from[0] + to[0]) / 2.0,
        sin * cxp + cos * cyp + (from[1] + to[1]) / 2.0,
    );
    let a0 = ((y1 - cyp) / ry).atan2((x1 - cxp) / rx);
    let a1 = ((-y1 - cyp) / ry).atan2((-x1 - cxp) / rx);
    let mut delta = a1 - a0;
    if sweep && delta < 0.0 {
        delta += std::f32::consts::TAU;
    } else if !sweep && delta > 0.0 {
        delta -= std::f32::consts::TAU;
    }
    let steps = ((delta.abs() / 0.22).ceil() as usize).clamp(4, 36);
    for i in 1..=steps {
        let a = a0 + delta * i as f32 / steps as f32;
        let (s, c) = a.sin_cos();
        out.push([
            cos * rx * c - sin * ry * s + cx,
            sin * rx * c + cos * ry * s + cy,
        ]);
    }
}

fn flatten_paths(d: &str, close_ends: bool) -> Vec<Vec<[f32; 2]>> {
    let mut tokens = Tokens {
        s: d.as_bytes(),
        i: 0,
    };
    let mut polys: Vec<Vec<[f32; 2]>> = Vec::new();
    let mut cur: Vec<[f32; 2]> = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let mut cmd = b'M';
    let mut last = b' ';

    while let Some(next) = tokens.command_or_number() {
        if let Some(c) = next {
            cmd = c;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'Z' => {
                if next.is_none() {
                    break;
                }
                if !cur.is_empty() {
                    if close_ends {
                        cur.push([sx, sy]);
                    }
                    polys.push(std::mem::take(&mut cur));
                }
                x = sx;
                y = sy;
            }
            b'M' => {
                let (Some(a), Some(b)) = (tokens.number(), tokens.number()) else {
                    break;
                };
                if !cur.is_empty() {
                    polys.push(std::mem::take(&mut cur));
                }
                x = a + ox;
                y = b + oy;
                sx = x;
                sy = y;
                cur.push([x, y]);
                cmd = if rel { b'l' } else { b'L' };
            }
            b'L' => {
                let (Some(a), Some(b)) = (tokens.number(), tokens.number()) else {
                    break;
                };
                x = a + ox;
                y = b + oy;
                cur.push([x, y]);
            }
            b'H' => {
                let Some(a) = tokens.number() else { break };
                x = a + ox;
                cur.push([x, y]);
            }
            b'V' => {
                let Some(a) = tokens.number() else { break };
                y = a + oy;
                cur.push([x, y]);
            }
            b'C' | b'S' => {
                let smooth = cmd.eq_ignore_ascii_case(&b'S');
                let (x1, y1) = if smooth {
                    if matches!(last.to_ascii_uppercase(), b'C' | b'S') {
                        (2.0 * x - cx, 2.0 * y - cy)
                    } else {
                        (x, y)
                    }
                } else {
                    let (Some(a), Some(b)) = (tokens.number(), tokens.number()) else {
                        break;
                    };
                    (a + ox, b + oy)
                };
                let (Some(a), Some(b), Some(e), Some(f)) = (
                    tokens.number(),
                    tokens.number(),
                    tokens.number(),
                    tokens.number(),
                ) else {
                    break;
                };
                let (x2, y2, ex, ey) = (a + ox, b + oy, e + ox, f + oy);
                for k in 1..=12 {
                    let t = k as f32 / 12.0;
                    let u = 1.0 - t;
                    cur.push([
                        u * u * u * x
                            + 3.0 * u * u * t * x1
                            + 3.0 * u * t * t * x2
                            + t * t * t * ex,
                        u * u * u * y
                            + 3.0 * u * u * t * y1
                            + 3.0 * u * t * t * y2
                            + t * t * t * ey,
                    ]);
                }
                cx = x2;
                cy = y2;
                x = ex;
                y = ey;
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(e), Some(f)) = (
                    tokens.number(),
                    tokens.number(),
                    tokens.number(),
                    tokens.flag(),
                    tokens.flag(),
                    tokens.number(),
                    tokens.number(),
                ) else {
                    break;
                };
                let (ex, ey) = (e + ox, f + oy);
                flatten_arc(&mut cur, [x, y], [ex, ey], rx, ry, rot, large, sweep);
                x = ex;
                y = ey;
            }
            _ => break,
        }
        last = cmd;
    }
    if !cur.is_empty() {
        polys.push(cur);
    }
    polys
}

fn stroke_outline(lines: &[Vec<[f32; 2]>], width: f32) -> Vec<Vec<[f32; 2]>> {
    const ROUND: usize = 12;
    let r = width / 2.0;
    let mut out = Vec::new();
    for line in lines {
        for (i, a) in line.iter().enumerate() {
            out.push(
                (0..ROUND)
                    .map(|k| {
                        let (s, c) = (-(k as f32) / ROUND as f32 * std::f32::consts::TAU).sin_cos();
                        [a[0] + c * r, a[1] + s * r]
                    })
                    .collect(),
            );
            let Some(b) = line.get(i + 1) else {
                continue;
            };
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            if len > 0.0 {
                let (nx, ny) = (-dy / len * r, dx / len * r);
                out.push(vec![
                    [a[0] + nx, a[1] + ny],
                    [b[0] + nx, b[1] + ny],
                    [b[0] - nx, b[1] - ny],
                    [a[0] - nx, a[1] - ny],
                ]);
            }
        }
    }
    out
}

fn coverage(polys: &[Vec<[f32; 2]>], w: usize, h: usize) -> Vec<f32> {
    const LINES: usize = 4;
    let mut cover = vec![0.0f32; w * h];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for row in 0..h * LINES {
        let y = (row as f32 + 0.5) / LINES as f32;
        crossings.clear();
        for poly in polys {
            for (i, a) in poly.iter().enumerate() {
                let b = &poly[(i + 1) % poly.len()];
                if (a[1] <= y) != (b[1] <= y) {
                    crossings.push((
                        a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]),
                        if b[1] > a[1] { 1 } else { -1 },
                    ));
                }
            }
        }
        crossings.sort_by(|p, q| p.0.total_cmp(&q.0));
        let line = &mut cover[(row / LINES) * w..(row / LINES + 1) * w];
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            if winding == 0 {
                continue;
            }
            let (from, to) = (pair[0].0.max(0.0), pair[1].0.min(w as f32));
            if to <= from {
                continue;
            }
            for (x, c) in line
                .iter_mut()
                .enumerate()
                .take(to.ceil() as usize)
                .skip(from.floor() as usize)
            {
                let span = (x as f32 + 1.0).min(to) - (x as f32).max(from);
                *c += span.max(0.0) / LINES as f32;
            }
        }
    }
    cover
}

fn rasterize_lucide(d: &str, px: usize, stroke_units: f32) -> ColorImage {
    let scale = px as f32 / 24.0;
    let mut polys = flatten_paths(d, stroke_units > 0.0);
    for pt in polys.iter_mut().flatten() {
        *pt = [pt[0] * scale, pt[1] * scale];
    }
    if stroke_units > 0.0 {
        polys = stroke_outline(&polys, stroke_units * scale);
    }
    let cover = coverage(&polys, px, px);
    let pixels = cover
        .iter()
        .map(|c| Color32::from_white_alpha((c.clamp(0.0, 1.0) * 255.0) as u8))
        .collect();
    ColorImage {
        size: [px, px],
        source_size: Vec2::splat(px as f32),
        pixels,
    }
}

fn record_icon_key(ctx: &egui::Context, key: Id) {
    let reg = Id::new("motly_icon_registry");
    ctx.data_mut(|data| {
        let mut keys = data.get_temp::<Vec<Id>>(reg).unwrap_or_default();
        if !keys.contains(&key) {
            keys.push(key);
            data.insert_temp(reg, keys);
        }
    });
}

fn ensure_icon_cache_dpi(ctx: &egui::Context, ppp: f32) {
    let dpi_key = Id::new("motly_icon_dpi_bucket");
    let bucket = (ppp * 100.0).round() as u32;
    let prev = ctx.data(|data| data.get_temp::<u32>(dpi_key));
    if prev != Some(bucket) {
        if prev.is_some() {
            clear_icon_cache(ctx);
        }
        ctx.data_mut(|data| data.insert_temp(dpi_key, bucket));
    }
}

/// Drops cached rasterized Lucide & heart `TextureHandle`s when hiding to System Tray.
pub fn clear_icon_cache(ctx: &egui::Context) {
    let reg = Id::new("motly_icon_registry");
    let keys: Vec<Id> = ctx.data_mut(|data| {
        let out = data.get_temp::<Vec<Id>>(reg).unwrap_or_default();
        data.remove::<Vec<Id>>(reg);
        data.remove::<u32>(Id::new("motly_icon_dpi_bucket"));
        out
    });
    if !keys.is_empty() {
        ctx.data_mut(|data| {
            for k in keys {
                data.remove::<TextureHandle>(k);
            }
        });
    }
}

/// Computes an icon quad whose rest rect (`scale == 1.0`) snaps 1:1 to physical pixels,
/// and scales symmetrically around that snapped center with zero Frame-1 jump when animated.
fn scaled_icon_rect(center: Pos2, base_px: usize, ppp: f32, scale: f32) -> Rect {
    let safe_ppp = if ppp.is_finite() && ppp > 0.0 {
        ppp
    } else {
        1.0
    };
    let safe_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let rest_side = base_px as f32 / safe_ppp;
    let rest_min = ((center.to_vec2() * safe_ppp - Vec2::splat(base_px as f32 * 0.5)).round()
        / safe_ppp)
        .to_pos2();
    if (safe_scale - 1.0).abs() <= 1e-4 {
        Rect::from_min_size(rest_min, Vec2::splat(rest_side))
    } else {
        let rest_center = rest_min + Vec2::splat(rest_side * 0.5);
        Rect::from_center_size(rest_center, Vec2::splat(rest_side * safe_scale))
    }
}

/// Paints a razor-sharp cached Lucide 24×24 SVG icon centered at `center`.
pub fn paint_lucide(
    ctx: &egui::Context,
    painter: &Painter,
    d: &'static str,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    paint_lucide_scaled(ctx, painter, d, center, size, size, color);
}

/// Renders a cached Lucide SVG texture rasterized once at `base_size` and drawn smoothly at
/// `display_size`, avoiding per-frame texture cache churn and 2 px quantization stepping during
/// hover/press spring animations.
pub fn paint_lucide_scaled(
    ctx: &egui::Context,
    painter: &Painter,
    d: &'static str,
    center: Pos2,
    base_size: f32,
    display_size: f32,
    color: Color32,
) {
    let ppp = ctx.pixels_per_point();
    ensure_icon_cache_dpi(ctx, ppp);
    let safe_base = base_size.max(1.0);
    let px = (((safe_base * ppp) as usize + 1) & !1).clamp(12, 160);
    let key = Id::new(("motly_lucide", d.as_ptr() as usize, px));
    let tex = ctx
        .data(|data| data.get_temp::<TextureHandle>(key))
        .unwrap_or_else(|| {
            let img = rasterize_lucide(d, px, 1.9);
            let t = ctx.load_texture(format!("lucide-{px}"), img, TextureOptions::LINEAR);
            ctx.data_mut(|data| data.insert_temp(key, t.clone()));
            record_icon_key(ctx, key);
            t
        });
    let scale = (display_size / safe_base).clamp(0.1, 4.0);
    let rect = scaled_icon_rect(center, px, ppp, scale);
    painter.image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
}

// ── Smooth Parametric Heart (cached texture, identical quality to ytm-rs) ─────

fn heart_curve() -> &'static [[f32; 2]] {
    static CURVE: OnceLock<Vec<[f32; 2]>> = OnceLock::new();
    CURVE.get_or_init(|| {
        (0..64)
            .map(|i| {
                let t = i as f32 / 64.0 * std::f32::consts::TAU;
                let y = 13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos();
                [16.0 * t.sin().powi(3), -y - 2.5]
            })
            .collect()
    })
}

fn rasterize_heart(px: usize, filled: bool, stroke_px: f32) -> ColorImage {
    let s = px as f32 / 1.25 / 34.0;
    let mut pts: Vec<[f32; 2]> = heart_curve()
        .iter()
        .map(|p| [p[0] * s + px as f32 / 2.0, p[1] * s + px as f32 / 2.0])
        .collect();
    let polys = if filled {
        vec![pts]
    } else {
        pts.push(pts[0]);
        stroke_outline(&[pts], stroke_px)
    };
    let pixels = coverage(&polys, px, px)
        .iter()
        .map(|c| Color32::from_white_alpha((c.clamp(0.0, 1.0) * 255.0) as u8))
        .collect();
    ColorImage {
        size: [px, px],
        source_size: Vec2::splat(px as f32),
        pixels,
    }
}

pub fn paint_heart(
    ctx: &egui::Context,
    painter: &Painter,
    center: Pos2,
    size: f32,
    filled: bool,
    color: Color32,
) {
    paint_heart_scaled(ctx, painter, center, size, size, filled, color);
}

/// Renders a cached heart texture rasterized at `base_size` and drawn at `display_size`,
/// avoiding per-frame texture cache churn during smooth hover/press spring animations.
pub fn paint_heart_scaled(
    ctx: &egui::Context,
    painter: &Painter,
    center: Pos2,
    base_size: f32,
    display_size: f32,
    filled: bool,
    color: Color32,
) {
    let ppp = ctx.pixels_per_point();
    ensure_icon_cache_dpi(ctx, ppp);
    let safe_base = base_size.max(1.0);
    let base_side = safe_base * 1.25;
    let px = (((base_side * ppp) as usize + 1) & !1).clamp(12, 160);
    let key = Id::new(("motly_heart", filled, px, (ppp * 100.0) as u32));
    let tex = ctx
        .data(|data| data.get_temp::<TextureHandle>(key))
        .unwrap_or_else(|| {
            let img = rasterize_heart(px, filled, 1.8 * ppp);
            let t = ctx.load_texture(format!("heart-{filled}-{px}"), img, TextureOptions::LINEAR);
            ctx.data_mut(|data| data.insert_temp(key, t.clone()));
            record_icon_key(ctx, key);
            t
        });
    let scale = (display_size / safe_base).clamp(0.1, 4.0);
    let rect = scaled_icon_rect(center, px, ppp, scale);
    painter.image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        color,
    );
}

// ── Crisp Geometric Transport Glyphs ──────────────────────────────────────────

pub fn paint_play(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let pts = vec![
        pos2(center.x - radius * 0.44, center.y - radius * 0.78),
        pos2(center.x - radius * 0.44, center.y + radius * 0.78),
        pos2(center.x + radius * 0.84, center.y),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Computes mirror-symmetric physical-pixel-aligned Pause bar rects at `scale == 1.0`,
/// then scales smoothly around the snapped pivot when `display_radius != base_radius`.
fn pause_bar_rects(
    center: Pos2,
    base_radius: f32,
    display_radius: f32,
    ppp: f32,
) -> ([Rect; 2], egui::CornerRadius) {
    let safe_ppp = if ppp.is_finite() && ppp > 0.0 {
        ppp
    } else {
        1.0
    };
    let safe_base = base_radius.max(1.0);
    let raw_scale = display_radius / safe_base;
    let scale = if raw_scale.is_finite() && raw_scale > 0.0 {
        raw_scale.clamp(0.1, 4.0)
    } else {
        1.0
    };

    let base_w = (safe_base * 0.44).max(2.6);
    let base_h = safe_base * 1.44;
    let base_inner_half = (safe_base * 0.44 - base_w * 0.5).max(0.5);

    let cx_px = (center.x * safe_ppp).round();
    let cy_px = (center.y * safe_ppp).round();
    let bar_w_px = (base_w * safe_ppp).round().max(1.0);
    let inner_half_px = (base_inner_half * safe_ppp).round().max(1.0);
    let half_h_px = (base_h * 0.5 * safe_ppp).round().max(1.0);

    let pivot = pos2(cx_px / safe_ppp, cy_px / safe_ppp);
    let rest_w = bar_w_px / safe_ppp;
    let w = rest_w * scale;
    let inner = (inner_half_px / safe_ppp) * scale;
    let half_h = (half_h_px / safe_ppp) * scale;

    let left = Rect::from_min_max(
        pos2(pivot.x - inner - w, pivot.y - half_h),
        pos2(pivot.x - inner, pivot.y + half_h),
    );
    let right = Rect::from_min_max(
        pos2(pivot.x + inner, pivot.y - half_h),
        pos2(pivot.x + inner + w, pivot.y + half_h),
    );
    let cr = egui::CornerRadius::same((rest_w * 0.45).round().clamp(1.0, 255.0) as u8);
    ([left, right], cr)
}

pub fn paint_pause(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    paint_pause_scaled(painter, center, radius, radius, color);
}

/// Paints crisp pixel-aligned Pause bars at `base_radius` and scales smoothly around the
/// snapped center when `display_radius != base_radius` without per-pixel rounding jitter.
pub fn paint_pause_scaled(
    painter: &Painter,
    center: Pos2,
    base_radius: f32,
    display_radius: f32,
    color: Color32,
) {
    let ([left, right], cr) = pause_bar_rects(
        center,
        base_radius,
        display_radius,
        painter.pixels_per_point(),
    );
    painter.add(egui::epaint::RectShape::filled(left, cr, color).with_round_to_pixels(false));
    painter.add(egui::epaint::RectShape::filled(right, cr, color).with_round_to_pixels(false));
}

/// Paints the bundled MotlySCL app icon (`APP_ICON_PNG`) into `rect`, caching a DPI-matched
/// Lanczos3-scaled texture in egui's icon cache so hide-to-tray & DPI changes evict it cleanly.
pub fn paint_app_icon(ctx: &egui::Context, painter: &Painter, rect: Rect, alpha: f32) {
    if alpha <= 0.004 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let ppp = ctx.pixels_per_point();
    ensure_icon_cache_dpi(ctx, ppp);
    let px = (((rect.width().max(rect.height()) * ppp).round() as usize + 1) & !1).clamp(16, 256);
    let key = Id::new(("motly_app_icon", px));
    let tex = ctx
        .data(|data| data.get_temp::<TextureHandle>(key))
        .or_else(|| {
            let decoded = image::load_from_memory(crate::APP_ICON_PNG).ok()?;
            let rgba = if decoded.width() == px as u32 && decoded.height() == px as u32 {
                decoded.to_rgba8()
            } else {
                image::imageops::resize(
                    &decoded.to_rgba8(),
                    px as u32,
                    px as u32,
                    image::imageops::FilterType::Lanczos3,
                )
            };
            let img = ColorImage::from_rgba_unmultiplied([px, px], rgba.as_raw());
            let t = ctx.load_texture(format!("motly-app-icon-{px}"), img, TextureOptions::LINEAR);
            ctx.data_mut(|data| data.insert_temp(key, t.clone()));
            record_icon_key(ctx, key);
            Some(t)
        });
    if let Some(tex) = tex {
        let tint = Color32::from_white_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        painter.image(
            tex.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint,
        );
    }
}

/// Paints Repeat-One as a single cached Lucide SVG texture (including the centered `"1"` stroke)
/// so both the loop and numeral scale smoothly together with zero font-atlas lookups or churn.
pub fn paint_repeat_one_scaled(
    ctx: &egui::Context,
    painter: &Painter,
    center: Pos2,
    base_size: f32,
    display_size: f32,
    color: Color32,
) {
    paint_lucide_scaled(
        ctx,
        painter,
        LUCIDE_REPEAT_1,
        center,
        base_size,
        display_size,
        color,
    );
}

fn quantize_placeholder_icon_size(raw: f32) -> f32 {
    if raw < 20.0 {
        16.0
    } else if raw < 28.0 {
        24.0
    } else if raw < 36.0 {
        32.0
    } else if raw < 44.0 {
        40.0
    } else {
        48.0
    }
}

pub fn paint_music_placeholder(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    cr: egui::CornerRadius,
) {
    paint_music_placeholder_styled(ctx, painter, rect, cr, true);
}

/// Paints the music placeholder with subpixel-smooth edges (`with_round_to_pixels(false)`),
/// matching animated hero artwork during hover, breathing, and open/close flight.
pub fn paint_music_placeholder_smooth(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    cr: egui::CornerRadius,
) {
    paint_music_placeholder_styled(ctx, painter, rect, cr, false);
}

fn paint_music_placeholder_styled(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    cr: egui::CornerRadius,
    round_to_pixels: bool,
) {
    painter.add(
        egui::epaint::RectShape::filled(rect, cr, Color32::from_rgb(26, 26, 34))
            .with_round_to_pixels(round_to_pixels),
    );
    painter.add(
        egui::epaint::RectShape::stroke(
            rect,
            cr,
            egui::Stroke::new(0.8_f32, crate::ui::theme::glass(0.09)),
            egui::StrokeKind::Inside,
        )
        .with_round_to_pixels(round_to_pixels),
    );
    let icon_sz = quantize_placeholder_icon_size(rect.width().min(rect.height()) * 0.42);
    paint_lucide(
        ctx,
        painter,
        LUCIDE_MUSIC,
        rect.center(),
        icon_sz,
        crate::ui::theme::TEXT_MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_icon_size_snaps_to_bounded_buckets() {
        assert_eq!(quantize_placeholder_icon_size(14.0), 16.0);
        assert_eq!(quantize_placeholder_icon_size(23.5), 24.0);
        assert_eq!(quantize_placeholder_icon_size(31.2), 32.0);
        assert_eq!(quantize_placeholder_icon_size(41.8), 40.0);
        assert_eq!(quantize_placeholder_icon_size(64.0), 48.0);
    }

    #[test]
    fn settings_icon_is_centered_closed_cogwheel() {
        let polys = flatten_paths(LUCIDE_SETTINGS, true);
        assert_eq!(polys.len(), 2, "expected outer cogwheel + inner ring");
        let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut min_y, mut max_y) = (f32::INFINITY, f32::NEG_INFINITY);
        for poly in &polys {
            assert!(poly.len() > 8);
            for pt in poly {
                min_x = min_x.min(pt[0]);
                max_x = max_x.max(pt[0]);
                min_y = min_y.min(pt[1]);
                max_y = max_y.max(pt[1]);
            }
        }
        assert!(((min_x + max_x) * 0.5 - 12.0).abs() < 0.05);
        assert!(((min_y + max_y) * 0.5 - 12.0).abs() < 0.05);
    }

    #[test]
    fn bell_icon_parses_dome_and_clapper_within_viewbox() {
        let polys = flatten_paths(LUCIDE_BELL, false);
        assert_eq!(polys.len(), 2, "expected bell dome + clapper subpaths");
        for poly in &polys {
            assert!(poly.len() >= 6);
            for pt in poly {
                assert!(
                    (0.0..=24.0).contains(&pt[0]) && (0.0..=24.0).contains(&pt[1]),
                    "bell point out of 24x24 viewBox: {pt:?}"
                );
            }
        }
    }

    #[test]
    fn power_icon_parses_stem_and_ring_within_viewbox() {
        let polys = flatten_paths(LUCIDE_POWER, false);
        assert_eq!(polys.len(), 2, "expected power stem + arc ring subpaths");
        assert!(polys[0].len() >= 2);
        assert!(polys[1].len() >= 8);
        for poly in &polys {
            for pt in poly {
                assert!(
                    (0.0..=24.0).contains(&pt[0]) && (0.0..=24.0).contains(&pt[1]),
                    "power icon point out of 24x24 viewBox: {pt:?}"
                );
            }
        }
    }

    #[test]
    fn icon_cache_evicts_stale_textures_when_monitor_dpi_changes() {
        let ctx = egui::Context::default();
        let key_1x = Id::new(("motly_lucide", LUCIDE_COPY.as_ptr() as usize, 14usize));
        ensure_icon_cache_dpi(&ctx, 1.0);
        let tex = ctx.load_texture(
            "dpi-test",
            ColorImage::new([2, 2], vec![Color32::WHITE; 4]),
            TextureOptions::LINEAR,
        );
        ctx.data_mut(|d| d.insert_temp(key_1x, tex));
        record_icon_key(&ctx, key_1x);
        assert!(ctx.data(|d| d.get_temp::<TextureHandle>(key_1x)).is_some());

        // Same DPI keeps cached icon intact.
        ensure_icon_cache_dpi(&ctx, 1.0);
        assert!(ctx.data(|d| d.get_temp::<TextureHandle>(key_1x)).is_some());

        // Moving to a 150% DPI display evicts stale 100% textures immediately.
        ensure_icon_cache_dpi(&ctx, 1.5);
        assert!(ctx.data(|d| d.get_temp::<TextureHandle>(key_1x)).is_none());
    }

    #[test]
    fn app_icon_decodes_caches_and_evicts_with_icon_cache() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), Vec2::splat(24.0));
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                paint_app_icon(ctx, ui.painter(), rect, 1.0);
            });
        });
        let key = Id::new(("motly_app_icon", 24usize));
        assert!(ctx.data(|d| d.get_temp::<TextureHandle>(key)).is_some());

        clear_icon_cache(&ctx);
        assert!(ctx.data(|d| d.get_temp::<TextureHandle>(key)).is_none());
    }

    #[test]
    fn scaled_icon_rect_is_pixel_exact_at_rest_and_continuous_symmetric_when_scaled() {
        for &ppp in &[1.0_f32, 1.25, 1.5, 2.0] {
            let center = pos2(101.3, 47.7);
            let base_px = 18usize;
            let rest = scaled_icon_rect(center, base_px, ppp, 1.0);
            assert!((rest.min.x * ppp - (rest.min.x * ppp).round()).abs() < 1e-4);
            assert!((rest.min.y * ppp - (rest.min.y * ppp).round()).abs() < 1e-4);
            assert!((rest.width() * ppp - base_px as f32).abs() < 1e-4);

            // Frame 1 tiny increment has zero discontinuity and preserves exact center.
            let near = scaled_icon_rect(center, base_px, ppp, 1.001);
            assert!((near.center().x - rest.center().x).abs() < 1e-5);
            assert!((near.center().y - rest.center().y).abs() < 1e-5);
            assert!((near.width() - rest.width() * 1.001).abs() < 1e-4);

            // Monotonic symmetric expansion across typical spring hover range.
            let mut prev_w = rest.width();
            for step in 1..=14 {
                let sc = 1.0 + step as f32 * 0.005;
                let r = scaled_icon_rect(center, base_px, ppp, sc);
                assert!(r.width() > prev_w);
                assert!((r.center().x - rest.center().x).abs() < 1e-5);
                assert!((r.center().y - rest.center().y).abs() < 1e-5);
                prev_w = r.width();
            }
        }
    }

    #[test]
    fn paint_lucide_and_heart_scaled_reuse_single_cached_texture_across_spring_range() {
        let ctx = egui::Context::default();
        let center = pos2(40.0, 40.0);
        let scales = [0.90_f32, 0.95, 1.0, 1.02, 1.05, 1.07, 1.09];
        for &sc in &scales {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    paint_lucide_scaled(
                        ctx,
                        ui.painter(),
                        LUCIDE_SKIP_FORWARD,
                        center,
                        16.5,
                        16.5 * sc,
                        Color32::WHITE,
                    );
                    paint_heart_scaled(
                        ctx,
                        ui.painter(),
                        center,
                        15.0,
                        15.0 * sc,
                        true,
                        Color32::WHITE,
                    );
                });
            });
        }
        let keys = ctx
            .data(|d| d.get_temp::<Vec<Id>>(Id::new("motly_icon_registry")))
            .unwrap_or_default();
        assert_eq!(
            keys.len(),
            2,
            "expected exactly 1 Lucide + 1 Heart cached texture across all spring scales, got {}",
            keys.len()
        );
        clear_icon_cache(&ctx);
    }

    #[test]
    fn repeat_one_icon_parses_loop_and_numeral_within_viewbox() {
        let polys = flatten_paths(LUCIDE_REPEAT_1, false);
        assert_eq!(polys.len(), 5, "expected 4 repeat loop subpaths + numeral 1");
        for poly in &polys {
            assert!(poly.len() >= 2);
            for pt in poly {
                assert!(
                    (0.0..=24.0).contains(&pt[0]) && (0.0..=24.0).contains(&pt[1]),
                    "repeat-1 point out of 24x24 viewBox: {pt:?}"
                );
            }
        }
    }

    #[test]
    fn pause_bar_rects_align_to_physical_pixels_at_rest_and_scale_smoothly() {
        for &ppp in &[1.0_f32, 1.25, 1.5, 2.0] {
            for &base_r in &[6.8_f32, 8.0, 12.5] {
                let center = pos2(63.4, 29.6);
                let ([l0, r0], cr0) = pause_bar_rects(center, base_r, base_r, ppp);

                // Every edge at rest lies cleanly on a physical pixel boundary.
                for edge in [
                    l0.min.x, l0.max.x, l0.min.y, l0.max.y, r0.min.x, r0.max.x, r0.min.y, r0.max.y,
                ] {
                    let px = edge * ppp;
                    assert!(
                        (px - px.round()).abs() < 1e-4,
                        "rest pause edge {edge} not pixel-aligned at ppp={ppp}"
                    );
                }
                // Equal bar widths and exact mirror symmetry around snapped center.
                assert!((l0.width() - r0.width()).abs() < 1e-5);
                let pivot_x = (l0.min.x + r0.max.x) * 0.5;
                assert!(((l0.max.x + r0.min.x) * 0.5 - pivot_x).abs() < 1e-5);

                // Smooth monotonic subpixel expansion with constant corner radius across spring.
                let mut prev_w = l0.width();
                for step in 1..=10 {
                    let sc = 1.0 + step as f32 * 0.008;
                    let ([ls, rs], crs) = pause_bar_rects(center, base_r, base_r * sc, ppp);
                    assert_eq!(crs, cr0);
                    assert!(ls.width() > prev_w);
                    assert!((ls.width() - rs.width()).abs() < 1e-5);
                    assert!(((ls.min.x + rs.max.x) * 0.5 - pivot_x).abs() < 1e-5);
                    prev_w = ls.width();
                }
            }
        }
    }
}
