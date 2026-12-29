// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Opt-in Linux CPU software rendering backend (`softbuffer` + `egui_software_backend`).
//!
//! Skips `glutin` / OpenGL / EGL entirely so Mesa and GL driver libraries are never mapped
//! into memory (~25 MB PSS open window). Rasterizes directly into `softbuffer`'s shared
//! memory pixel slice (`with_caching(false)`) for zero extra canvas allocation, drops the
//! `softbuffer::Surface` on sleep to free MIT-SHM / `wl_shm` buffers back to ~2–8 MB in Tray,
//! and safely guards `0×0` dimensions across tiling WMs and minimize transitions.

use std::num::NonZeroU32;
use std::sync::Arc;

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use raw_window_handle::HasWindowHandle as _;
use winit::dpi::PhysicalSize;
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::window::Window;

use crate::platform::render::{build_window_attributes, PaintOutcome};
use crate::platform::runner::NativeWindowConfig;

/// Dark obsidian clear color matching OpenGL `[0.03, 0.03, 0.05, 1.0]` (`0x00RRGGBB`).
const DEFAULT_CLEAR_RGBX: u32 = 0x0008_080D;

/// Converts linear/normalized RGBA `[0.0..1.0]` clear color to `softbuffer`'s `0x00RRGGBB` layout.
pub(crate) fn float_rgba_to_softbuffer_u32(color: [f32; 4]) -> u32 {
    let r = (color[0].clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (color[1].clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (color[2].clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

/// Swizzles `softbuffer`'s `0x00RRGGBB` pixel buffer into an opaque RGBA8 [`egui::ColorImage`]
/// for `demo-capture` and `ActionRequested::Screenshot`.
pub(crate) fn softbuffer_u32_to_color_image(
    pixels: &[u32],
    width: usize,
    height: usize,
) -> egui::ColorImage {
    let expected = width.saturating_mul(height);
    let mut out = Vec::with_capacity(expected);
    for &px in pixels.iter().take(expected) {
        let r = ((px >> 16) & 0xFF) as u8;
        let g = ((px >> 8) & 0xFF) as u8;
        let b = (px & 0xFF) as u8;
        out.push(egui::Color32::from_rgb(r, g, b));
    }
    out.resize(expected, egui::Color32::BLACK);
    egui::ColorImage::new([width, height], out)
}

fn new_software_renderer() -> EguiSoftwareRender {
    // On little-endian Linux (`x86_64`/`aarch64`), `softbuffer`'s `0x00RRGGBB` `u32` has
    // in-memory byte order `[B, G, R, 0]` (`ColorFieldOrder::Bgra`), enabling zero-copy
    // rendering directly into the SHM buffer with zero intermediate framebuffer allocation.
    // Caching is deliberately disabled so the backend does not allocate a separate full-size
    // tiled canvas (~15+ MB PSS); CPU efficiency instead comes from software frame pacing and
    // reduced per-frame overdraw in `ui/`.
    EguiSoftwareRender::new(ColorFieldOrder::Bgra)
        .with_allow_raster_opt(true)
        .with_convert_tris_to_rects(true)
        .with_caching(false)
}

pub(crate) struct SoftwareBackend {
    // `surface` holds a clone of `Arc<Window>` and MUST drop before the final `Window` drop.
    // Declaring `surface` first ensures `softbuffer` detaches SHM/wl_buffer cleanly first.
    surface: Option<softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>>,
    context: softbuffer::Context<OwnedDisplayHandle>,
    renderer: EguiSoftwareRender,
    surface_size: (u32, u32),
}

impl SoftwareBackend {
    pub(crate) fn create_initial(
        event_loop: &ActiveEventLoop,
        cfg: &NativeWindowConfig,
        icon_rgba: Option<(Vec<u8>, u32, u32)>,
    ) -> Result<
        (
            softbuffer::Context<OwnedDisplayHandle>,
            Arc<Window>,
            Self,
            bool,
        ),
        String,
    > {
        let context = softbuffer::Context::new(event_loop.owned_display_handle())
            .map_err(|e| format!("softbuffer::Context::new failed: {e}"))?;
        let attrs = build_window_attributes(cfg, icon_rgba, false, None);
        let window = event_loop
            .create_window(attrs)
            .map_err(|e| format!("winit create_window failed: {e}"))?;
        let is_wayland = window
            .window_handle()
            .map(|wh| matches!(wh.as_raw(), raw_window_handle::RawWindowHandle::Wayland(_)))
            .unwrap_or(false);
        let window = Arc::new(window);
        let backend = Self::from_window_and_context(&context, &window)?;
        Ok((context, window, backend, is_wayland))
    }

    pub(crate) fn recreate(
        event_loop: &ActiveEventLoop,
        context: &softbuffer::Context<OwnedDisplayHandle>,
        cfg: &NativeWindowConfig,
        always_on_top: bool,
        activation_token: Option<String>,
    ) -> Result<(Arc<Window>, Self), String> {
        let attrs = build_window_attributes(cfg, None, always_on_top, activation_token);
        let window = event_loop
            .create_window(attrs)
            .map_err(|e| format!("winit create_window failed: {e}"))?;
        let window = Arc::new(window);
        let backend = Self::from_window_and_context(context, &window)?;
        Ok((window, backend))
    }

    fn from_window_and_context(
        context: &softbuffer::Context<OwnedDisplayHandle>,
        window: &Arc<Window>,
    ) -> Result<Self, String> {
        let surface = softbuffer::Surface::new(context, Arc::clone(window))
            .map_err(|e| format!("softbuffer::Surface::new failed: {e}"))?;
        let mut backend = Self {
            surface: Some(surface),
            context: context.clone(),
            renderer: new_software_renderer(),
            surface_size: (0, 0),
        };
        backend.ensure_surface_size(window, window.inner_size());
        Ok(backend)
    }

    pub(crate) fn ensure_ready(&mut self, window: &Arc<Window>) -> bool {
        if self.surface.is_none() {
            match softbuffer::Surface::new(&self.context, Arc::clone(window)) {
                Ok(surface) => {
                    self.surface = Some(surface);
                    self.surface_size = (0, 0);
                }
                Err(err) => {
                    eprintln!("[sw] Failed to recreate softbuffer surface: {err}");
                    return false;
                }
            }
        }
        true
    }

    fn invalidate_surface(&mut self) {
        self.surface = None;
        self.surface_size = (0, 0);
    }

    pub(crate) fn resize(&mut self, window: &Arc<Window>, physical_size: PhysicalSize<u32>) {
        // Safely guard 0×0 sizes emitted by tiling WMs or minimize transitions.
        let (Some(w), Some(h)) = (
            NonZeroU32::new(physical_size.width),
            NonZeroU32::new(physical_size.height),
        ) else {
            return;
        };
        if self.surface.is_some() && self.surface_size == (w.get(), h.get()) {
            return;
        }
        if !self.ensure_ready(window) {
            return;
        }
        let resize_res = self.surface.as_mut().map(|surface| surface.resize(w, h));
        match resize_res {
            Some(Ok(())) => {
                self.surface_size = (w.get(), h.get());
            }
            Some(Err(err)) => {
                eprintln!("[sw] softbuffer resize({w}x{h}) failed: {err}");
                self.invalidate_surface();
            }
            None => {}
        }
    }

    pub(crate) fn ensure_surface_size(
        &mut self,
        window: &Arc<Window>,
        physical_size: PhysicalSize<u32>,
    ) {
        if physical_size.width == 0 || physical_size.height == 0 {
            return;
        }
        if !self.ensure_ready(window) {
            return;
        }
        if self.surface_size != (physical_size.width, physical_size.height) {
            self.resize(window, physical_size);
        }
    }

    /// Applies `TexturesDelta` directly into `EguiSoftwareRender` without touching any
    /// `softbuffer` surface (used on occluded non-paint frames and pre-sleep texture cleanup).
    pub(crate) fn apply_textures_delta(&mut self, delta: &egui::TexturesDelta) {
        if delta.is_empty() {
            return;
        }
        let mut scratch = [[0u8; 4]; 1];
        let mut buf_ref = BufferMutRef::new(&mut scratch, 1, 1);
        self.renderer.render(&mut buf_ref, &[], delta, 1.0);
    }

    pub(crate) fn free_textures(&mut self, ids: &[egui::TextureId]) {
        if ids.is_empty() {
            return;
        }
        let delta = egui::TexturesDelta {
            set: Vec::new(),
            free: ids.to_vec(),
        };
        self.apply_textures_delta(&delta);
    }

    pub(crate) fn clear_and_present(
        &mut self,
        window: &Arc<Window>,
        dims: [u32; 2],
        color: [f32; 4],
    ) {
        let (Some(w), Some(h)) = (NonZeroU32::new(dims[0]), NonZeroU32::new(dims[1])) else {
            return;
        };
        self.ensure_surface_size(window, PhysicalSize::new(w.get(), h.get()));
        if self.surface_size != (w.get(), h.get()) {
            return;
        }
        let fill = float_rgba_to_softbuffer_u32(color);
        let clear_err = match self.surface.as_mut() {
            Some(surface) => match surface.buffer_mut() {
                Ok(mut buffer) => {
                    buffer.fill(fill);
                    buffer
                        .present()
                        .err()
                        .map(|err| format!("[sw] initial clear present failed: {err}"))
                }
                Err(err) => Some(format!("[sw] initial clear buffer_mut failed: {err}")),
            },
            None => return,
        };
        if let Some(msg) = clear_err {
            eprintln!("{msg}");
            self.invalidate_surface();
        }
    }

    pub(crate) fn paint_and_present(
        &mut self,
        window: &Arc<Window>,
        phys_size: PhysicalSize<u32>,
        pixels_per_point: f32,
        clipped: &[egui::ClippedPrimitive],
        textures_delta: &egui::TexturesDelta,
        capture_rgba: bool,
    ) -> PaintOutcome {
        let empty = PaintOutcome {
            presented: false,
            gpu_released: false,
            gpu_idle_release_at: None,
            last_glass_frame_id: 0,
            last_ambient_frame_id: 0,
            captured_rgba: None,
        };

        let (Some(w), Some(h)) = (
            NonZeroU32::new(phys_size.width),
            NonZeroU32::new(phys_size.height),
        ) else {
            // Still apply texture deltas on transient 0×0 frames so atlas/textures never desync.
            self.apply_textures_delta(textures_delta);
            return empty;
        };

        self.ensure_surface_size(window, phys_size);
        if self.surface_size != (w.get(), h.get()) {
            self.apply_textures_delta(textures_delta);
            return empty;
        }
        let width = w.get() as usize;
        let height = h.get() as usize;
        let Some(pixel_count) = width.checked_mul(height) else {
            self.apply_textures_delta(textures_delta);
            return empty;
        };

        let (rendered, presented, captured_rgba, invalidate) = match self.surface.as_mut() {
            Some(surface) => match surface.buffer_mut() {
                Ok(mut buffer) => {
                    if buffer.len() < pixel_count {
                        eprintln!(
                            "[sw] softbuffer buffer length mismatch: {} < {pixel_count}",
                            buffer.len()
                        );
                        (false, false, None, true)
                    } else {
                        let pixels = &mut buffer[..pixel_count];
                        pixels.fill(DEFAULT_CLEAR_RGBX);

                        #[cfg(target_endian = "little")]
                        {
                            let bytes_mut: &mut [[u8; 4]] = bytemuck::cast_slice_mut(pixels);
                            let mut buf_ref = BufferMutRef::new(bytes_mut, width, height);
                            self.renderer.render(
                                &mut buf_ref,
                                clipped,
                                textures_delta,
                                pixels_per_point,
                            );
                        }
                        #[cfg(target_endian = "big")]
                        {
                            let clear_bgra = [
                                (DEFAULT_CLEAR_RGBX & 0xFF) as u8,
                                ((DEFAULT_CLEAR_RGBX >> 8) & 0xFF) as u8,
                                ((DEFAULT_CLEAR_RGBX >> 16) & 0xFF) as u8,
                                0,
                            ];
                            let mut staging = vec![clear_bgra; pixel_count];
                            let mut buf_ref = BufferMutRef::new(&mut staging, width, height);
                            self.renderer.render(
                                &mut buf_ref,
                                clipped,
                                textures_delta,
                                pixels_per_point,
                            );
                            for (dst, src) in pixels.iter_mut().zip(staging.iter()) {
                                *dst = ((src[2] as u32) << 16)
                                    | ((src[1] as u32) << 8)
                                    | (src[0] as u32);
                            }
                        }

                        let captured_rgba = capture_rgba
                            .then(|| softbuffer_u32_to_color_image(pixels, width, height));

                        match buffer.present() {
                            Ok(()) => (true, true, captured_rgba, false),
                            Err(err) => {
                                eprintln!("[sw] softbuffer present failed: {err}");
                                (true, false, captured_rgba, true)
                            }
                        }
                    }
                }
                Err(err) => {
                    eprintln!("[sw] softbuffer buffer_mut failed: {err}");
                    (false, false, None, true)
                }
            },
            None => (false, false, None, false),
        };

        if invalidate {
            self.invalidate_surface();
        }
        if !rendered {
            self.apply_textures_delta(textures_delta);
            return empty;
        }

        PaintOutcome {
            presented,
            captured_rgba,
            ..empty
        }
    }

    pub(crate) fn read_screen_rgba(&mut self, dims: [u32; 2]) -> Option<egui::ColorImage> {
        if dims[0] == 0 || dims[1] == 0 || self.surface_size != (dims[0], dims[1]) {
            return None;
        }
        let surface = self.surface.as_mut()?;
        let fetched = surface.fetch().ok()?;
        let w = dims[0] as usize;
        let h = dims[1] as usize;
        if fetched.len() < w.saturating_mul(h) {
            return None;
        }
        Some(softbuffer_u32_to_color_image(&fetched, w, h))
    }

    /// Releases evicted textures from `EguiSoftwareRender` and drops `softbuffer::Surface`
    /// so X11 MIT-SHM / Wayland `wl_shm` pixel pools (~7–16 MB) are unmapped immediately
    /// while sleeping in System Tray or Taskbar Minimize.
    pub(crate) fn suspend_for_sleep(
        &mut self,
        pending_delta: &mut egui::TexturesDelta,
        flush_delta: egui::TexturesDelta,
        delta: egui::TexturesDelta,
    ) {
        if !pending_delta.is_empty() {
            let pending = std::mem::take(pending_delta);
            self.apply_textures_delta(&pending);
        }
        self.apply_textures_delta(&flush_delta);
        self.apply_textures_delta(&delta);
        self.surface = None;
        self.surface_size = (0, 0);
    }

    pub(crate) fn destroy(&mut self) {
        self.surface = None;
        self.surface_size = (0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_rgba_to_softbuffer_u32_clamps_and_packs_rgbx() {
        assert_eq!(float_rgba_to_softbuffer_u32([0.0, 0.0, 0.0, 1.0]), 0);
        assert_eq!(
            float_rgba_to_softbuffer_u32([1.0, 0.5, 0.0, 0.2]),
            0x00FF_8000
        );
        assert_eq!(
            float_rgba_to_softbuffer_u32([1.5, -0.5, 1.0, 1.0]),
            0x00FF_00FF
        );
    }

    #[test]
    fn softbuffer_u32_to_color_image_swizzles_rgbx_to_opaque_rgba8() {
        let pixels = [0x0012_3456, 0xFFAB_CDEF];
        let img = softbuffer_u32_to_color_image(&pixels, 2, 1);
        assert_eq!(img.size, [2, 1]);
        assert_eq!(img.pixels[0], egui::Color32::from_rgb(0x12, 0x34, 0x56));
        assert_eq!(img.pixels[1], egui::Color32::from_rgb(0xAB, 0xCD, 0xEF));
    }

    #[test]
    fn softbuffer_u32_to_color_image_pads_short_buffer_safely() {
        let img = softbuffer_u32_to_color_image(&[0x00FF_0000], 2, 2);
        assert_eq!(img.size, [2, 2]);
        assert_eq!(img.pixels.len(), 4);
        assert_eq!(img.pixels[0], egui::Color32::from_rgb(0xFF, 0x00, 0x00));
        assert_eq!(img.pixels[3], egui::Color32::BLACK);
    }
}
