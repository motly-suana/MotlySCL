// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Dedicated 2-tier OpenGL Depth-of-Field blur renderer for distant Lyrics rows.
//!
//! Architecture & resource invariants:
//! - **Shared 2-FBO Transparent RGBA Dual Kawase** (NEVER per-row offscreen surfaces):
//!   - `blur_a`: half-res RGBA8 capped at `<= 480 × 512` (`<= 983,040 B`)
//!   - `blur_b`: quarter-res RGBA8 capped at `<= 240 × 256` (`<= 245,760 B`)
//!   - Total hard VRAM cap (FBOs + dynamic VBO/EBO): **`<= 1.25 MiB`** even on 4K HiDPI
//!     (`~0.50 MiB` on 1× desktop), and **`0 B` RAM & VRAM** when in Tray, on Cover/Library
//!     tabs, disabled, or Ultra-Lite.
//! - **2 Optical Depth Tiers** (matching Mochy Music / Apple Music depth-of-field):
//!   - **Far tier (`dist >= 2`)**: glyphs -> `blur_a` -> RGBA Kawase Down (`blur_b`) ->
//!     RGBA Kawase Up (`blur_a`) -> RGBA Kawase Up composite onto screen (~10–12 px optical blur).
//!   - **Near tier (`dist == 1`)**: glyphs -> `blur_a` -> RGBA Kawase Up composite directly
//!     onto screen (~3.5–5 px soft optical blur).
//!   - **Active tier (`dist == 0`) & manual scroll**: rendered 100% sharp via normal `egui`.
//! - **Zero Atlas Bleed & Zero Premultiplied Fringe**:
//!   - Glyph quads are first rendered 1:1 with standard bilinear font-atlas sampling onto a
//!     transparent `vec4(0)` FBO (`v_color * texture(u_font_tex, v_uv)`, matching `egui_glow`
//!     gamma premultiplied semantics). Kawase blur runs strictly on the transparent FBO across
//!     all 4 RGBA channels (`sum * 0.125`, `sum / 12.0`).
//! - **Cross-OS Safe**: OpenGL 3.2 Core (`#version 150`, macOS/Windows/Linux) & GLES 3.0
//!   (`#version 300 es`, Wayland/ANGLE) with zero `layout(location=...)` qualifiers, zero
//!   `pow(...)`, full GL state restoration, and automatic `0 B` fallback on legacy GL.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::epaint::Mesh;
use egui::{PaintCallback, PaintCallbackInfo, Painter, Rect, Shape, TextureId};
use glow::HasContext as _;

use crate::ui::glass_gl::{
    compile_and_link, create_rgba8_fbo, evaluate_unused_gpu, gpu_supported, resolve_glsl_header,
    restore_egui_callback_state, setup_egui_callback_pass, UnusedGpuAction, FULLSCREEN_VERT_BODY,
};

const MAX_HALF_W: u32 = 480;
const MAX_HALF_H: u32 = 512;
const MIN_HALF_SIDE: u32 = 64;
const FBO_QUANT: u32 = 32;
const VERTEX_STRIDE_BYTES: i32 = 20;
/// Hard per-tier GPU upload cap leaving total owned FBOs (`<= 1,228,800 B`) + VBO/EBO strictly
/// under `1.25 MiB` (`1,310,720 B`) even on pathological single-line lengths.
const MAX_MESH_UPLOAD_BYTES: usize = 81_920;

static BLUR_ENABLED: AtomicBool = AtomicBool::new(true);
static BLUR_GPU_OK: AtomicBool = AtomicBool::new(true);
static BLUR_FALLBACK_REPAINT: AtomicBool = AtomicBool::new(false);
static CURRENT_FRAME_ID: AtomicU64 = AtomicU64::new(0);
static ENGINE: OnceLock<Mutex<LyricsBlurEngine>> = OnceLock::new();

fn engine() -> &'static Mutex<LyricsBlurEngine> {
    ENGINE.get_or_init(|| Mutex::new(LyricsBlurEngine::default()))
}

/// Syncs whether the Lyrics Depth-of-Field blur shader is allowed to hold GPU resources.
/// Turning OFF causes `runner.rs` to reclaim FBOs, buffers, and programs on the next frame.
pub fn set_blur_enabled(enabled: bool) {
    BLUR_ENABLED.store(enabled, Ordering::Release);
}

/// Returns `true` when Lyrics Depth-of-Field blur is enabled and supported on the active GPU.
pub fn should_use_blur() -> bool {
    BLUR_ENABLED.load(Ordering::Acquire) && BLUR_GPU_OK.load(Ordering::Acquire) && gpu_supported()
}

/// Advances the monotonic painted-frame counter once per rendered frame in `runner.rs`.
pub fn begin_frame() -> u64 {
    CURRENT_FRAME_ID.fetch_add(1, Ordering::AcqRel) + 1
}

/// Returns `true` when the Lyrics blur engine currently owns any GPU FBOs, buffers, or shaders.
pub fn has_gpu_resources() -> bool {
    engine()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .gpu
        .is_some()
}

/// Evaluates idle Lyrics blur GPU reclamation against wall-clock `idle_delay`, freeing all
/// GPU objects cleanly when Lyrics has not drawn blurred rows for `idle_delay`.
pub fn poll_unused_gpu(
    gl: &glow::Context,
    current_frame: u64,
    now: Instant,
    idle_delay: Duration,
) -> (bool, Option<Instant>) {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    let has_gpu = guard.gpu.is_some();
    let last_drawn = guard.last_drawn_frame;
    match evaluate_unused_gpu(
        has_gpu,
        current_frame,
        last_drawn,
        &mut guard.unused_since,
        now,
        idle_delay,
    ) {
        UnusedGpuAction::None => (false, None),
        UnusedGpuAction::Pending(due) => (false, Some(due)),
        UnusedGpuAction::ReleaseNow => (guard.release_all_gpu(gl), None),
    }
}

/// Releases all OpenGL resources owned by the Lyrics blur renderer without calling `gl.finish()`
/// (the caller runs one consolidated `gl.finish()`).
pub fn release_gpu_resources(gl: &glow::Context) -> bool {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    guard.release_all_gpu(gl)
}

/// Consumes a one-shot repaint request set if the blur GPU callback fails on its first frame
/// so `runner.rs` immediately redraws sharp `egui` fallback lyrics even while paused.
pub fn take_fallback_repaint_needed() -> bool {
    BLUR_FALLBACK_REPAINT.swap(false, Ordering::AcqRel)
}

/// Drops cached Rust-side GL handles without issuing OpenGL delete calls (used only when
/// tearing down a GL context that could not be made current). Also clears transient failure
/// flags so a newly created replacement GL context can retry cleanly.
pub fn forget_gpu_resources() {
    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    guard.gpu = None;
    guard.failed = false;
    guard.last_drawn_frame = 0;
    guard.unused_since = None;
    BLUR_GPU_OK.store(true, Ordering::Release);
    BLUR_FALLBACK_REPAINT.store(false, Ordering::Release);
}

/// Quantized half-res (`blur_a`) and quarter-res (`blur_b`) FBO dimensions for the Lyrics column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LyricsFboDims {
    pub half_w: u32,
    pub half_h: u32,
    pub quarter_w: u32,
    pub quarter_h: u32,
}

/// Computes quantized 32px-aligned FBO dimensions capped at `480×544` + `240×272` (`<= 1.25 MiB`).
pub fn compute_lyrics_fbo_dims(viewport_px: [u32; 2]) -> LyricsFboDims {
    let quant = |raw: u32, max_side: u32| -> u32 {
        let half = (raw / 2).clamp(MIN_HALF_SIDE, max_side);
        let q = half.div_ceil(FBO_QUANT) * FBO_QUANT;
        q.clamp(MIN_HALF_SIDE, max_side)
    };
    let half_w = quant(viewport_px[0], MAX_HALF_W);
    let half_h = quant(viewport_px[1], MAX_HALF_H);
    let quarter_w = (half_w / 2).max(32);
    let quarter_h = (half_h / 2).max(32);
    LyricsFboDims {
        half_w,
        half_h,
        quarter_w,
        quarter_h,
    }
}

#[derive(Clone)]
struct PackedMeshBytes {
    vertices: Vec<u8>,
    indices: Vec<u8>,
    index_count: i32,
}

fn pack_mesh_bytes(mesh: &Mesh) -> Option<PackedMeshBytes> {
    if mesh.vertices.is_empty() || mesh.indices.is_empty() || !mesh.is_valid() {
        return None;
    }
    let index_count = i32::try_from(mesh.indices.len()).ok()?;
    let mut vertices = Vec::with_capacity(mesh.vertices.len() * (VERTEX_STRIDE_BYTES as usize));
    for v in &mesh.vertices {
        vertices.extend_from_slice(&v.pos.x.to_ne_bytes());
        vertices.extend_from_slice(&v.pos.y.to_ne_bytes());
        vertices.extend_from_slice(&v.uv.x.to_ne_bytes());
        vertices.extend_from_slice(&v.uv.y.to_ne_bytes());
        vertices.extend_from_slice(&v.color.to_array());
    }
    let mut indices = Vec::with_capacity(mesh.indices.len() * 4);
    for &idx in &mesh.indices {
        indices.extend_from_slice(&idx.to_ne_bytes());
    }
    Some(PackedMeshBytes {
        vertices,
        indices,
        index_count,
    })
}

/// Schedules a single GPU `PaintCallback` that renders and optically blurs near (`dist == 1`)
/// and far (`dist >= 2`) lyric meshes into transparent half/quarter-res FBOs and composites
/// them back onto `viewport` with premultiplied alpha.
///
/// Returns `true` when scheduled on GPU; returns `false` if GPU blur is disabled/unsupported
/// or both meshes are empty so the caller can fall back cleanly to sharp `egui` drawing.
pub fn paint_lyrics_blur(
    painter: &Painter,
    viewport: Rect,
    near_mesh: Option<&Mesh>,
    far_mesh: Option<&Mesh>,
    blur_strength: f32,
    opacity: f32,
) -> bool {
    if !should_use_blur() || !viewport.is_positive() || blur_strength <= 0.02 || opacity <= 0.004 {
        return false;
    }
    let near = near_mesh.and_then(pack_mesh_bytes);
    let far = far_mesh.and_then(pack_mesh_bytes);
    if near.is_none() && far.is_none() {
        return false;
    }
    let total_upload_bytes = near
        .as_ref()
        .map_or(0, |p| p.vertices.len() + p.indices.len())
        + far
            .as_ref()
            .map_or(0, |p| p.vertices.len() + p.indices.len());
    if total_upload_bytes > MAX_MESH_UPLOAD_BYTES {
        return false;
    }

    let strength = blur_strength.clamp(0.0, 1.0);
    let alpha = opacity.clamp(0.0, 1.0);

    let cb = egui_glow::CallbackFn::new(move |info, painter_gl| {
        execute_lyrics_blur(
            &info,
            painter_gl,
            near.as_ref(),
            far.as_ref(),
            strength,
            alpha,
        );
    });
    painter.add(Shape::Callback(PaintCallback {
        rect: viewport,
        callback: Arc::new(cb),
    }));
    true
}

#[derive(Default)]
struct LyricsBlurEngine {
    gpu: Option<LyricsBlurGpu>,
    failed: bool,
    last_drawn_frame: u64,
    unused_since: Option<Instant>,
}

impl LyricsBlurEngine {
    fn release_all_gpu(&mut self, gl: &glow::Context) -> bool {
        self.unused_since = None;
        self.last_drawn_frame = 0;
        if let Some(gpu) = self.gpu.take() {
            unsafe {
                gpu.destroy(gl);
            }
            return true;
        }
        false
    }
}

struct GlyphProgram {
    program: glow::Program,
    u_vp_rect: Option<glow::UniformLocation>,
    u_font_tex: Option<glow::UniformLocation>,
    a_pos: u32,
    a_uv: u32,
    a_color: u32,
}

struct KawaseProgram {
    program: glow::Program,
    u_tex: Option<glow::UniformLocation>,
    u_texel_size: Option<glow::UniformLocation>,
    u_offset: Option<glow::UniformLocation>,
    u_opacity: Option<glow::UniformLocation>,
}

struct FboPair {
    dims: LyricsFboDims,
    half_fbo: glow::Framebuffer,
    half_tex: glow::Texture,
    quarter_fbo: glow::Framebuffer,
    quarter_tex: glow::Texture,
}

impl FboPair {
    unsafe fn destroy(self, gl: &glow::Context) {
        gl.delete_framebuffer(self.half_fbo);
        gl.delete_texture(self.half_tex);
        gl.delete_framebuffer(self.quarter_fbo);
        gl.delete_texture(self.quarter_tex);
    }
}

struct LyricsBlurGpu {
    glyph_prog: GlyphProgram,
    down_prog: KawaseProgram,
    up_prog: KawaseProgram,
    glyph_vao: glow::VertexArray,
    fs_vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    fbos: Option<FboPair>,
}

impl LyricsBlurGpu {
    unsafe fn create(gl: &glow::Context) -> Result<Self, String> {
        let header = resolve_glsl_header(gl)
            .ok_or_else(|| "GL < 3.2 / GLES < 3.0 unsupported".to_owned())?;

        let glyph_program = compile_and_link(gl, header, GLYPH_VERT_BODY, GLYPH_FRAG_BODY)?;
        let (a_pos, a_uv, a_color) = match (
            gl.get_attrib_location(glyph_program, "a_pos"),
            gl.get_attrib_location(glyph_program, "a_uv"),
            gl.get_attrib_location(glyph_program, "a_color"),
        ) {
            (Some(p), Some(u), Some(c)) => (p, u, c),
            _ => {
                gl.delete_program(glyph_program);
                return Err("missing glyph vertex attribute location".to_owned());
            }
        };
        let glyph_prog = GlyphProgram {
            u_vp_rect: gl.get_uniform_location(glyph_program, "u_vp_rect"),
            u_font_tex: gl.get_uniform_location(glyph_program, "u_font_tex"),
            program: glyph_program,
            a_pos,
            a_uv,
            a_color,
        };

        let down_program =
            match compile_and_link(gl, header, FULLSCREEN_VERT_BODY, KAWASE_RGBA_DOWN_FRAG) {
                Ok(p) => p,
                Err(e) => {
                    gl.delete_program(glyph_prog.program);
                    return Err(e);
                }
            };
        let down_prog = KawaseProgram {
            u_tex: gl.get_uniform_location(down_program, "u_tex"),
            u_texel_size: gl.get_uniform_location(down_program, "u_texel_size"),
            u_offset: gl.get_uniform_location(down_program, "u_offset"),
            u_opacity: None,
            program: down_program,
        };

        let up_program =
            match compile_and_link(gl, header, FULLSCREEN_VERT_BODY, KAWASE_RGBA_UP_FRAG) {
                Ok(p) => p,
                Err(e) => {
                    gl.delete_program(glyph_prog.program);
                    gl.delete_program(down_prog.program);
                    return Err(e);
                }
            };
        let up_prog = KawaseProgram {
            u_tex: gl.get_uniform_location(up_program, "u_tex"),
            u_texel_size: gl.get_uniform_location(up_program, "u_texel_size"),
            u_offset: gl.get_uniform_location(up_program, "u_offset"),
            u_opacity: gl.get_uniform_location(up_program, "u_opacity"),
            program: up_program,
        };

        let glyph_vao = match gl.create_vertex_array() {
            Ok(v) => v,
            Err(e) => {
                gl.delete_program(glyph_prog.program);
                gl.delete_program(down_prog.program);
                gl.delete_program(up_prog.program);
                return Err(e);
            }
        };
        let fs_vao = match gl.create_vertex_array() {
            Ok(v) => v,
            Err(e) => {
                gl.delete_vertex_array(glyph_vao);
                gl.delete_program(glyph_prog.program);
                gl.delete_program(down_prog.program);
                gl.delete_program(up_prog.program);
                return Err(e);
            }
        };
        let vbo = match gl.create_buffer() {
            Ok(b) => b,
            Err(e) => {
                gl.delete_vertex_array(fs_vao);
                gl.delete_vertex_array(glyph_vao);
                gl.delete_program(glyph_prog.program);
                gl.delete_program(down_prog.program);
                gl.delete_program(up_prog.program);
                return Err(e);
            }
        };
        let ebo = match gl.create_buffer() {
            Ok(b) => b,
            Err(e) => {
                gl.delete_buffer(vbo);
                gl.delete_vertex_array(fs_vao);
                gl.delete_vertex_array(glyph_vao);
                gl.delete_program(glyph_prog.program);
                gl.delete_program(down_prog.program);
                gl.delete_program(up_prog.program);
                return Err(e);
            }
        };

        gl.bind_vertex_array(Some(glyph_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
        gl.enable_vertex_attrib_array(glyph_prog.a_pos);
        gl.vertex_attrib_pointer_f32(
            glyph_prog.a_pos,
            2,
            glow::FLOAT,
            false,
            VERTEX_STRIDE_BYTES,
            0,
        );
        gl.enable_vertex_attrib_array(glyph_prog.a_uv);
        gl.vertex_attrib_pointer_f32(
            glyph_prog.a_uv,
            2,
            glow::FLOAT,
            false,
            VERTEX_STRIDE_BYTES,
            8,
        );
        gl.enable_vertex_attrib_array(glyph_prog.a_color);
        gl.vertex_attrib_pointer_f32(
            glyph_prog.a_color,
            4,
            glow::UNSIGNED_BYTE,
            true,
            VERTEX_STRIDE_BYTES,
            16,
        );
        // Unbind VAO BEFORE unbinding buffers so `glyph_vao` retains its EBO binding!
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);

        Ok(Self {
            glyph_prog,
            down_prog,
            up_prog,
            glyph_vao,
            fs_vao,
            vbo,
            ebo,
            fbos: None,
        })
    }

    unsafe fn ensure_fbos(
        &mut self,
        gl: &glow::Context,
        dims: LyricsFboDims,
    ) -> Result<&FboPair, String> {
        let needs_alloc = self.fbos.as_ref().is_none_or(|pair| pair.dims != dims);
        if needs_alloc {
            if let Some(old) = self.fbos.take() {
                old.destroy(gl);
            }
            let (half_fbo, half_tex) = create_rgba8_fbo(gl, dims.half_w, dims.half_h)?;
            let (quarter_fbo, quarter_tex) =
                match create_rgba8_fbo(gl, dims.quarter_w, dims.quarter_h) {
                    Ok(pair) => pair,
                    Err(e) => {
                        gl.delete_framebuffer(half_fbo);
                        gl.delete_texture(half_tex);
                        return Err(e);
                    }
                };
            self.fbos = Some(FboPair {
                dims,
                half_fbo,
                half_tex,
                quarter_fbo,
                quarter_tex,
            });
        }
        self.fbos
            .as_ref()
            .ok_or_else(|| "missing lyrics blur FBO pair".to_owned())
    }

    unsafe fn destroy(self, gl: &glow::Context) {
        if let Some(fbos) = self.fbos {
            fbos.destroy(gl);
        }
        gl.delete_buffer(self.ebo);
        gl.delete_buffer(self.vbo);
        gl.delete_vertex_array(self.fs_vao);
        gl.delete_vertex_array(self.glyph_vao);
        gl.delete_program(self.up_prog.program);
        gl.delete_program(self.down_prog.program);
        gl.delete_program(self.glyph_prog.program);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn render_glyphs_to_half_fbo(
    gl: &glow::Context,
    gpu: &LyricsBlurGpu,
    fbo: glow::Framebuffer,
    dims: LyricsFboDims,
    vp_rect: Rect,
    font_tex: glow::Texture,
    mesh: &PackedMeshBytes,
) {
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.disable(glow::SCISSOR_TEST);
    gl.viewport(0, 0, dims.half_w as i32, dims.half_h as i32);
    gl.clear_color(0.0, 0.0, 0.0, 0.0);
    gl.clear(glow::COLOR_BUFFER_BIT);

    gl.enable(glow::BLEND);
    gl.blend_equation_separate(glow::FUNC_ADD, glow::FUNC_ADD);
    gl.blend_func_separate(
        glow::ONE,
        glow::ONE_MINUS_SRC_ALPHA,
        glow::ONE,
        glow::ONE_MINUS_SRC_ALPHA,
    );

    gl.use_program(Some(gpu.glyph_prog.program));
    gl.uniform_4_f32(
        gpu.glyph_prog.u_vp_rect.as_ref(),
        vp_rect.min.x,
        vp_rect.min.y,
        vp_rect.width().max(1.0),
        vp_rect.height().max(1.0),
    );
    gl.active_texture(glow::TEXTURE0);
    gl.bind_texture(glow::TEXTURE_2D, Some(font_tex));
    gl.uniform_1_i32(gpu.glyph_prog.u_font_tex.as_ref(), 0);

    gl.bind_vertex_array(Some(gpu.glyph_vao));
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(gpu.vbo));
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &mesh.vertices, glow::STREAM_DRAW);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(gpu.ebo));
    gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &mesh.indices, glow::STREAM_DRAW);

    gl.draw_elements(glow::TRIANGLES, mesh.index_count, glow::UNSIGNED_INT, 0);

    gl.bind_vertex_array(None);
    gl.bind_buffer(glow::ARRAY_BUFFER, None);
    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
}

#[allow(clippy::too_many_arguments)]
unsafe fn run_kawase_pass(
    gl: &glow::Context,
    fs_vao: glow::VertexArray,
    prog: &KawaseProgram,
    src_tex: glow::Texture,
    src_w: u32,
    src_h: u32,
    offset: f32,
    opacity: f32,
) {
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
    if let Some(loc) = prog.u_opacity.as_ref() {
        gl.uniform_1_f32(Some(loc), opacity);
    }
    gl.bind_vertex_array(Some(fs_vao));
    gl.draw_arrays(glow::TRIANGLES, 0, 3);
    gl.bind_vertex_array(None);
}

fn execute_lyrics_blur(
    info: &PaintCallbackInfo,
    painter_gl: &egui_glow::Painter,
    near: Option<&PackedMeshBytes>,
    far: Option<&PackedMeshBytes>,
    blur_strength: f32,
    opacity: f32,
) {
    let gl = painter_gl.gl();
    let Some(font_tex) = painter_gl.texture(TextureId::default()) else {
        BLUR_FALLBACK_REPAINT.store(true, Ordering::Release);
        return;
    };
    let vp_px = info.viewport_in_pixels();
    if vp_px.width_px <= 0 || vp_px.height_px <= 0 {
        return;
    }
    let dims = compute_lyrics_fbo_dims([vp_px.width_px as u32, vp_px.height_px as u32]);
    let target_fbo = painter_gl.intermediate_fbo();

    let mut guard = engine().lock().unwrap_or_else(|e| e.into_inner());
    if guard.failed {
        return;
    }
    if guard.gpu.is_none() {
        match unsafe { LyricsBlurGpu::create(gl) } {
            Ok(gpu) => guard.gpu = Some(gpu),
            Err(_) => {
                guard.failed = true;
                BLUR_GPU_OK.store(false, Ordering::Release);
                BLUR_FALLBACK_REPAINT.store(true, Ordering::Release);
                unsafe {
                    restore_egui_callback_state(gl, target_fbo);
                }
                return;
            }
        }
    }

    let fbos = {
        let Some(gpu) = guard.gpu.as_mut() else {
            return;
        };
        unsafe { gpu.ensure_fbos(gl, dims) }.map(|pair| {
            (
                pair.dims,
                pair.half_fbo,
                pair.half_tex,
                pair.quarter_fbo,
                pair.quarter_tex,
            )
        })
    };
    let (dims, half_fbo, half_tex, quarter_fbo, quarter_tex) = match fbos {
        Ok(vals) => vals,
        Err(_) => {
            guard.release_all_gpu(gl);
            guard.failed = true;
            BLUR_GPU_OK.store(false, Ordering::Release);
            BLUR_FALLBACK_REPAINT.store(true, Ordering::Release);
            unsafe {
                restore_egui_callback_state(gl, target_fbo);
            }
            return;
        }
    };
    let Some(gpu) = guard.gpu.as_ref() else {
        return;
    };

    unsafe {
        // Tier 2 (Far rows, dist >= 2): glyphs -> half_fbo -> Kawase Down -> quarter_fbo
        // -> Kawase Up -> half_fbo -> Kawase Up directly onto target screen (~10–12 px blur).
        if let Some(far_mesh) = far {
            render_glyphs_to_half_fbo(gl, gpu, half_fbo, dims, info.viewport, font_tex, far_mesh);

            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);

            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(quarter_fbo));
            gl.viewport(0, 0, dims.quarter_w as i32, dims.quarter_h as i32);
            run_kawase_pass(
                gl,
                gpu.fs_vao,
                &gpu.down_prog,
                half_tex,
                dims.half_w,
                dims.half_h,
                1.45 * blur_strength,
                1.0,
            );

            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(half_fbo));
            gl.viewport(0, 0, dims.half_w as i32, dims.half_h as i32);
            run_kawase_pass(
                gl,
                gpu.fs_vao,
                &gpu.up_prog,
                quarter_tex,
                dims.quarter_w,
                dims.quarter_h,
                1.40 * blur_strength,
                1.0,
            );

            let _ = setup_egui_callback_pass(gl, info, target_fbo);
            run_kawase_pass(
                gl,
                gpu.fs_vao,
                &gpu.up_prog,
                half_tex,
                dims.half_w,
                dims.half_h,
                1.15 * blur_strength,
                opacity,
            );
        }

        // Tier 1 (Near rows, dist == 1): glyphs -> half_fbo -> soft Kawase Up directly onto
        // target screen (~3.5–5 px silky optical blur, only 2 draw calls).
        if let Some(near_mesh) = near {
            render_glyphs_to_half_fbo(gl, gpu, half_fbo, dims, info.viewport, font_tex, near_mesh);

            let _ = setup_egui_callback_pass(gl, info, target_fbo);
            run_kawase_pass(
                gl,
                gpu.fs_vao,
                &gpu.up_prog,
                half_tex,
                dims.half_w,
                dims.half_h,
                0.85 * blur_strength,
                opacity,
            );
        }

        restore_egui_callback_state(gl, target_fbo);
    }

    guard.last_drawn_frame = CURRENT_FRAME_ID.load(Ordering::Acquire);
    guard.unused_since = None;
}

const GLYPH_VERT_BODY: &str = r#"
in vec2 a_pos;
in vec2 a_uv;
in vec4 a_color;
out vec2 v_uv;
out vec4 v_color;
uniform vec4 u_vp_rect;

void main() {
    float nx = ((a_pos.x - u_vp_rect.x) / u_vp_rect.z) * 2.0 - 1.0;
    float ny = 1.0 - ((a_pos.y - u_vp_rect.y) / u_vp_rect.w) * 2.0;
    gl_Position = vec4(nx, ny, 0.0, 1.0);
    v_uv = a_uv;
    v_color = a_color;
}
"#;

const GLYPH_FRAG_BODY: &str = r#"
in vec2 v_uv;
in vec4 v_color;
out vec4 frag_color;
uniform sampler2D u_font_tex;

void main() {
    frag_color = v_color * texture(u_font_tex, v_uv);
}
"#;

// 4-channel premultiplied RGBA Dual Kawase Downsample with transparent DECAL bounds
// (eliminates CLAMP_TO_EDGE streaks at viewport edges across GL 3.2 Core & GLES 3.0).
const KAWASE_RGBA_DOWN_FRAG: &str = r#"
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform vec2 u_texel_size;
uniform float u_offset;

vec4 sample_decal(vec2 uv) {
    float mask = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0);
    return texture(u_tex, clamp(uv, vec2(0.0), vec2(1.0))) * mask;
}

void main() {
    vec2 o = u_texel_size * u_offset;
    vec4 sum = sample_decal(v_uv) * 4.0;
    sum += sample_decal(v_uv - o);
    sum += sample_decal(v_uv + o);
    sum += sample_decal(v_uv + vec2(o.x, -o.y));
    sum += sample_decal(v_uv - vec2(o.x, -o.y));
    frag_color = sum * 0.125;
}
"#;

// 4-channel premultiplied RGBA Dual Kawase Upsample with DECAL bounds & final-pass opacity.
const KAWASE_RGBA_UP_FRAG: &str = r#"
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform vec2 u_texel_size;
uniform float u_offset;
uniform float u_opacity;

vec4 sample_decal(vec2 uv) {
    float mask = step(0.0, uv.x) * step(uv.x, 1.0) * step(0.0, uv.y) * step(uv.y, 1.0);
    return texture(u_tex, clamp(uv, vec2(0.0), vec2(1.0))) * mask;
}

void main() {
    vec2 o = u_texel_size * u_offset;
    vec4 sum = vec4(0.0);
    sum += sample_decal(v_uv + vec2(-o.x * 2.0, 0.0));
    sum += sample_decal(v_uv + vec2(-o.x, o.y)) * 2.0;
    sum += sample_decal(v_uv + vec2(0.0, o.y * 2.0));
    sum += sample_decal(v_uv + vec2(o.x, o.y)) * 2.0;
    sum += sample_decal(v_uv + vec2(o.x * 2.0, 0.0));
    sum += sample_decal(v_uv + vec2(o.x, -o.y)) * 2.0;
    sum += sample_decal(v_uv + vec2(0.0, -o.y * 2.0));
    sum += sample_decal(v_uv + vec2(-o.x, -o.y)) * 2.0;
    frag_color = (sum / 12.0) * u_opacity;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::Vertex;
    use egui::{pos2, Color32};

    #[test]
    fn fbo_dimensions_respect_hard_vram_cap_and_32px_quantization() {
        // 4K HiDPI lyrics column (1600×2000 physical px) stays capped at <= 1.25 MiB total
        let hi = compute_lyrics_fbo_dims([1600, 2000]);
        assert_eq!(hi.half_w, MAX_HALF_W);
        assert_eq!(hi.half_h, MAX_HALF_H);
        assert_eq!(hi.quarter_w, MAX_HALF_W / 2);
        assert_eq!(hi.quarter_h, MAX_HALF_H / 2);
        let total_vram = (hi.half_w * hi.half_h + hi.quarter_w * hi.quarter_h) * 4;
        assert!(
            total_vram <= 1_230_000,
            "lyrics blur FBO VRAM must leave >= 80 KiB headroom under 1.25 MiB for VBO/EBO, got {total_vram} B"
        );

        // Standard 1× lyrics column (600×700 px) uses ~0.55 MiB quantized to 32px steps
        let std = compute_lyrics_fbo_dims([600, 700]);
        assert_eq!(std.half_w % FBO_QUANT, 0);
        assert_eq!(std.half_h % FBO_QUANT, 0);
        assert!(std.half_w >= 300 && std.half_w <= 320);
        assert!(std.half_h >= 350 && std.half_h <= 352);

        // Tiny / degenerate viewport clamps safely to minimum side
        let tiny = compute_lyrics_fbo_dims([0, 12]);
        assert_eq!(tiny.half_w, MIN_HALF_SIDE);
        assert_eq!(tiny.half_h, MIN_HALF_SIDE);
        assert_eq!(tiny.quarter_w, MIN_HALF_SIDE / 2);
    }

    #[test]
    fn pack_mesh_bytes_serializes_exact_20_byte_vertices_and_rejects_invalid_meshes() {
        let empty = Mesh::with_texture(TextureId::default());
        assert!(pack_mesh_bytes(&empty).is_none());

        let mut valid = Mesh::with_texture(TextureId::default());
        valid.vertices.extend_from_slice(&[
            Vertex {
                pos: pos2(10.0, 20.0),
                uv: pos2(0.1, 0.2),
                color: Color32::from_rgba_premultiplied(200, 200, 200, 200),
            },
            Vertex {
                pos: pos2(30.0, 20.0),
                uv: pos2(0.5, 0.2),
                color: Color32::WHITE,
            },
            Vertex {
                pos: pos2(10.0, 40.0),
                uv: pos2(0.1, 0.8),
                color: Color32::WHITE,
            },
        ]);
        valid.indices.extend_from_slice(&[0, 1, 2]);
        let packed = pack_mesh_bytes(&valid).expect("valid triangle packs cleanly");
        assert_eq!(packed.vertices.len(), 3 * (VERTEX_STRIDE_BYTES as usize));
        assert_eq!(packed.indices.len(), 3 * 4);
        assert_eq!(packed.index_count, 3);

        // Oversized mesh (> MAX_MESH_UPLOAD_BYTES) is rejected cleanly before GPU upload
        let mut huge = Mesh::with_texture(TextureId::default());
        for quad in 0..900u32 {
            let base = quad * 4;
            let x = quad as f32;
            huge.vertices.extend_from_slice(&[
                Vertex {
                    pos: pos2(x, 0.0),
                    uv: pos2(0.0, 0.0),
                    color: Color32::WHITE,
                },
                Vertex {
                    pos: pos2(x + 1.0, 0.0),
                    uv: pos2(1.0, 0.0),
                    color: Color32::WHITE,
                },
                Vertex {
                    pos: pos2(x, 1.0),
                    uv: pos2(0.0, 1.0),
                    color: Color32::WHITE,
                },
                Vertex {
                    pos: pos2(x + 1.0, 1.0),
                    uv: pos2(1.0, 1.0),
                    color: Color32::WHITE,
                },
            ]);
            huge.indices.extend_from_slice(&[
                base,
                base + 1,
                base + 2,
                base + 2,
                base + 1,
                base + 3,
            ]);
        }
        let huge_packed = pack_mesh_bytes(&huge).expect("valid large mesh packs");
        assert!(huge_packed.vertices.len() + huge_packed.indices.len() > MAX_MESH_UPLOAD_BYTES);
    }
}
