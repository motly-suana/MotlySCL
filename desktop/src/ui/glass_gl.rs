// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Real OpenGL Liquid Glass shader pipeline for `egui_glow 0.33` + `glow 0.16`.
//!
//! Architecture & safety invariants:
//! 1. Restores `gl.bind_framebuffer(glow::FRAMEBUFFER, painter.intermediate_fbo())` and
//!    `TEXTURE0` at the end of every `Shape::Callback` (because `egui_glow`'s
//!    `prepare_painting()` does not restore framebuffer bindings or `TEXTURE1+`).
//! 2. Disables `SCISSOR_TEST` and sets `glViewport` to the FBO size during capture & blur,
//!    then restores widget scissor & viewport (`clip_rect_in_pixels` / `viewport_in_pixels`)
//!    for the final glass pass.
//! 3. macOS OpenGL 3.2 Core compliant: binds a dedicated empty VAO for every fullscreen
//!    triangle draw, uses `#version 150` on desktop (`#version 300 es` on GLES), and avoids
//!    `layout(location = ...)` qualifiers below GLSL 330.
//! 4. Color-space matched to `egui_glow 0.33`: `GL_RGBA8` without `FRAMEBUFFER_SRGB` and
//!    premultiplied sRGB output `vec4(rgb * alpha, alpha)`.
//! 5. Single-capture-per-frame via `glBlitFramebuffer(..., LINEAR)` into a quantized FBO
//!    capped at `<= 960×540` (~2.8 MB max VRAM including Dual Kawase ping-pong textures).
//! 6. Single glass fragment shader: continuous Apple squircle SDF + edge-only lens dome
//!    refraction + subtle 1–2 px RGB rim dispersion + Fresnel specular highlight.
//! 7. `release_fbo_resources()` frees all FBOs/textures + `gl.finish()` on Tray/Minimize
//!    or toggle-off; `destroy_all()` releases programs & VAO on app shutdown; unsupported
//!    GPUs log once and fall back smoothly to 2D `paint_liquid_glass_panel`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use egui::{Color32, PaintCallback, PaintCallbackInfo, Painter, Pos2, Rect, Shape};
use egui_glow::ShaderVersion;
use glow::HasContext as _;

const MAX_CAPTURE_W: u32 = 960;
const MAX_CAPTURE_H: u32 = 540;
const FBO_QUANTIZE_STEP: u32 = 32;
const MIN_CAPTURE_DIM: u32 = 64;

static SHADER_TOGGLE_ENABLED: AtomicBool = AtomicBool::new(true);
static GPU_SUPPORTED: AtomicBool = AtomicBool::new(true);
static CURRENT_FRAME_ID: AtomicU64 = AtomicU64::new(0);

static ENGINE: OnceLock<Mutex<GlassEngine>> = OnceLock::new();

fn engine() -> &'static Mutex<GlassEngine> {
    ENGINE.get_or_init(|| Mutex::new(GlassEngine::default()))
}

pub fn set_shader_enabled(enabled: bool) {
    SHADER_TOGGLE_ENABLED.store(enabled, Ordering::Release);
}

pub fn gpu_supported() -> bool {
    GPU_SUPPORTED.load(Ordering::Acquire)
}

/// Returns `true` when the active theme, user settings, and GPU capabilities allow
/// rendering real OpenGL Liquid Glass surfaces.
pub fn should_use_shader() -> bool {
    SHADER_TOGGLE_ENABLED.load(Ordering::Acquire)
        && GPU_SUPPORTED.load(Ordering::Acquire)
        && crate::ui::theme::backdrop_effects_enabled()
        && theme_supports_glass(crate::ui::theme::active_theme())
}

pub fn theme_supports_glass(preset: crate::config::ThemePreset) -> bool {
    matches!(
        preset,
        crate::config::ThemePreset::LiquidGlass
            | crate::config::ThemePreset::MidnightBlue
            | crate::config::ThemePreset::RosePine
    )
}

/// Advances the monotonic render-frame counter once per drawn frame in `runner.rs`
/// so capture + Dual Kawase blur runs at most once per frame across all glass panels.
pub fn begin_frame() -> u64 {
    CURRENT_FRAME_ID.fetch_add(1, Ordering::AcqRel) + 1
}

/// Probes GPU GLSL version and compiles shaders up front (zero FBO allocation yet)
/// so unsupported drivers fall back cleanly to 2D glass before frame 0 is drawn.
pub fn probe_gpu_support(gl: &glow::Context) -> bool {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    guard.ensure_programs(gl)
}

/// Releases all offscreen FBOs and textures immediately (followed by `gl.finish()`)
/// so hiding to System Tray, minimizing, or toggling the shader OFF returns VRAM/RAM cleanly.
pub fn release_fbo_resources(gl: &glow::Context) {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    guard.release_fbos(gl);
}

/// Releases FBOs only if any are currently allocated (used when the user toggles the shader off
/// or switches to a non-glass theme while the window remains open).
pub fn release_fbo_resources_if_allocated(gl: &glow::Context) {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    if guard.fbos.is_some() {
        guard.release_fbos(gl);
    }
}

/// Destroys every OpenGL object owned by the glass renderer during application shutdown.
pub fn destroy_all(gl: &glow::Context) {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    guard.destroy(gl);
}

/// Computed offscreen FBO dimensions for a given physical screen size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FboDims {
    pub cap_w: u32,
    pub cap_h: u32,
    pub blur_a_w: u32,
    pub blur_a_h: u32,
    pub blur_b_w: u32,
    pub blur_b_h: u32,
}

impl FboDims {
    /// Total RGBA8 GPU texture bytes across capture + Dual Kawase ping-pong textures.
    #[cfg(test)]
    pub const fn estimated_vram_bytes(self) -> usize {
        let cap = (self.cap_w as usize) * (self.cap_h as usize) * 4;
        let a = (self.blur_a_w as usize) * (self.blur_a_h as usize) * 4;
        let b = (self.blur_b_w as usize) * (self.blur_b_h as usize) * 4;
        cap + a + b
    }
}

fn quantize_dim(val: u32, min_v: u32, max_v: u32) -> u32 {
    let clamped = val.clamp(min_v, max_v);
    let rounded = ((clamped + FBO_QUANTIZE_STEP / 2) / FBO_QUANTIZE_STEP) * FBO_QUANTIZE_STEP;
    rounded.clamp(min_v, max_v)
}

/// Computes quantized half-resolution FBO dimensions capped strictly at `<= 960×540`
/// (~2.8 MiB max VRAM even on 4K HiDPI monitors) to avoid per-pixel reallocations during resize.
pub fn compute_fbo_dimensions(screen_px: [u32; 2]) -> FboDims {
    let sw = screen_px[0].max(1);
    let sh = screen_px[1].max(1);
    let half_w = (sw / 2).max(MIN_CAPTURE_DIM) as f32;
    let half_h = (sh / 2).max(MIN_CAPTURE_DIM) as f32;
    let scale = (MAX_CAPTURE_W as f32 / half_w)
        .min(MAX_CAPTURE_H as f32 / half_h)
        .min(1.0);
    let cap_w = quantize_dim(
        (half_w * scale).round() as u32,
        MIN_CAPTURE_DIM,
        MAX_CAPTURE_W,
    );
    let cap_h = quantize_dim(
        (half_h * scale).round() as u32,
        MIN_CAPTURE_DIM,
        MAX_CAPTURE_H,
    );
    let blur_a_w = (cap_w / 2).max(32);
    let blur_a_h = (cap_h / 2).max(32);
    let blur_b_w = (blur_a_w / 2).max(16);
    let blur_b_h = (blur_a_h / 2).max(16);
    FboDims {
        cap_w,
        cap_h,
        blur_a_w,
        blur_a_h,
        blur_b_w,
        blur_b_h,
    }
}

/// Visual parameters for a single Liquid Glass surface drawn inside an `egui::Shape::Callback`.
#[derive(Clone, Copy, Debug)]
pub struct GlassSurfaceSpec {
    pub radius_pts: f32,
    pub refraction_px: f32,
    pub frost: f32,
    pub opacity: f32,
    pub tint_rgb: [f32; 3],
    pub tint_strength: f32,
    pub rim_strength: f32,
    pub pointer_pts: Option<Pos2>,
    pub hover_intensity: f32,
}

impl GlassSurfaceSpec {
    pub fn for_panel(
        radius_pts: f32,
        base_alpha: u8,
        art_tint: Color32,
        pointer_pts: Option<Pos2>,
        hover_intensity: f32,
    ) -> Self {
        let theme = crate::ui::theme::active_theme();
        let (base_rgb, base_tint) = match theme {
            crate::config::ThemePreset::MidnightBlue => {
                ([9.0 / 255.0, 14.0 / 255.0, 28.0 / 255.0], 0.52)
            }
            crate::config::ThemePreset::RosePine => {
                ([24.0 / 255.0, 20.0 / 255.0, 36.0 / 255.0], 0.50)
            }
            _ => ([12.0 / 255.0, 13.0 / 255.0, 20.0 / 255.0], 0.44),
        };
        let alpha_norm = f32::from(base_alpha) / 255.0;
        // Keep visible glass surfaces fully opaque (`1.0`) so unblurred background pixels never
        // ghost through refracted glass; only fade opacity out when a panel itself is fading away.
        let opacity = (f32::from(base_alpha) / 96.0).clamp(0.0, 1.0);
        let tint_strength = (base_tint + (alpha_norm - 0.45).max(0.0) * 0.62).clamp(0.36, 0.80);
        let art = [
            f32::from(art_tint.r()) / 255.0,
            f32::from(art_tint.g()) / 255.0,
            f32::from(art_tint.b()) / 255.0,
        ];
        // Blend a subtle hint of the active track's dominant cover color into the smoked glass body.
        let tint_rgb = [
            base_rgb[0] * 0.84 + art[0] * 0.16,
            base_rgb[1] * 0.84 + art[1] * 0.16,
            base_rgb[2] * 0.84 + art[2] * 0.16,
        ];
        Self {
            radius_pts,
            refraction_px: 13.0,
            frost: 0.78,
            opacity,
            tint_rgb,
            tint_strength,
            rim_strength: 1.0,
            pointer_pts,
            hover_intensity: hover_intensity.clamp(0.0, 1.0),
        }
    }

    pub fn for_tab_pill(
        radius_pts: f32,
        accent: Color32,
        opacity: f32,
        pointer_pts: Option<Pos2>,
    ) -> Self {
        let tint_rgb = [
            0.22 + (f32::from(accent.r()) / 255.0) * 0.30,
            0.23 + (f32::from(accent.g()) / 255.0) * 0.30,
            0.28 + (f32::from(accent.b()) / 255.0) * 0.30,
        ];
        Self {
            radius_pts,
            refraction_px: 16.0,
            frost: 0.52,
            opacity: opacity.clamp(0.0, 1.0),
            tint_rgb,
            tint_strength: 0.32,
            rim_strength: 1.35,
            pointer_pts,
            hover_intensity: 0.85,
        }
    }
}

/// Schedules an `egui::Shape::Callback` that draws a real OpenGL Liquid Glass surface at `rect`.
/// Returns `true` if scheduled, or `false` if the caller should draw the 2D glass fallback.
pub fn paint_glass_surface(painter: &Painter, rect: Rect, spec: GlassSurfaceSpec) -> bool {
    if !should_use_shader() || !rect.is_positive() || spec.opacity <= 0.01 {
        return false;
    }
    let frame_id = CURRENT_FRAME_ID.load(Ordering::Acquire);
    let cb = egui_glow::CallbackFn::new(move |info, glow_painter| {
        render_glass_callback(info, glow_painter, spec, frame_id);
    });
    painter.add(Shape::Callback(PaintCallback {
        rect,
        callback: Arc::new(cb),
    }));
    true
}

struct BlurProgram {
    program: glow::Program,
    u_tex: Option<glow::UniformLocation>,
    u_texel_size: Option<glow::UniformLocation>,
    u_offset: Option<glow::UniformLocation>,
}

struct GlassProgram {
    program: glow::Program,
    u_capture_tex: Option<glow::UniformLocation>,
    u_blur_tex: Option<glow::UniformLocation>,
    u_screen_size: Option<glow::UniformLocation>,
    u_rect_px: Option<glow::UniformLocation>,
    u_params: Option<glow::UniformLocation>,
    u_tint: Option<glow::UniformLocation>,
    u_pointer_px: Option<glow::UniformLocation>,
}

struct GlassPrograms {
    vao: glow::VertexArray,
    kawase_down: BlurProgram,
    kawase_up: BlurProgram,
    glass: GlassProgram,
}

struct GlassFbos {
    dims: FboDims,
    capture_fbo: glow::Framebuffer,
    capture_tex: glow::Texture,
    blur_fbo_a: glow::Framebuffer,
    blur_tex_a: glow::Texture,
    blur_fbo_b: glow::Framebuffer,
    blur_tex_b: glow::Texture,
}

#[derive(Default)]
struct GlassEngine {
    programs: Option<GlassPrograms>,
    fbos: Option<GlassFbos>,
    captured_frame: u64,
    failed: bool,
    warned: bool,
}

impl GlassEngine {
    fn mark_unsupported(&mut self, reason: &str) {
        self.failed = true;
        GPU_SUPPORTED.store(false, Ordering::Release);
        if !self.warned {
            self.warned = true;
            eprintln!("[MotlySCL] Real Liquid Glass GLSL unavailable ({reason}); falling back to 2D glass.");
        }
    }

    fn ensure_programs(&mut self, gl: &glow::Context) -> bool {
        if self.failed {
            return false;
        }
        if self.programs.is_some() {
            return true;
        }

        let Some(header) = resolve_glsl_header(gl) else {
            self.mark_unsupported("requires OpenGL 3.2+ or GLES 3.0+");
            return false;
        };

        unsafe {
            let Ok(vao) = gl.create_vertex_array() else {
                self.mark_unsupported("create_vertex_array failed");
                return false;
            };

            let down = match compile_blur_program(gl, header, KAWASE_DOWN_FRAG_BODY) {
                Ok(p) => p,
                Err(err) => {
                    gl.delete_vertex_array(vao);
                    self.mark_unsupported(&format!("kawase downsample shader: {err}"));
                    return false;
                }
            };
            let up = match compile_blur_program(gl, header, KAWASE_UP_FRAG_BODY) {
                Ok(p) => p,
                Err(err) => {
                    gl.delete_program(down.program);
                    gl.delete_vertex_array(vao);
                    self.mark_unsupported(&format!("kawase upsample shader: {err}"));
                    return false;
                }
            };
            let glass = match compile_glass_program(gl, header) {
                Ok(p) => p,
                Err(err) => {
                    gl.delete_program(down.program);
                    gl.delete_program(up.program);
                    gl.delete_vertex_array(vao);
                    self.mark_unsupported(&format!("liquid glass shader: {err}"));
                    return false;
                }
            };

            self.programs = Some(GlassPrograms {
                vao,
                kawase_down: down,
                kawase_up: up,
                glass,
            });
            GPU_SUPPORTED.store(true, Ordering::Release);
            true
        }
    }

    fn ensure_fbos(
        &mut self,
        gl: &glow::Context,
        screen_px: [u32; 2],
        restore_fbo: Option<glow::Framebuffer>,
    ) -> bool {
        let dims = compute_fbo_dimensions(screen_px);
        if self
            .fbos
            .as_ref()
            .is_some_and(|existing| existing.dims == dims)
        {
            return true;
        }
        self.release_fbos_no_finish(gl);

        unsafe {
            let created = (|| -> Result<GlassFbos, String> {
                let (capture_fbo, capture_tex) = create_rgba8_fbo(gl, dims.cap_w, dims.cap_h)?;
                let (blur_fbo_a, blur_tex_a) =
                    match create_rgba8_fbo(gl, dims.blur_a_w, dims.blur_a_h) {
                        Ok(pair) => pair,
                        Err(e) => {
                            gl.delete_framebuffer(capture_fbo);
                            gl.delete_texture(capture_tex);
                            return Err(e);
                        }
                    };
                let (blur_fbo_b, blur_tex_b) =
                    match create_rgba8_fbo(gl, dims.blur_b_w, dims.blur_b_h) {
                        Ok(pair) => pair,
                        Err(e) => {
                            gl.delete_framebuffer(capture_fbo);
                            gl.delete_texture(capture_tex);
                            gl.delete_framebuffer(blur_fbo_a);
                            gl.delete_texture(blur_tex_a);
                            return Err(e);
                        }
                    };
                Ok(GlassFbos {
                    dims,
                    capture_fbo,
                    capture_tex,
                    blur_fbo_a,
                    blur_tex_a,
                    blur_fbo_b,
                    blur_tex_b,
                })
            })();

            // Always restore the caller's framebuffer after FBO creation/completeness checks.
            gl.bind_framebuffer(glow::FRAMEBUFFER, restore_fbo);
            gl.bind_texture(glow::TEXTURE_2D, None);

            match created {
                Ok(fbos) => {
                    self.fbos = Some(fbos);
                    self.captured_frame = 0;
                    true
                }
                Err(err) => {
                    self.mark_unsupported(&format!("offscreen FBO init: {err}"));
                    false
                }
            }
        }
    }

    fn release_fbos_no_finish(&mut self, gl: &glow::Context) {
        if let Some(fbos) = self.fbos.take() {
            unsafe {
                gl.delete_framebuffer(fbos.capture_fbo);
                gl.delete_texture(fbos.capture_tex);
                gl.delete_framebuffer(fbos.blur_fbo_a);
                gl.delete_texture(fbos.blur_tex_a);
                gl.delete_framebuffer(fbos.blur_fbo_b);
                gl.delete_texture(fbos.blur_tex_b);
            }
        }
        self.captured_frame = 0;
    }

    fn release_fbos(&mut self, gl: &glow::Context) {
        if self.fbos.is_some() {
            self.release_fbos_no_finish(gl);
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.finish();
            }
        }
    }

    fn destroy(&mut self, gl: &glow::Context) {
        self.release_fbos_no_finish(gl);
        if let Some(progs) = self.programs.take() {
            unsafe {
                gl.delete_program(progs.kawase_down.program);
                gl.delete_program(progs.kawase_up.program);
                gl.delete_program(progs.glass.program);
                gl.delete_vertex_array(progs.vao);
            }
        }
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.finish();
        }
    }
}

fn render_glass_callback(
    info: PaintCallbackInfo,
    painter: &egui_glow::Painter,
    spec: GlassSurfaceSpec,
    frame_id: u64,
) {
    let gl = painter.gl();
    let target_fbo = painter.intermediate_fbo();
    let screen_w = info.screen_size_px[0];
    let screen_h = info.screen_size_px[1];
    if screen_w == 0 || screen_h == 0 {
        return;
    }

    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    if !guard.ensure_programs(gl) || !guard.ensure_fbos(gl, info.screen_size_px, target_fbo) {
        return;
    }

    let need_capture = guard.captured_frame != frame_id;
    let (Some(progs), Some(fbos)) = (&guard.programs, &guard.fbos) else {
        return;
    };

    unsafe {
        // ── Pass 1: Capture-once-per-frame + 2-stage Dual Kawase Blur ────────
        if need_capture {
            // Lock #2: disable egui's widget scissor before blitting/blurring full offscreen FBOs.
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.bind_vertex_array(Some(progs.vao));

            // Fast linear hardware downscale from current render target (FBO 0 / intermediate_fbo)
            // directly into the capped <= 960x540 Capture FBO (no glCopyTexSubImage2D).
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, target_fbo);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbos.capture_fbo));
            gl.blit_framebuffer(
                0,
                0,
                screen_w as i32,
                screen_h as i32,
                0,
                0,
                fbos.dims.cap_w as i32,
                fbos.dims.cap_h as i32,
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );

            // Kawase Downsample 1: capture_tex -> blur_fbo_a (W/2 x H/2)
            run_blur_pass(
                gl,
                &progs.kawase_down,
                fbos.capture_tex,
                fbos.blur_fbo_a,
                fbos.dims.cap_w,
                fbos.dims.cap_h,
                fbos.dims.blur_a_w,
                fbos.dims.blur_a_h,
                1.5,
            );
            // Kawase Downsample 2: blur_tex_a -> blur_fbo_b (W/4 x H/4)
            run_blur_pass(
                gl,
                &progs.kawase_down,
                fbos.blur_tex_a,
                fbos.blur_fbo_b,
                fbos.dims.blur_a_w,
                fbos.dims.blur_a_h,
                fbos.dims.blur_b_w,
                fbos.dims.blur_b_h,
                2.0,
            );
            // Kawase Upsample: blur_tex_b -> blur_fbo_a (W/2 x H/2, smooth 8-tap filter)
            run_blur_pass(
                gl,
                &progs.kawase_up,
                fbos.blur_tex_b,
                fbos.blur_fbo_a,
                fbos.dims.blur_b_w,
                fbos.dims.blur_b_h,
                fbos.dims.blur_a_w,
                fbos.dims.blur_a_h,
                1.25,
            );
        }

        // ── Pass 2: Composite Liquid Glass surface into painter target FBO ───
        // Lock #1 & #2: bind both READ & DRAW back to intermediate_fbo, restore widget
        // scissor and viewport from `clip_rect_in_pixels()` / `viewport_in_pixels()`.
        gl.bind_framebuffer(glow::FRAMEBUFFER, target_fbo);
        let clip = info.clip_rect_in_pixels();
        let vp = info.viewport_in_pixels();
        gl.enable(glow::SCISSOR_TEST);
        gl.scissor(
            clip.left_px,
            clip.from_bottom_px,
            clip.width_px.max(0),
            clip.height_px.max(0),
        );
        gl.viewport(
            vp.left_px,
            vp.from_bottom_px,
            vp.width_px.max(1),
            vp.height_px.max(1),
        );

        // Lock #4: premultiplied sRGB alpha blending matching egui_glow 0.33.3.
        gl.enable(glow::BLEND);
        gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
        gl.blend_func_separate(
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE_MINUS_DST_ALPHA,
            glow::ONE,
        );

        gl.use_program(Some(progs.glass.program));
        gl.bind_vertex_array(Some(progs.vao));

        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(fbos.capture_tex));
        gl.uniform_1_i32(progs.glass.u_capture_tex.as_ref(), 0);

        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, Some(fbos.blur_tex_a));
        gl.uniform_1_i32(progs.glass.u_blur_tex.as_ref(), 1);

        let ppp = info.pixels_per_point.max(0.5);
        gl.uniform_2_f32(
            progs.glass.u_screen_size.as_ref(),
            screen_w as f32,
            screen_h as f32,
        );
        gl.uniform_4_f32(
            progs.glass.u_rect_px.as_ref(),
            vp.left_px as f32,
            vp.from_bottom_px as f32,
            vp.width_px.max(1) as f32,
            vp.height_px.max(1) as f32,
        );
        gl.uniform_4_f32(
            progs.glass.u_params.as_ref(),
            spec.radius_pts * ppp,
            spec.refraction_px * ppp,
            spec.frost,
            spec.opacity,
        );
        gl.uniform_4_f32(
            progs.glass.u_tint.as_ref(),
            spec.tint_rgb[0],
            spec.tint_rgb[1],
            spec.tint_rgb[2],
            spec.tint_strength,
        );

        let (ptr_x, ptr_y, ptr_intensity) = match spec.pointer_pts {
            Some(p) if spec.hover_intensity > 0.01 => (
                p.x * ppp,
                (screen_h as f32) - p.y * ppp,
                spec.hover_intensity * spec.rim_strength,
            ),
            _ => (-10_000.0, -10_000.0, 0.0),
        };
        gl.uniform_3_f32(
            progs.glass.u_pointer_px.as_ref(),
            ptr_x,
            ptr_y,
            ptr_intensity,
        );

        gl.draw_arrays(glow::TRIANGLES, 0, 3);

        // Lock #1: unbind TEXTURE1, restore active texture to TEXTURE0, clear our VAO/program,
        // and ensure both READ_FRAMEBUFFER and DRAW_FRAMEBUFFER stay bound to intermediate_fbo().
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_vertex_array(None);
        gl.use_program(None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, target_fbo);
    }

    if need_capture {
        guard.captured_frame = frame_id;
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn run_blur_pass(
    gl: &glow::Context,
    prog: &BlurProgram,
    src_tex: glow::Texture,
    dst_fbo: glow::Framebuffer,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    offset: f32,
) {
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(dst_fbo));
    gl.viewport(0, 0, dst_w as i32, dst_h as i32);
    gl.use_program(Some(prog.program));
    gl.active_texture(glow::TEXTURE0);
    gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
    gl.uniform_1_i32(prog.u_tex.as_ref(), 0);
    gl.uniform_2_f32(
        prog.u_texel_size.as_ref(),
        1.0 / (src_w.max(1) as f32),
        1.0 / (src_h.max(1) as f32),
    );
    gl.uniform_1_f32(prog.u_offset.as_ref(), offset);
    gl.draw_arrays(glow::TRIANGLES, 0, 3);
}

unsafe fn create_rgba8_fbo(
    gl: &glow::Context,
    width: u32,
    height: u32,
) -> Result<(glow::Framebuffer, glow::Texture), String> {
    let tex = gl.create_texture().map_err(|e| e.to_string())?;
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::LINEAR as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_S,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_WRAP_T,
        glow::CLAMP_TO_EDGE as i32,
    );
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        width as i32,
        height as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(None),
    );

    let fbo = match gl.create_framebuffer() {
        Ok(f) => f,
        Err(e) => {
            gl.delete_texture(tex);
            return Err(e);
        }
    };
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(tex),
        0,
    );
    let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
    if status != glow::FRAMEBUFFER_COMPLETE {
        gl.delete_framebuffer(fbo);
        gl.delete_texture(tex);
        return Err(format!("incomplete framebuffer status 0x{status:x}"));
    }
    Ok((fbo, tex))
}

/// Resolves the GLSL header for desktop OpenGL 3.2+ (`#version 150`) or GLES 3.0+
/// (`#version 300 es`). Returns `None` on legacy OpenGL < 3.2 or GLES 2.0 so we fall back cleanly.
fn resolve_glsl_header(gl: &glow::Context) -> Option<&'static str> {
    match ShaderVersion::get(gl) {
        ShaderVersion::Es300 => Some("#version 300 es\nprecision highp float;\n"),
        ShaderVersion::Gl140 => {
            let v = gl.version();
            if v.major > 3 || (v.major == 3 && v.minor >= 2) {
                Some("#version 150\n")
            } else {
                None
            }
        }
        ShaderVersion::Gl120 | ShaderVersion::Es100 => None,
    }
}

unsafe fn compile_and_link(
    gl: &glow::Context,
    header: &str,
    vert_body: &str,
    frag_body: &str,
) -> Result<glow::Program, String> {
    let vert_src = format!("{header}{vert_body}");
    let frag_src = format!("{header}{frag_body}");

    let vert = gl.create_shader(glow::VERTEX_SHADER)?;
    gl.shader_source(vert, &vert_src);
    gl.compile_shader(vert);
    if !gl.get_shader_compile_status(vert) {
        let log = gl.get_shader_info_log(vert);
        gl.delete_shader(vert);
        return Err(format!("vertex compile: {log}"));
    }

    let frag = gl.create_shader(glow::FRAGMENT_SHADER)?;
    gl.shader_source(frag, &frag_src);
    gl.compile_shader(frag);
    if !gl.get_shader_compile_status(frag) {
        let log = gl.get_shader_info_log(frag);
        gl.delete_shader(vert);
        gl.delete_shader(frag);
        return Err(format!("fragment compile: {log}"));
    }

    let program = match gl.create_program() {
        Ok(p) => p,
        Err(e) => {
            gl.delete_shader(vert);
            gl.delete_shader(frag);
            return Err(e);
        }
    };
    gl.attach_shader(program, vert);
    gl.attach_shader(program, frag);
    gl.link_program(program);
    gl.detach_shader(program, vert);
    gl.detach_shader(program, frag);
    gl.delete_shader(vert);
    gl.delete_shader(frag);

    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(format!("link: {log}"));
    }
    Ok(program)
}

unsafe fn compile_blur_program(
    gl: &glow::Context,
    header: &str,
    frag_body: &str,
) -> Result<BlurProgram, String> {
    let program = compile_and_link(gl, header, FULLSCREEN_VERT_BODY, frag_body)?;
    Ok(BlurProgram {
        u_tex: gl.get_uniform_location(program, "u_tex"),
        u_texel_size: gl.get_uniform_location(program, "u_texel_size"),
        u_offset: gl.get_uniform_location(program, "u_offset"),
        program,
    })
}

unsafe fn compile_glass_program(gl: &glow::Context, header: &str) -> Result<GlassProgram, String> {
    let program = compile_and_link(gl, header, FULLSCREEN_VERT_BODY, GLASS_FRAG_BODY)?;
    Ok(GlassProgram {
        u_capture_tex: gl.get_uniform_location(program, "u_capture_tex"),
        u_blur_tex: gl.get_uniform_location(program, "u_blur_tex"),
        u_screen_size: gl.get_uniform_location(program, "u_screen_size"),
        u_rect_px: gl.get_uniform_location(program, "u_rect_px"),
        u_params: gl.get_uniform_location(program, "u_params"),
        u_tint: gl.get_uniform_location(program, "u_tint"),
        u_pointer_px: gl.get_uniform_location(program, "u_pointer_px"),
        program,
    })
}

// Attribute-free fullscreen triangle using `gl_VertexID` (no VBO, no `layout(location=...)`).
const FULLSCREEN_VERT_BODY: &str = r#"
out vec2 v_uv;
void main() {
    vec2 pos = vec2(
        (gl_VertexID == 1) ? 3.0 : -1.0,
        (gl_VertexID == 2) ? 3.0 : -1.0
    );
    v_uv = pos * 0.5 + 0.5;
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const KAWASE_DOWN_FRAG_BODY: &str = r#"
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform vec2 u_texel_size;
uniform float u_offset;

void main() {
    vec2 o = u_texel_size * u_offset;
    vec4 sum = texture(u_tex, v_uv) * 4.0;
    sum += texture(u_tex, v_uv - o);
    sum += texture(u_tex, v_uv + o);
    sum += texture(u_tex, v_uv + vec2(o.x, -o.y));
    sum += texture(u_tex, v_uv - vec2(o.x, -o.y));
    vec3 rgb = sum.rgb * 0.125;
    frag_color = vec4(rgb, 1.0);
}
"#;

const KAWASE_UP_FRAG_BODY: &str = r#"
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform vec2 u_texel_size;
uniform float u_offset;

void main() {
    vec2 o = u_texel_size * u_offset;
    vec4 sum = vec4(0.0);
    sum += texture(u_tex, v_uv + vec2(-o.x * 2.0, 0.0));
    sum += texture(u_tex, v_uv + vec2(-o.x, o.y)) * 2.0;
    sum += texture(u_tex, v_uv + vec2(0.0, o.y * 2.0));
    sum += texture(u_tex, v_uv + vec2(o.x, o.y)) * 2.0;
    sum += texture(u_tex, v_uv + vec2(o.x * 2.0, 0.0));
    sum += texture(u_tex, v_uv + vec2(o.x, -o.y)) * 2.0;
    sum += texture(u_tex, v_uv + vec2(0.0, -o.y * 2.0));
    sum += texture(u_tex, v_uv + vec2(-o.x, -o.y)) * 2.0;
    vec3 rgb = sum.rgb / 12.0;
    frag_color = vec4(rgb, 1.0);
}
"#;

// Single Liquid Glass fragment shader:
// - Apple-style continuous squircle SDF
// - Edge-only curved lens dome normal & Snell-inspired UV refraction
// - Subtle 1-2 px RGB chromatic dispersion strictly on the curved bezel (center stays crisp)
// - Fresnel specular rim highlight with gentle pointer hover light tracking
// - Premultiplied sRGB RGBA8 output matching egui_glow 0.33.3
const GLASS_FRAG_BODY: &str = r#"
in vec2 v_uv;
out vec4 frag_color;

uniform sampler2D u_capture_tex;
uniform sampler2D u_blur_tex;
uniform vec2 u_screen_size;
uniform vec4 u_rect_px;    // left_px, from_bottom_px, width_px, height_px
uniform vec4 u_params;     // radius_px, refraction_px, frost, opacity
uniform vec4 u_tint;       // tint_r, tint_g, tint_b, tint_strength
uniform vec3 u_pointer_px; // ptr_x_px, ptr_from_bottom_px, hover_intensity

float sd_squircle(vec2 p, vec2 half_size, float r) {
    float rad = clamp(r, 1.0, min(half_size.x, half_size.y));
    vec2 q = abs(p) - (half_size - vec2(rad));
    vec2 pos_q = max(q, vec2(0.0));
    // Guard against pow(0.0, y), which is undefined in GLSL 1.50 / ES 3.00 on several drivers.
    float lp = 0.0;
    if (pos_q.x > 0.0 || pos_q.y > 0.0) {
        float px = (pos_q.x > 0.0) ? pow(pos_q.x, 3.2) : 0.0;
        float py = (pos_q.y > 0.0) ? pow(pos_q.y, 3.2) : 0.0;
        lp = pow(px + py, 1.0 / 3.2);
    }
    return lp + min(max(q.x, q.y), 0.0) - rad;
}

void main() {
    vec2 half_size = u_rect_px.zw * 0.5;
    vec2 center = u_rect_px.xy + half_size;
    vec2 p = gl_FragCoord.xy - center;
    float radius = clamp(u_params.x, 1.0, min(half_size.x, half_size.y));

    float sd = sd_squircle(p, half_size, radius);
    float edge_aa = 1.0 - smoothstep(-0.75, 0.75, sd);
    float alpha = edge_aa * u_params.w;
    if (alpha <= 0.001) {
        discard;
    }

    // Distance inward from the outer glass contour.
    float edge_dist = max(-sd, 0.0);
    float bezel = clamp(radius * 0.90, 9.0, 22.0);
    float dome = 1.0 - smoothstep(0.0, bezel, edge_dist);
    float dome_curve = dome * dome;

    // Outward 2D contour normal via cheap 2-sample central difference on the SDF.
    float eps = 1.0;
    vec2 grad = vec2(
        sd_squircle(p + vec2(eps, 0.0), half_size, radius) - sd_squircle(p - vec2(eps, 0.0), half_size, radius),
        sd_squircle(p + vec2(0.0, eps), half_size, radius) - sd_squircle(p - vec2(0.0, eps), half_size, radius)
    );
    float g_len = length(grad);
    vec2 n2 = (g_len > 1e-4) ? (grad / g_len) : vec2(0.0, 1.0);

    vec2 base_uv = gl_FragCoord.xy / max(u_screen_size, vec2(1.0));
    vec2 inv_screen = 1.0 / max(u_screen_size, vec2(1.0));

    // Curved bezel lens refraction bends background inward along the contour normal,
    // while the interior stays optically calm for sharp text legibility.
    vec2 refract_uv = clamp(base_uv - n2 * (dome_curve * u_params.y) * inv_screen, vec2(0.002), vec2(0.998));

    // Subtle 1.5 px RGB chromatic dispersion strictly on the curved rim.
    vec2 disp_uv = n2 * (dome_curve * 1.5) * inv_screen;
    vec3 sharp_rgb = vec3(
        texture(u_capture_tex, clamp(refract_uv + disp_uv, vec2(0.002), vec2(0.998))).r,
        texture(u_capture_tex, refract_uv).g,
        texture(u_capture_tex, clamp(refract_uv - disp_uv, vec2(0.002), vec2(0.998))).b
    );
    vec2 blur_uv = clamp(base_uv - n2 * (dome_curve * u_params.y * 0.45) * inv_screen, vec2(0.002), vec2(0.998));
    vec3 blur_rgb = texture(u_blur_tex, blur_uv).rgb;

    // Combine frosted interior blur with crisp optical refraction on the curved bezel.
    float frost_mix = clamp(u_params.z * (1.0 - dome * 0.42), 0.15, 0.96);
    vec3 glass_rgb = mix(sharp_rgb, blur_rgb, frost_mix);

    // Smoked glass body tint + subtle vertical depth shading.
    float ny = clamp((p.y + half_size.y) / max(u_rect_px.w, 1.0), 0.0, 1.0);
    vec3 tinted = mix(glass_rgb, u_tint.rgb, u_tint.a);
    tinted += vec3(0.045) * smoothstep(0.55, 1.0, ny) * (0.45 + 0.55 * dome);
    tinted *= 1.0 - 0.08 * smoothstep(0.45, 0.0, ny);

    // Fresnel specular rim highlight (top-left ambient light + gentle pointer hover reflection).
    vec2 light_dir = normalize(vec2(-0.58, 0.81));
    float dir_spec = max(dot(n2, light_dir), 0.0);
    float spec_term = (dir_spec > 0.0) ? pow(dir_spec, 1.6) : 0.0;
    float rim_band = exp(-edge_dist * 0.42);
    float outer_edge = smoothstep(2.2, 0.0, edge_dist);
    float rim_light = rim_band * (0.09 + 0.24 * spec_term) + outer_edge * 0.14;

    if (u_pointer_px.z > 0.001) {
        float dist_ptr = length(gl_FragCoord.xy - u_pointer_px.xy);
        float ptr_falloff = exp(-dist_ptr / max(min(u_rect_px.z, u_rect_px.w) * 1.15, 90.0));
        rim_light += ptr_falloff * (0.045 + 0.26 * rim_band) * u_pointer_px.z;
    }

    vec3 out_rgb = clamp(tinted + vec3(rim_light), 0.0, 1.0);
    // Premultiplied sRGB RGBA8 matching egui_glow 0.33.3 blend state.
    frag_color = vec4(out_rgb * alpha, alpha);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fbo_dimensions_respect_960x540_cap_and_vram_budget_even_at_4k() {
        let d_1280 = compute_fbo_dimensions([1280, 820]);
        assert!(d_1280.cap_w <= MAX_CAPTURE_W && d_1280.cap_h <= MAX_CAPTURE_H);
        assert_eq!(d_1280.cap_w % FBO_QUANTIZE_STEP, 0);
        assert_eq!(d_1280.cap_h % FBO_QUANTIZE_STEP, 0);
        assert!(d_1280.estimated_vram_bytes() < 2_000_000);

        let d_4k = compute_fbo_dimensions([3840, 2160]);
        assert!(d_4k.cap_w <= MAX_CAPTURE_W && d_4k.cap_h <= MAX_CAPTURE_H);
        assert!(d_4k.blur_a_w <= MAX_CAPTURE_W / 2 && d_4k.blur_a_h <= MAX_CAPTURE_H / 2);
        // Strictly under 2.85 MiB even at 4K HiDPI.
        assert!(d_4k.estimated_vram_bytes() <= 2_900_000);
    }

    #[test]
    fn fbo_quantization_prevents_per_pixel_reallocation_during_window_drag() {
        let a = compute_fbo_dimensions([1280, 820]);
        let b = compute_fbo_dimensions([1282, 822]);
        let c = compute_fbo_dimensions([1288, 826]);
        assert_eq!(a, b);
        assert_eq!(a, c);
    }

    #[test]
    fn shader_sources_contain_no_pre_330_layout_qualifiers() {
        for src in [
            FULLSCREEN_VERT_BODY,
            KAWASE_DOWN_FRAG_BODY,
            KAWASE_UP_FRAG_BODY,
            GLASS_FRAG_BODY,
        ] {
            assert!(
                !src.contains("layout("),
                "GLSL 150 shaders must not use layout(location=...) for macOS Core 3.2 compatibility"
            );
        }
    }

    #[test]
    fn theme_glass_eligibility_excludes_non_glass_themes() {
        use crate::config::ThemePreset;
        assert!(theme_supports_glass(ThemePreset::LiquidGlass));
        assert!(theme_supports_glass(ThemePreset::MidnightBlue));
        assert!(theme_supports_glass(ThemePreset::RosePine));
        assert!(!theme_supports_glass(ThemePreset::DeezerDark));
        assert!(!theme_supports_glass(ThemePreset::OledBlack));
        assert!(!theme_supports_glass(ThemePreset::FlatMinimal));
        assert!(!theme_supports_glass(ThemePreset::NordDark));
    }
}
