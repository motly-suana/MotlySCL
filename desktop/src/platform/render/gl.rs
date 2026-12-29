// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Native OpenGL rendering backend (`glutin` + `glow` + `egui_glow`).
//!
//! Extracted from `platform/runner.rs` so OpenGL lifecycle, FBO/shader reclamation,
//! and OS-specific swapchain sleep behavior stay cleanly isolated from the event loop.

use std::ffi::CString;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glow::HasContext as _;
use glutin::config::{ConfigTemplateBuilder, GlConfig as _};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext as _, PossiblyCurrentContext,
    PossiblyCurrentGlContext as _,
};
use glutin::display::{GetGlDisplay as _, GlDisplay as _};
use glutin::surface::{GlSurface as _, Surface, SurfaceAttributesBuilder, WindowSurface};
use glutin_winit::{ApiPreference, DisplayBuilder};
use raw_window_handle::HasWindowHandle as _;
use winit::dpi::PhysicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::platform::render::{build_window_attributes, cap_ui_texture_side, PaintOutcome};
use crate::platform::runner::NativeWindowConfig;
use crate::platform::wayland_lifecycle::{
    merge_textures_delta, preferred_swap_interval, should_shrink_and_detach_gl_on_sleep,
};
#[cfg(target_os = "windows")]
use crate::platform::win_frameless;

// Drop order matters: `painter` MUST be destroyed before `gl_state` releases the context.
pub(crate) struct GlBackend {
    painter: egui_glow::Painter,
    gl_state: GlState,
}

struct GlState {
    gl_context: Option<PossiblyCurrentContext>,
    gl_surface: Surface<WindowSurface>,
    surface_size: (u32, u32),
    context_current: bool,
    is_wayland: bool,
    gl: Arc<glow::Context>,
}

impl GlState {
    fn from_window_and_config(
        window: &Window,
        gl_config: &glutin::config::Config,
    ) -> Result<Self, String> {
        let raw_wh = window
            .window_handle()
            .map_err(|e| format!("window_handle failed: {e}"))?
            .as_raw();
        let is_wayland = matches!(raw_wh, raw_window_handle::RawWindowHandle::Wayland(_));

        let primary_ctx = ContextAttributesBuilder::new().build(Some(raw_wh));
        let fallback_ctx = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(None))
            .build(Some(raw_wh));

        let gl_display = gl_config.display();
        let not_current = unsafe {
            gl_display
                .create_context(gl_config, &primary_ctx)
                .or_else(|_| gl_display.create_context(gl_config, &fallback_ctx))
                .map_err(|e| format!("GL create_context failed: {e}"))?
        };

        let (w_px, h_px): (u32, u32) = window.inner_size().into();
        let surf_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(
            raw_wh,
            NonZeroU32::new(w_px.max(1)).unwrap(),
            NonZeroU32::new(h_px.max(1)).unwrap(),
        );
        let gl_surface = unsafe {
            gl_display
                .create_window_surface(gl_config, &surf_attrs)
                .map_err(|e| format!("create_window_surface failed: {e}"))?
        };
        let gl_context = not_current
            .make_current(&gl_surface)
            .map_err(|e| format!("make_current failed: {e}"))?;

        let gl = unsafe {
            Arc::new(glow::Context::from_loader_function(|s| {
                let cstr = CString::new(s).expect("valid C proc name");
                gl_display.get_proc_address(&cstr)
            }))
        };

        let state = Self {
            gl_context: Some(gl_context),
            gl_surface,
            surface_size: (w_px.max(1), h_px.max(1)),
            context_current: true,
            is_wayland,
            gl,
        };
        state.apply_swap_interval();
        Ok(state)
    }

    fn apply_swap_interval(&self) {
        if let Some(ref ctx) = self.gl_context {
            let interval = preferred_swap_interval(self.is_wayland);
            if let Err(err) = self.gl_surface.set_swap_interval(ctx, interval) {
                eprintln!("[gl] set_swap_interval({interval:?}) failed: {err}");
            }
        }
    }

    fn ensure_current(&mut self) -> bool {
        if self.context_current {
            return true;
        }
        if let Some(ref ctx) = self.gl_context {
            match ctx.make_current(&self.gl_surface) {
                Ok(()) => {
                    self.context_current = true;
                    self.apply_swap_interval();
                    unsafe {
                        self.gl.viewport(
                            0,
                            0,
                            self.surface_size.0 as i32,
                            self.surface_size.1 as i32,
                        );
                    }
                    return true;
                }
                Err(err) => {
                    eprintln!("[gl] Failed to make OpenGL context current: {err}");
                    return false;
                }
            }
        }
        false
    }

    fn resize(&mut self, physical_size: PhysicalSize<u32>) {
        if physical_size.width == 0
            || physical_size.height == 0
            || self.surface_size == (physical_size.width, physical_size.height)
        {
            return;
        }
        if !self.ensure_current() {
            return;
        }
        if let Some(ref ctx) = self.gl_context {
            let Some(w) = NonZeroU32::new(physical_size.width) else {
                return;
            };
            let Some(h) = NonZeroU32::new(physical_size.height) else {
                return;
            };
            self.gl_surface.resize(ctx, w, h);
            self.surface_size = (physical_size.width, physical_size.height);
            unsafe {
                self.gl.viewport(
                    0,
                    0,
                    physical_size.width as i32,
                    physical_size.height as i32,
                );
            }
        }
    }

    fn ensure_surface_size(&mut self, physical_size: PhysicalSize<u32>) {
        if physical_size.width == 0 || physical_size.height == 0 {
            return;
        }
        if !self.ensure_current() {
            return;
        }
        if self.surface_size != (physical_size.width, physical_size.height) {
            self.resize(physical_size);
        }
    }

    /// Shrinks the OpenGL swapchain backbuffer to 1×1, unbinds all GPU state, runs a single
    /// consolidated `gl.finish()`, and detaches the context from the UI thread so WDDM /
    /// Intel / NVIDIA / AMD / Mesa drivers release full-screen backbuffers and stay completely
    /// idle while hidden in System Tray or minimized to Taskbar.
    fn suspend_for_sleep(&mut self) {
        if !self.context_current {
            return;
        }
        if let Some(ref ctx) = self.gl_context {
            let shrink_and_detach = should_shrink_and_detach_gl_on_sleep(self.is_wayland);
            if shrink_and_detach && self.surface_size != (1, 1) {
                let one = NonZeroU32::MIN;
                self.gl_surface.resize(ctx, one, one);
                self.surface_size = (1, 1);
            }
            unsafe {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                if shrink_and_detach {
                    self.gl.viewport(0, 0, 1, 1);
                }
                self.gl.active_texture(glow::TEXTURE1);
                self.gl.bind_texture(glow::TEXTURE_2D, None);
                self.gl.active_texture(glow::TEXTURE0);
                self.gl.bind_texture(glow::TEXTURE_2D, None);
                self.gl.bind_vertex_array(None);
                self.gl.bind_buffer(glow::ARRAY_BUFFER, None);
                self.gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
                self.gl.use_program(None);
                self.gl.finish();
            }
            if shrink_and_detach {
                #[cfg(target_os = "macos")]
                {
                    use glutin::context::{AsRawContext as _, RawContext};
                    let RawContext::Cgl(raw_ctx) = ctx.raw_context();
                    if !raw_ctx.is_null() {
                        // `glutin`'s CGL `make_not_current` only clears the thread-local
                        // context and leaves `NSOpenGLContext` bound to the `NSView`
                        // drawable (pinning full-resolution Retina backing stores).
                        // Detaching the drawable releases it cleanly; `make_current()`
                        // re-attaches the `NSView` automatically upon wake.
                        objc2::rc::autoreleasepool(|_pool| unsafe {
                            let obj = raw_ctx.cast::<objc2::runtime::AnyObject>();
                            let _: () = objc2::msg_send![obj, clearDrawable];
                        });
                        // Drawable is detached even if `make_not_current_in_place` fails,
                        // so force `ensure_current()` to re-attach the NSView on wake.
                        self.context_current = false;
                    }
                }
                if ctx.make_not_current_in_place().is_ok() {
                    self.context_current = false;
                }
            }
        }
    }

    fn swap_buffers(&mut self) {
        if !self.ensure_current() {
            return;
        }
        if let Some(ref ctx) = self.gl_context {
            if let Err(err) = self.gl_surface.swap_buffers(ctx) {
                eprintln!("[gl] swap_buffers failed: {err}");
            }
        }
    }

    fn release_context(&mut self) {
        if let Some(ctx) = self.gl_context.take() {
            // Always detach unconditionally (idempotent if already not-current) so macOS CGL
            // never drops a context that stayed current after a failed `make_not_current_in_place`.
            let _ = ctx.make_not_current();
            self.context_current = false;
        }
    }
}

impl Drop for GlState {
    fn drop(&mut self) {
        self.release_context();
    }
}

impl GlBackend {
    pub(crate) fn create_initial(
        event_loop: &ActiveEventLoop,
        cfg: &NativeWindowConfig,
        icon_rgba: Option<(Vec<u8>, u32, u32)>,
    ) -> Result<(glutin::config::Config, Arc<Window>, Self, bool), String> {
        let attrs = build_window_attributes(cfg, icon_rgba, false, None);

        let template = ConfigTemplateBuilder::new()
            .prefer_hardware_accelerated(None)
            .with_depth_size(0)
            .with_stencil_size(0)
            .with_transparency(false);

        // `DisplayBuilder::build` config picker must return a `Config`, so an empty GL config
        // list panics inside `.expect(...)`. Catch unwind (safe with `panic = "unwind"`) so
        // headless / driverless Linux environments cleanly return `Err` and trigger Software fallback.
        let build_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            DisplayBuilder::new()
                .with_preference(ApiPreference::FallbackEgl)
                .with_window_attributes(Some(attrs.clone()))
                .build(event_loop, template, |configs| {
                    // egui performs its own 2D feathering anti-aliasing and needs zero MSAA,
                    // depth, or stencil buffers. Picking the minimal config avoids 15-35 MB
                    // of unused driver framebuffer/MSAA overhead on discrete GPUs & HiDPI displays.
                    configs
                        .reduce(|best, cand| {
                            let best_key =
                                (best.num_samples(), best.depth_size(), best.stencil_size());
                            let cand_key =
                                (cand.num_samples(), cand.depth_size(), cand.stencil_size());
                            if cand_key < best_key {
                                cand
                            } else {
                                best
                            }
                        })
                        .expect("No compatible OpenGL configuration available")
                })
                .map_err(|e| format!("DisplayBuilder failed: {e}"))
        }));
        let (window, gl_config) = match build_res {
            Ok(Ok(pair)) => pair,
            Ok(Err(err)) => return Err(err),
            Err(_) => return Err("No compatible OpenGL configuration available".to_string()),
        };

        let window = match window {
            Some(w) => w,
            None => glutin_winit::finalize_window(event_loop, attrs, &gl_config)
                .map_err(|e| format!("finalize_window failed: {e}"))?,
        };

        // Install native DWM frameless window styling, 1px glass frame shadow, Win11 rounded corners,
        // `WM_NCCALCSIZE` chrome stripping, and smooth `WM_NCHITTEST` border resizing.
        #[cfg(target_os = "windows")]
        if !cfg.decorations {
            if let Ok(wh) = window.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(h) = wh.as_raw() {
                    win_frameless::install_frameless_window(h.hwnd.get() as *mut std::ffi::c_void);
                }
            }
        }

        let gl_state = GlState::from_window_and_config(&window, &gl_config)?;
        let is_wayland = gl_state.is_wayland;
        let backend = Self::from_gl_state(gl_state)?;
        Ok((gl_config, Arc::new(window), backend, is_wayland))
    }

    pub(crate) fn recreate(
        event_loop: &ActiveEventLoop,
        gl_config: &glutin::config::Config,
        cfg: &NativeWindowConfig,
        always_on_top: bool,
        activation_token: Option<String>,
    ) -> Result<(Arc<Window>, Self), String> {
        let attrs = build_window_attributes(cfg, None, always_on_top, activation_token);
        let window = glutin_winit::finalize_window(event_loop, attrs, gl_config)
            .map_err(|e| format!("finalize_window failed: {e}"))?;
        let gl_state = GlState::from_window_and_config(&window, gl_config)?;
        let backend = Self::from_gl_state(gl_state)?;
        Ok((Arc::new(window), backend))
    }

    fn from_gl_state(gl_state: GlState) -> Result<Self, String> {
        let painter = egui_glow::Painter::new(gl_state.gl.clone(), "", None, true)
            .map_err(|err| format!("egui_glow::Painter::new failed: {err}"))?;
        let _ = crate::ui::glass_gl::probe_gpu_support(&gl_state.gl);
        Ok(Self { painter, gl_state })
    }

    pub(crate) fn max_texture_side(&self) -> usize {
        cap_ui_texture_side(self.painter.max_texture_side())
    }

    pub(crate) fn ensure_ready(&mut self) -> bool {
        self.gl_state.ensure_current()
    }

    pub(crate) fn resize(&mut self, physical_size: PhysicalSize<u32>) {
        self.gl_state.resize(physical_size);
    }

    pub(crate) fn ensure_surface_size(&mut self, physical_size: PhysicalSize<u32>) {
        self.gl_state.ensure_surface_size(physical_size);
    }

    pub(crate) fn apply_textures_delta(&mut self, delta: &egui::TexturesDelta) {
        for (id, image_delta) in &delta.set {
            self.painter.set_texture(*id, image_delta);
        }
        for &id in &delta.free {
            self.painter.free_texture(id);
        }
    }

    pub(crate) fn free_textures(&mut self, ids: &[egui::TextureId]) {
        for &id in ids {
            self.painter.free_texture(id);
        }
    }

    pub(crate) fn clear_and_present(&mut self, dims: [u32; 2], color: [f32; 4]) {
        if dims[0] == 0 || dims[1] == 0 {
            return;
        }
        self.painter.clear(dims, color);
        self.gl_state.swap_buffers();
    }

    pub(crate) fn paint_and_present(
        &mut self,
        phys_size: PhysicalSize<u32>,
        pixels_per_point: f32,
        clipped: &[egui::ClippedPrimitive],
        textures_delta: &egui::TexturesDelta,
        idle_release_delay: Duration,
        capture_rgba: bool,
    ) -> PaintOutcome {
        let dims: [u32; 2] = phys_size.into();
        self.gl_state.ensure_surface_size(phys_size);
        let mut released_disabled_gl = false;
        let glass_frame_id = if crate::ui::glass_gl::should_use_shader() {
            Some(crate::ui::glass_gl::begin_frame())
        } else {
            released_disabled_gl |= crate::ui::glass_gl::release_gpu_resources(&self.gl_state.gl);
            None
        };
        let ambient_frame_id = crate::ui::ambient_gl::begin_frame();
        if !crate::ui::theme::backdrop_effects_enabled() {
            released_disabled_gl |= crate::ui::ambient_gl::release_gpu_resources(&self.gl_state.gl);
        }
        if released_disabled_gl {
            unsafe {
                self.gl_state.gl.finish();
            }
            crate::platform::trim_process_memory();
        }
        self.painter.clear(dims, [0.03, 0.03, 0.05, 1.0]);
        self.painter
            .paint_and_update_textures(dims, pixels_per_point, clipped, textures_delta);
        let now_post = Instant::now();
        let (last_glass_frame_id, fbos_released, glass_idle_due) = match glass_frame_id {
            Some(fid) => {
                let (rel, due) = crate::ui::glass_gl::poll_unused_fbos(
                    &self.gl_state.gl,
                    fid,
                    now_post,
                    idle_release_delay,
                );
                (fid, rel, due)
            }
            None => (0, false, None),
        };
        let (ambient_released, ambient_idle_due) = crate::ui::ambient_gl::poll_unused_gpu(
            &self.gl_state.gl,
            ambient_frame_id,
            now_post,
            idle_release_delay,
        );
        let captured_rgba = capture_rgba.then(|| self.painter.read_screen_rgba(dims));
        self.gl_state.swap_buffers();
        PaintOutcome {
            presented: true,
            gpu_released: fbos_released || ambient_released,
            gpu_idle_release_at: [glass_idle_due, ambient_idle_due]
                .into_iter()
                .flatten()
                .min(),
            last_glass_frame_id,
            last_ambient_frame_id: ambient_frame_id,
            captured_rgba,
        }
    }

    pub(crate) fn read_screen_rgba(&mut self, dims: [u32; 2]) -> egui::ColorImage {
        self.painter.read_screen_rgba(dims)
    }

    pub(crate) fn suspend_for_sleep(
        &mut self,
        pending_delta: &mut egui::TexturesDelta,
        flush_delta: egui::TexturesDelta,
        delta: egui::TexturesDelta,
    ) {
        let has_tex_work = !flush_delta.is_empty() || !delta.is_empty();
        // Only touch OpenGL if the context is currently active or pending font-atlas/free
        // work exists (avoids waking the GPU driver when transitioning Minimized -> Tray).
        if (self.gl_state.context_current || has_tex_work || !pending_delta.is_empty())
            && self.gl_state.ensure_current()
        {
            if !pending_delta.is_empty() {
                let pending = std::mem::take(pending_delta);
                self.apply_textures_delta(&pending);
            }
            self.apply_textures_delta(&flush_delta);
            self.apply_textures_delta(&delta);
            let _ = crate::ui::glass_gl::release_gpu_resources(&self.gl_state.gl);
            let _ = crate::ui::ambient_gl::release_gpu_resources(&self.gl_state.gl);
            self.gl_state.suspend_for_sleep();
        } else if has_tex_work {
            merge_textures_delta(pending_delta, flush_delta);
            merge_textures_delta(pending_delta, delta);
        }
    }

    pub(crate) fn release_occluded_resources(&mut self) -> Option<bool> {
        if !crate::ui::glass_gl::has_fbos() && !crate::ui::ambient_gl::has_gpu_resources() {
            return Some(false);
        }
        if !self.gl_state.ensure_current() {
            return None;
        }
        let released_glass = crate::ui::glass_gl::release_fbos_only(&self.gl_state.gl);
        let released_ambient = crate::ui::ambient_gl::release_gpu_resources(&self.gl_state.gl);
        if released_glass || released_ambient {
            unsafe {
                self.gl_state.gl.finish();
            }
        }
        Some(released_glass || released_ambient)
    }

    pub(crate) fn poll_idle_resources(
        &mut self,
        last_glass_frame_id: u64,
        last_ambient_frame_id: u64,
        now: Instant,
        idle_delay: Duration,
    ) -> Option<(bool, Option<Instant>)> {
        if !crate::ui::glass_gl::has_fbos() && !crate::ui::ambient_gl::has_gpu_resources() {
            return Some((false, None));
        }
        if !self.gl_state.ensure_current() {
            return None;
        }
        let (released_glass, glass_next) = if last_glass_frame_id != 0 {
            crate::ui::glass_gl::poll_unused_fbos(
                &self.gl_state.gl,
                last_glass_frame_id,
                now,
                idle_delay,
            )
        } else {
            (false, None)
        };
        let (released_ambient, ambient_next) = crate::ui::ambient_gl::poll_unused_gpu(
            &self.gl_state.gl,
            last_ambient_frame_id,
            now,
            idle_delay,
        );
        let next_due = [glass_next, ambient_next].into_iter().flatten().min();
        if released_glass || released_ambient {
            unsafe {
                self.gl_state.gl.finish();
            }
        }
        Some((released_glass || released_ambient, next_due))
    }

    pub(crate) fn destroy(&mut self) {
        if self.gl_state.ensure_current() {
            let _ = crate::ui::glass_gl::release_gpu_resources(&self.gl_state.gl);
            let _ = crate::ui::ambient_gl::release_gpu_resources(&self.gl_state.gl);
            self.painter.destroy();
            unsafe {
                self.gl_state.gl.finish();
            }
        } else {
            crate::ui::glass_gl::forget_gpu_resources();
            crate::ui::ambient_gl::forget_gpu_resources();
        }
        self.gl_state.release_context();
    }
}
