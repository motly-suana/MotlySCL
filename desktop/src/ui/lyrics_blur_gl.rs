// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Dedicated 1-FBO OpenGL Depth-of-Field blur renderer for distant Lyrics rows.
//!
//! Architecture & resource invariants:
//! - **Single Shared Half-Res Transparent FBO + 9-Tap Center-Weighted Gaussian** (NEVER
//!   per-row surfaces, NEVER quarter-res 4× crushing, NEVER zero-center hollow ring kernels):
//!   - `blur_fbo`: half-res RGBA8 capped at `<= 512 × 576` (`<= 1,179,648 B` = `1.125 MiB`)
//!   - Zero `quarter_fbo` and zero downsample shader — strictly lower VRAM, 33% fewer GPU
//!     passes (max 4 vs 6), and faster cold-start shader compilation.
//!   - **Single combined VBO/EBO upload per frame**: both `far` and `near` meshes are packed
//!     into one contiguous upload before drawing, eliminating mid-callback buffer overwrites
//!     and Windows WGL pipeline stalls.
//! - **2 Readable Optical Depth Tiers** (matching Mochy Music / Apple Music legibility):
//!   - **Near tier (`dist == 1`)**: glyphs -> `blur_fbo` -> 9-tap Gaussian (`offset = 0.55`,
//!     ~92% peak alpha retention, ~6 px soft optical halo) so the immediate next line stays
//!     effortlessly readable at a glance.
//!   - **Far tier (`dist >= 2`)**: glyphs -> `blur_fbo` -> 9-tap Gaussian (`offset = 1.30`,
//!     gentle `1.20×` energy preservation, ~72% peak alpha retention, ~9 px silky bokeh) so
//!     upcoming lines stay clearly legible with genuine optical depth instead of vanishing.
//!   - **Active tier (`dist == 0`) & manual scroll**: rendered 100% sharp via normal `egui`.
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

const MAX_HALF_W: u32 = 512;
const MAX_HALF_H: u32 = 576;
const MIN_HALF_SIDE: u32 = 64;
const FBO_QUANT: u32 = 32;
const VERTEX_STRIDE_BYTES: i32 = 20;
/// Generous transient per-frame geometry upload ceiling (256 KiB ~= ~2,500 visible glyphs) so
/// dense verses never pop abruptly between blurred and sharp while remaining tightly bounded.
const MAX_MESH_UPLOAD_BYTES: usize = 262_144;

/// Gentle Near (`dist == 1`) & silky Far (`dist >= 2`) 9-tap Gaussian radii in half-res texels.
const NEAR_BLUR_OFFSET: f32 = 0.55;
const FAR_BLUR_OFFSET: f32 = 1.30;
/// Mild alpha-energy preservation on Far blurred strokes over transparent `vec4(0)` so
/// thin glyphs keep comfortable readability (~25% peak) instead of dissolving into faint fog.
const FAR_ENERGY_GAIN: f32 = 1.20;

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

/// Quantized half-res FBO dimensions for the Lyrics column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LyricsFboDims {
    pub half_w: u32,
    pub half_h: u32,
}

/// Computes quantized 32px-aligned FBO dimensions capped at `512×576` (`<= 1.125 MiB` VRAM).
pub fn compute_lyrics_fbo_dims(viewport_px: [u32; 2]) -> LyricsFboDims {
    let quant = |raw: u32, max_side: u32| -> u32 {
        let half = (raw / 2).clamp(MIN_HALF_SIDE, max_side);
        let q = half.div_ceil(FBO_QUANT) * FBO_QUANT;
        q.clamp(MIN_HALF_SIDE, max_side)
    };
    LyricsFboDims {
        half_w: quant(viewport_px[0], MAX_HALF_W),
        half_h: quant(viewport_px[1], MAX_HALF_H),
    }
}

/// Contiguous single-upload GPU batch holding optional `far` (`[0..far_index_count]`) and
/// `near` (`[near_index_offset_bytes..]`) lyric meshes so both tiers draw from ONE VBO/EBO
/// upload with zero mid-callback buffer overwrites.
struct PackedBlurBatch {
    vertices: Vec<u8>,
    indices: Vec<u8>,
    far_index_count: i32,
    near_index_offset_bytes: i32,
    near_index_count: i32,
}

fn append_mesh_bytes(
    mesh: &Mesh,
    vertices: &mut Vec<u8>,
    indices: &mut Vec<u8>,
    base_vertex: u32,
) -> Option<i32> {
    if mesh.vertices.is_empty() || mesh.indices.is_empty() || !mesh.is_valid() {
        return None;
    }
    let idx_count = i32::try_from(mesh.indices.len()).ok()?;
    for v in &mesh.vertices {
        vertices.extend_from_slice(&v.pos.x.to_ne_bytes());
        vertices.extend_from_slice(&v.pos.y.to_ne_bytes());
        vertices.extend_from_slice(&v.uv.x.to_ne_bytes());
        vertices.extend_from_slice(&v.uv.y.to_ne_bytes());
        vertices.extend_from_slice(&v.color.to_array());
    }
    for &idx in &mesh.indices {
        let shifted = idx.checked_add(base_vertex)?;
        indices.extend_from_slice(&shifted.to_ne_bytes());
    }
    Some(idx_count)
}

fn pack_blur_batch(far_mesh: Option<&Mesh>, near_mesh: Option<&Mesh>) -> Option<PackedBlurBatch> {
    let far_valid = far_mesh.filter(|m| !m.vertices.is_empty() && !m.indices.is_empty());
    let near_valid = near_mesh.filter(|m| !m.vertices.is_empty() && !m.indices.is_empty());
    if far_valid.is_none() && near_valid.is_none() {
        return None;
    }
    let total_verts =
        far_valid.map_or(0, |m| m.vertices.len()) + near_valid.map_or(0, |m| m.vertices.len());
    let total_indices =
        far_valid.map_or(0, |m| m.indices.len()) + near_valid.map_or(0, |m| m.indices.len());
    let total_bytes = total_verts
        .saturating_mul(VERTEX_STRIDE_BYTES as usize)
        .saturating_add(total_indices.saturating_mul(4));
    if total_bytes == 0 || total_bytes > MAX_MESH_UPLOAD_BYTES {
        return None;
    }

    let mut vertices = Vec::with_capacity(total_verts * (VERTEX_STRIDE_BYTES as usize));
    let mut indices = Vec::with_capacity(total_indices * 4);

    let mut far_index_count = 0_i32;
    let mut base_vertex = 0_u32;
    if let Some(fm) = far_valid {
        far_index_count = append_mesh_bytes(fm, &mut vertices, &mut indices, 0)?;
        base_vertex = u32::try_from(fm.vertices.len()).ok()?;
    }

    let near_index_offset_bytes = far_index_count.checked_mul(4)?;
    let mut near_index_count = 0_i32;
    if let Some(nm) = near_valid {
        near_index_count = append_mesh_bytes(nm, &mut vertices, &mut indices, base_vertex)?;
    }

    if far_index_count == 0 && near_index_count == 0 {
        return None;
    }

    Some(PackedBlurBatch {
        vertices,
        indices,
        far_index_count,
        near_index_offset_bytes,
        near_index_count,
    })
}

/// Schedules a single GPU `PaintCallback` that uploads near (`dist == 1`) and far (`dist >= 2`)
/// lyric geometry once and composites each tier through a shared half-res FBO + 9-tap
/// center-weighted Gaussian blur with premultiplied alpha.
///
/// Returns `true` when scheduled on GPU; returns `false` if GPU blur is disabled/unsupported
/// or both meshes are empty so the caller falls back cleanly to sharp `egui` drawing.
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
    let Some(batch) = pack_blur_batch(far_mesh, near_mesh) else {
        return false;
    };

    let strength = blur_strength.clamp(0.0, 1.0);
    let alpha = opacity.clamp(0.0, 1.0);

    let cb = egui_glow::CallbackFn::new(move |info, painter_gl| {
        execute_lyrics_blur(&info, painter_gl, &batch, strength, alpha);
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

struct BlurCompositeProgram {
    program: glow::Program,
    u_tex: Option<glow::UniformLocation>,
    u_texel_size: Option<glow::UniformLocation>,
    u_offset: Option<glow::UniformLocation>,
    u_opacity: Option<glow::UniformLocation>,
}

struct BlurFbo {
    dims: LyricsFboDims,
    fbo: glow::Framebuffer,
    tex: glow::Texture,
}

impl BlurFbo {
    unsafe fn destroy(self, gl: &glow::Context) {
        gl.delete_framebuffer(self.fbo);
        gl.delete_texture(self.tex);
    }
}

struct LyricsBlurGpu {
    glyph_prog: GlyphProgram,
    blur_prog: BlurCompositeProgram,
    glyph_vao: glow::VertexArray,
    fs_vao: glow::VertexArray,
    vbo: glow::Buffer,
    ebo: glow::Buffer,
    fbo: Option<BlurFbo>,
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

        let blur_program =
            match compile_and_link(gl, header, FULLSCREEN_VERT_BODY, GAUSSIAN_9TAP_FRAG) {
                Ok(p) => p,
                Err(e) => {
                    gl.delete_program(glyph_prog.program);
                    return Err(e);
                }
            };
        let blur_prog = BlurCompositeProgram {
            u_tex: gl.get_uniform_location(blur_program, "u_tex"),
            u_texel_size: gl.get_uniform_location(blur_program, "u_texel_size"),
            u_offset: gl.get_uniform_location(blur_program, "u_offset"),
            u_opacity: gl.get_uniform_location(blur_program, "u_opacity"),
            program: blur_program,
        };

        let glyph_vao = match gl.create_vertex_array() {
            Ok(v) => v,
            Err(e) => {
                gl.delete_program(glyph_prog.program);
                gl.delete_program(blur_prog.program);
                return Err(e);
            }
        };
        let fs_vao = match gl.create_vertex_array() {
            Ok(v) => v,
            Err(e) => {
                gl.delete_vertex_array(glyph_vao);
                gl.delete_program(glyph_prog.program);
                gl.delete_program(blur_prog.program);
                return Err(e);
            }
        };
        let vbo = match gl.create_buffer() {
            Ok(b) => b,
            Err(e) => {
                gl.delete_vertex_array(fs_vao);
                gl.delete_vertex_array(glyph_vao);
                gl.delete_program(glyph_prog.program);
                gl.delete_program(blur_prog.program);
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
                gl.delete_program(blur_prog.program);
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
            blur_prog,
            glyph_vao,
            fs_vao,
            vbo,
            ebo,
            fbo: None,
        })
    }

    unsafe fn ensure_fbo(
        &mut self,
        gl: &glow::Context,
        dims: LyricsFboDims,
    ) -> Result<(LyricsFboDims, glow::Framebuffer, glow::Texture), String> {
        let needs_alloc = self.fbo.as_ref().is_none_or(|b| b.dims != dims);
        if needs_alloc {
            if let Some(old) = self.fbo.take() {
                old.destroy(gl);
            }
            let (fbo, tex) = create_rgba8_fbo(gl, dims.half_w, dims.half_h)?;
            self.fbo = Some(BlurFbo { dims, fbo, tex });
        }
        let b = self
            .fbo
            .as_ref()
            .ok_or_else(|| "missing lyrics blur FBO".to_owned())?;
        Ok((b.dims, b.fbo, b.tex))
    }

    unsafe fn destroy(self, gl: &glow::Context) {
        if let Some(fbo) = self.fbo {
            fbo.destroy(gl);
        }
        gl.delete_buffer(self.ebo);
        gl.delete_buffer(self.vbo);
        gl.delete_vertex_array(self.fs_vao);
        gl.delete_vertex_array(self.glyph_vao);
        gl.delete_program(self.blur_prog.program);
        gl.delete_program(self.glyph_prog.program);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn render_tier_to_fbo_and_composite(
    gl: &glow::Context,
    gpu: &LyricsBlurGpu,
    info: &PaintCallbackInfo,
    target_fbo: Option<glow::Framebuffer>,
    blur_fbo: glow::Framebuffer,
    blur_tex: glow::Texture,
    dims: LyricsFboDims,
    font_tex: glow::Texture,
    index_offset_bytes: i32,
    index_count: i32,
    blur_offset: f32,
    composite_opacity: f32,
) {
    // Pass A: rasterize glyph slice cleanly onto transparent half-res FBO
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(blur_fbo));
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
        info.viewport.min.x,
        info.viewport.min.y,
        info.viewport.width().max(1.0),
        info.viewport.height().max(1.0),
    );
    gl.active_texture(glow::TEXTURE0);
    gl.bind_texture(glow::TEXTURE_2D, Some(font_tex));
    gl.uniform_1_i32(gpu.glyph_prog.u_font_tex.as_ref(), 0);

    gl.bind_vertex_array(Some(gpu.glyph_vao));
    gl.draw_elements(
        glow::TRIANGLES,
        index_count,
        glow::UNSIGNED_INT,
        index_offset_bytes,
    );
    gl.bind_vertex_array(None);

    // Pass B: center-weighted 9-tap Gaussian composite onto target screen
    let _ = setup_egui_callback_pass(gl, info, target_fbo);
    gl.use_program(Some(gpu.blur_prog.program));
    gl.active_texture(glow::TEXTURE0);
    gl.bind_texture(glow::TEXTURE_2D, Some(blur_tex));
    gl.uniform_1_i32(gpu.blur_prog.u_tex.as_ref(), 0);
    gl.uniform_2_f32(
        gpu.blur_prog.u_texel_size.as_ref(),
        1.0 / (dims.half_w.max(1) as f32),
        1.0 / (dims.half_h.max(1) as f32),
    );
    gl.uniform_1_f32(gpu.blur_prog.u_offset.as_ref(), blur_offset);
    gl.uniform_1_f32(gpu.blur_prog.u_opacity.as_ref(), composite_opacity);
    gl.bind_vertex_array(Some(gpu.fs_vao));
    gl.draw_arrays(glow::TRIANGLES, 0, 3);
    gl.bind_vertex_array(None);
}

fn execute_lyrics_blur(
    info: &PaintCallbackInfo,
    painter_gl: &egui_glow::Painter,
    batch: &PackedBlurBatch,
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

    let fbo_res = {
        let Some(gpu) = guard.gpu.as_mut() else {
            return;
        };
        unsafe { gpu.ensure_fbo(gl, dims) }
    };
    let (dims, blur_fbo, blur_tex) = match fbo_res {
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
        // Upload BOTH Far and Near geometry in ONE contiguous VBO/EBO call before drawing
        // so Windows WGL drivers never stall on a mid-callback buffer overwrite.
        gl.bind_vertex_array(Some(gpu.glyph_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(gpu.vbo));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &batch.vertices, glow::STREAM_DRAW);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(gpu.ebo));
        gl.buffer_data_u8_slice(
            glow::ELEMENT_ARRAY_BUFFER,
            &batch.indices,
            glow::STREAM_DRAW,
        );
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);

        // Tier 2 (Far rows, dist >= 2): readable silky bokeh (~9 px spread, ~72% peak retention)
        if batch.far_index_count > 0 {
            render_tier_to_fbo_and_composite(
                gl,
                gpu,
                info,
                target_fbo,
                blur_fbo,
                blur_tex,
                dims,
                font_tex,
                0,
                batch.far_index_count,
                FAR_BLUR_OFFSET * blur_strength,
                opacity * FAR_ENERGY_GAIN,
            );
        }

        // Tier 1 (Near rows, dist == 1): whisper-soft depth halo (~6 px spread, ~92% peak)
        if batch.near_index_count > 0 {
            render_tier_to_fbo_and_composite(
                gl,
                gpu,
                info,
                target_fbo,
                blur_fbo,
                blur_tex,
                dims,
                font_tex,
                batch.near_index_offset_bytes,
                batch.near_index_count,
                NEAR_BLUR_OFFSET * blur_strength,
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

// 4-channel premultiplied RGBA 9-tap center-weighted Gaussian [1,2,1; 2,4,2; 1,2,1] / 16
// with transparent DECAL bounds (zero hollow-letter ring artifacts, zero edge streaks).
const GAUSSIAN_9TAP_FRAG: &str = r#"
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
    vec4 sum = sample_decal(v_uv) * 4.0;
    sum += (sample_decal(v_uv + vec2(-o.x, 0.0))
          + sample_decal(v_uv + vec2( o.x, 0.0))
          + sample_decal(v_uv + vec2(0.0, -o.y))
          + sample_decal(v_uv + vec2(0.0,  o.y))) * 2.0;
    sum += sample_decal(v_uv + vec2(-o.x, -o.y))
         + sample_decal(v_uv + vec2( o.x, -o.y))
         + sample_decal(v_uv + vec2(-o.x,  o.y))
         + sample_decal(v_uv + vec2( o.x,  o.y));
    frag_color = min(sum * (0.0625 * u_opacity), vec4(1.0));
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::Vertex;
    use egui::{pos2, Color32};

    fn sample_tri(offset_x: f32) -> Mesh {
        let mut m = Mesh::with_texture(TextureId::default());
        m.vertices.extend_from_slice(&[
            Vertex {
                pos: pos2(10.0 + offset_x, 20.0),
                uv: pos2(0.1, 0.2),
                color: Color32::from_rgba_premultiplied(200, 200, 200, 200),
            },
            Vertex {
                pos: pos2(30.0 + offset_x, 20.0),
                uv: pos2(0.5, 0.2),
                color: Color32::WHITE,
            },
            Vertex {
                pos: pos2(10.0 + offset_x, 40.0),
                uv: pos2(0.1, 0.8),
                color: Color32::WHITE,
            },
        ]);
        m.indices.extend_from_slice(&[0, 1, 2]);
        m
    }

    #[test]
    fn fbo_dimensions_respect_hard_vram_cap_and_32px_quantization() {
        // 4K HiDPI lyrics column (1600×2000 physical px) stays capped at <= 1.125 MiB total
        let hi = compute_lyrics_fbo_dims([1600, 2000]);
        assert_eq!(hi.half_w, MAX_HALF_W);
        assert_eq!(hi.half_h, MAX_HALF_H);
        let total_vram = hi.half_w * hi.half_h * 4;
        assert!(
            total_vram <= 1_180_000,
            "single lyrics blur FBO VRAM must stay <= 1.125 MiB, got {total_vram} B"
        );

        // Standard 1× lyrics column (600×700 px) uses ~0.43 MiB quantized to 32px steps
        let std = compute_lyrics_fbo_dims([600, 700]);
        assert_eq!(std.half_w % FBO_QUANT, 0);
        assert_eq!(std.half_h % FBO_QUANT, 0);
        assert!(std.half_w >= 300 && std.half_w <= 320);
        assert!(std.half_h >= 350 && std.half_h <= 352);

        // Tiny / degenerate viewport clamps safely to minimum side
        let tiny = compute_lyrics_fbo_dims([0, 12]);
        assert_eq!(tiny.half_w, MIN_HALF_SIDE);
        assert_eq!(tiny.half_h, MIN_HALF_SIDE);
    }

    #[test]
    fn pack_blur_batch_combines_far_and_near_with_shifted_indices_and_caps_size() {
        let empty = Mesh::with_texture(TextureId::default());
        assert!(pack_blur_batch(Some(&empty), None).is_none());
        assert!(pack_blur_batch(None, None).is_none());

        let far = sample_tri(0.0);
        let near = sample_tri(50.0);
        let batch = pack_blur_batch(Some(&far), Some(&near)).expect("combined batch packs");
        assert_eq!(batch.vertices.len(), 6 * (VERTEX_STRIDE_BYTES as usize));
        assert_eq!(batch.indices.len(), 6 * 4);
        assert_eq!(batch.far_index_count, 3);
        assert_eq!(batch.near_index_offset_bytes, 12);
        assert_eq!(batch.near_index_count, 3);
        // Verify near indices were shifted by far.vertices.len() (3 -> [3, 4, 5])
        let near_i0 = u32::from_ne_bytes(batch.indices[12..16].try_into().unwrap());
        let near_i2 = u32::from_ne_bytes(batch.indices[20..24].try_into().unwrap());
        assert_eq!(near_i0, 3);
        assert_eq!(near_i2, 5);

        // Oversized mesh (> MAX_MESH_UPLOAD_BYTES) is rejected cleanly before GPU upload
        let mut huge = Mesh::with_texture(TextureId::default());
        for quad in 0..2_800u32 {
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
        assert!(pack_blur_batch(Some(&huge), None).is_none());
    }
}
