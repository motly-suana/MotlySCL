// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Modular native window rendering backends (`OpenGL` via `glutin` + `egui_glow`, and
//! opt-in Linux CPU `Software` via `softbuffer` + `egui_software_backend`).
//!
//! On Linux, `glutin`, `wayland-sys`, and `x11-dl` all load graphics libraries via runtime
//! `dlopen`. Selecting [`RenderMode::Software`] skips OpenGL/EGL initialization completely
//! so Mesa/libGL/libEGL never map into process memory (~25 MB PSS open window).

pub(crate) mod gl;
#[cfg(target_os = "linux")]
pub(crate) mod software;

#[cfg(any(target_os = "linux", test))]
use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
#[cfg(target_os = "linux")]
use winit::platform::startup_notify::WindowAttributesExtStartupNotify as _;
#[cfg(target_os = "linux")]
use winit::platform::wayland::WindowAttributesExtWayland;
#[cfg(target_os = "linux")]
use winit::platform::x11::WindowAttributesExtX11;
#[cfg(target_os = "linux")]
use winit::window::ActivationToken;
use winit::window::{Icon, Window, WindowAttributes, WindowLevel};

use crate::platform::runner::NativeWindowConfig;

/// Maximum per-side UI texture dimension passed to `egui` / `epaint` (`2048px`).
/// `epaint 0.33` uses a single-page `TextureAtlas`, so lowering below `2048` risks glyph
/// overflow while capping above `2048` prevents 4K–16K GPU/CPU atlas bloat.
pub(crate) const MAX_UI_TEXTURE_SIDE: usize = 2048;

/// Clamps the backend's reported max texture side to [`MAX_UI_TEXTURE_SIDE`].
pub(crate) fn cap_ui_texture_side(backend_max_texture_side: usize) -> usize {
    backend_max_texture_side.min(MAX_UI_TEXTURE_SIDE)
}

/// Runtime window rendering backend choice (OpenGL default; Software opt-in on Linux).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderMode {
    #[default]
    OpenGl,
    #[cfg(any(target_os = "linux", test))]
    Software,
}

/// Source that determined the active rendering backend for the current process.
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RenderOverrideSource {
    Config = 0,
    CliFlag = 1,
    EnvVar = 2,
    GlInitFallback = 3,
}

static ACTIVE_SOFTWARE_RENDERER: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "linux")]
static ACTIVE_OVERRIDE_SOURCE: AtomicU8 = AtomicU8::new(RenderOverrideSource::Config as u8);

/// Returns `true` when the active session is running the CPU software renderer.
#[inline]
pub fn is_software_renderer_active() -> bool {
    ACTIVE_SOFTWARE_RENDERER.load(Ordering::Acquire)
}

pub(crate) fn set_active_software_renderer(active: bool) {
    ACTIVE_SOFTWARE_RENDERER.store(active, Ordering::Release);
}

/// Returns how the current process chose its renderer (for Settings UI status notes).
#[cfg(target_os = "linux")]
#[inline]
pub fn active_render_override_source() -> RenderOverrideSource {
    match ACTIVE_OVERRIDE_SOURCE.load(Ordering::Acquire) {
        1 => RenderOverrideSource::CliFlag,
        2 => RenderOverrideSource::EnvVar,
        3 => RenderOverrideSource::GlInitFallback,
        _ => RenderOverrideSource::Config,
    }
}

#[cfg(target_os = "linux")]
pub fn set_active_render_override_source(source: RenderOverrideSource) {
    ACTIVE_OVERRIDE_SOURCE.store(source as u8, Ordering::Release);
}

/// Resolves Linux renderer selection using strict precedence:
/// 1. CLI flags (`--software` / `--opengl`, last flag wins)
/// 2. Environment variable (`MOTLY_RENDERER=software|cpu|sw|opengl|gl|gpu`)
/// 3. Persisted `AppConfig::linux_renderer`
#[cfg(any(target_os = "linux", test))]
pub fn resolve_linux_render_mode<I, S>(
    args: I,
    env_renderer: Option<&str>,
    configured_software: bool,
) -> (RenderMode, RenderOverrideSource)
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut cli_choice = None;
    for arg in args {
        let a = arg.as_ref();
        if a == OsStr::new("--software") {
            cli_choice = Some(RenderMode::Software);
        } else if a == OsStr::new("--opengl") {
            cli_choice = Some(RenderMode::OpenGl);
        }
    }
    if let Some(mode) = cli_choice {
        return (mode, RenderOverrideSource::CliFlag);
    }

    if let Some(raw) = env_renderer {
        match raw.trim().to_ascii_lowercase().as_str() {
            "software" | "cpu" | "sw" => {
                return (RenderMode::Software, RenderOverrideSource::EnvVar);
            }
            "opengl" | "gl" | "gpu" => {
                return (RenderMode::OpenGl, RenderOverrideSource::EnvVar);
            }
            _ => {}
        }
    }

    let mode = if configured_software {
        RenderMode::Software
    } else {
        RenderMode::OpenGl
    };
    (mode, RenderOverrideSource::Config)
}

/// Shared `winit::window::WindowAttributes` builder for both OpenGL and Software backends.
/// Explicitly requests an opaque window (`.with_transparent(false)`) so Wayland/X11
/// compositors never allocate an alpha surface for `softbuffer`'s `0x00RRGGBB` pixels.
pub(crate) fn build_window_attributes(
    cfg: &NativeWindowConfig,
    icon_rgba: Option<(Vec<u8>, u32, u32)>,
    always_on_top: bool,
    activation_token: Option<String>,
) -> WindowAttributes {
    let mut attrs = WindowAttributes::default()
        .with_title(cfg.title.clone())
        .with_decorations(cfg.decorations)
        .with_resizable(true)
        .with_transparent(false)
        .with_inner_size(LogicalSize::new(
            f64::from(cfg.inner_size[0]),
            f64::from(cfg.inner_size[1]),
        ))
        .with_min_inner_size(LogicalSize::new(
            f64::from(cfg.min_inner_size[0]),
            f64::from(cfg.min_inner_size[1]),
        ))
        .with_visible(false);

    if always_on_top {
        attrs = attrs.with_window_level(WindowLevel::AlwaysOnTop);
    }

    #[cfg(not(target_os = "windows"))]
    if cfg.maximized && !always_on_top {
        attrs = attrs.with_maximized(true);
    }

    #[cfg(target_os = "linux")]
    {
        attrs = WindowAttributesExtX11::with_name(attrs, "motly-scl", "motly-scl");
        attrs = WindowAttributesExtWayland::with_name(attrs, "motly-scl", "motly-scl");
        if let Some(token) = activation_token {
            attrs = attrs.with_activation_token(ActivationToken::from_raw(token));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = activation_token;

    if let Some((rgba, w, h)) = icon_rgba {
        if let Ok(icon) = Icon::from_rgba(rgba, w, h) {
            attrs = attrs.with_window_icon(Some(icon));
        }
    }
    attrs
}

/// Persistent process-wide display handle kept alive across Wayland windowless tray cycles.
pub(crate) enum RenderDisplay {
    OpenGl(glutin::config::Config),
    #[cfg(target_os = "linux")]
    Software(softbuffer::Context<winit::event_loop::OwnedDisplayHandle>),
}

/// Result returned from [`RenderBackend::paint_and_present`].
pub(crate) struct PaintOutcome {
    pub presented: bool,
    pub gpu_released: bool,
    pub gpu_idle_release_at: Option<Instant>,
    pub last_glass_frame_id: u64,
    pub last_ambient_frame_id: u64,
    pub captured_rgba: Option<egui::ColorImage>,
}

/// Active per-window rendering backend.
///
/// Drop order invariant: `RenderBackend` MUST be dropped BEFORE its paired `Arc<Window>`
/// (so OpenGL contexts/surfaces and `softbuffer::Surface` detach before the native window
/// is destroyed, avoiding Mesa/Wayland crashes).
pub(crate) enum RenderBackend {
    OpenGl(gl::GlBackend),
    #[cfg(target_os = "linux")]
    Software(software::SoftwareBackend),
}

impl RenderBackend {
    /// Creates the initial window & rendering backend.
    /// On Linux, callers record CLI/env/config selection via [`set_active_render_override_source`]
    /// before startup; if OpenGL initialization fails, this method overrides it to
    /// [`RenderOverrideSource::GlInitFallback`] when engaging the Software fallback.
    pub(crate) fn create_initial(
        event_loop: &ActiveEventLoop,
        cfg: &mut NativeWindowConfig,
        mode: RenderMode,
    ) -> Result<(RenderDisplay, Arc<Window>, Self, bool), String> {
        #[cfg(target_os = "linux")]
        if mode == RenderMode::Software {
            let icon = cfg.icon_rgba.take();
            let (sb_ctx, window, backend, is_wayland) =
                software::SoftwareBackend::create_initial(event_loop, cfg, icon)?;
            set_active_software_renderer(true);
            crate::ui::glass_gl::disable_gpu_support();
            return Ok((
                RenderDisplay::Software(sb_ctx),
                window,
                Self::Software(backend),
                is_wayland,
            ));
        }
        #[cfg(not(target_os = "linux"))]
        let _ = mode;

        // Keep `icon_rgba` intact until GL succeeds so a Linux auto-fallback to Software
        // still gets the window icon without losing it.
        let icon_for_gl = cfg.icon_rgba.clone();
        match gl::GlBackend::create_initial(event_loop, cfg, icon_for_gl) {
            Ok((gl_cfg, window, backend, is_wayland)) => {
                cfg.icon_rgba = None;
                set_active_software_renderer(false);
                Ok((
                    RenderDisplay::OpenGl(gl_cfg),
                    window,
                    Self::OpenGl(backend),
                    is_wayland,
                ))
            }
            Err(gl_err) => {
                #[cfg(target_os = "linux")]
                {
                    eprintln!(
                        "[render] OpenGL initialization failed ({gl_err}); falling back to CPU software renderer"
                    );
                    let icon = cfg.icon_rgba.take();
                    let (sb_ctx, window, backend, is_wayland) =
                        software::SoftwareBackend::create_initial(event_loop, cfg, icon)
                            .map_err(|sw_err| {
                                format!(
                                    "OpenGL failed ({gl_err}) and software fallback failed ({sw_err})"
                                )
                            })?;
                    set_active_software_renderer(true);
                    set_active_render_override_source(RenderOverrideSource::GlInitFallback);
                    crate::ui::glass_gl::disable_gpu_support();
                    Ok((
                        RenderDisplay::Software(sb_ctx),
                        window,
                        Self::Software(backend),
                        is_wayland,
                    ))
                }
                #[cfg(not(target_os = "linux"))]
                {
                    Err(gl_err)
                }
            }
        }
    }

    pub(crate) fn recreate(
        event_loop: &ActiveEventLoop,
        display: &RenderDisplay,
        cfg: &NativeWindowConfig,
        always_on_top: bool,
        activation_token: Option<String>,
    ) -> Result<(Arc<Window>, Self), String> {
        match display {
            RenderDisplay::OpenGl(gl_config) => {
                let (window, backend) = gl::GlBackend::recreate(
                    event_loop,
                    gl_config,
                    cfg,
                    always_on_top,
                    activation_token,
                )?;
                Ok((window, Self::OpenGl(backend)))
            }
            #[cfg(target_os = "linux")]
            RenderDisplay::Software(sb_ctx) => {
                let (window, backend) = software::SoftwareBackend::recreate(
                    event_loop,
                    sb_ctx,
                    cfg,
                    always_on_top,
                    activation_token,
                )?;
                Ok((window, Self::Software(backend)))
            }
        }
    }

    pub(crate) fn max_texture_side(&self) -> usize {
        match self {
            Self::OpenGl(gl) => gl.max_texture_side(),
            #[cfg(target_os = "linux")]
            Self::Software(_) => MAX_UI_TEXTURE_SIDE,
        }
    }

    pub(crate) fn ensure_ready(&mut self, window: &Arc<Window>) -> bool {
        #[cfg(not(target_os = "linux"))]
        let _ = window;
        match self {
            Self::OpenGl(gl) => gl.ensure_ready(),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.ensure_ready(window),
        }
    }

    pub(crate) fn resize(&mut self, window: &Arc<Window>, physical_size: PhysicalSize<u32>) {
        #[cfg(not(target_os = "linux"))]
        let _ = window;
        match self {
            Self::OpenGl(gl) => gl.resize(physical_size),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.resize(window, physical_size),
        }
    }

    pub(crate) fn ensure_surface_size(
        &mut self,
        window: &Arc<Window>,
        physical_size: PhysicalSize<u32>,
    ) {
        #[cfg(not(target_os = "linux"))]
        let _ = window;
        match self {
            Self::OpenGl(gl) => gl.ensure_surface_size(physical_size),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.ensure_surface_size(window, physical_size),
        }
    }

    pub(crate) fn apply_textures_delta(&mut self, delta: &egui::TexturesDelta) {
        if delta.is_empty() {
            return;
        }
        match self {
            Self::OpenGl(gl) => gl.apply_textures_delta(delta),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.apply_textures_delta(delta),
        }
    }

    pub(crate) fn free_textures(&mut self, ids: &[egui::TextureId]) {
        if ids.is_empty() {
            return;
        }
        match self {
            Self::OpenGl(gl) => gl.free_textures(ids),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.free_textures(ids),
        }
    }

    pub(crate) fn clear_and_present(
        &mut self,
        window: &Arc<Window>,
        dims: [u32; 2],
        color: [f32; 4],
    ) {
        #[cfg(not(target_os = "linux"))]
        let _ = window;
        match self {
            Self::OpenGl(gl) => gl.clear_and_present(dims, color),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.clear_and_present(window, dims, color),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_and_present(
        &mut self,
        window: &Arc<Window>,
        phys_size: PhysicalSize<u32>,
        pixels_per_point: f32,
        clipped: &[egui::ClippedPrimitive],
        textures_delta: &egui::TexturesDelta,
        idle_release_delay: Duration,
        capture_rgba: bool,
    ) -> PaintOutcome {
        #[cfg(not(target_os = "linux"))]
        let _ = window;
        match self {
            Self::OpenGl(gl) => gl.paint_and_present(
                phys_size,
                pixels_per_point,
                clipped,
                textures_delta,
                idle_release_delay,
                capture_rgba,
            ),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.paint_and_present(
                window,
                phys_size,
                pixels_per_point,
                clipped,
                textures_delta,
                capture_rgba,
            ),
        }
    }

    /// Reads the current rendered screen into an RGBA [`egui::ColorImage`] if supported
    /// synchronously (OpenGL always; Software on X11 via `fetch()`, or returns `None` on
    /// Wayland so caller can request capture during `paint_and_present`).
    pub(crate) fn read_screen_rgba(&mut self, dims: [u32; 2]) -> Option<egui::ColorImage> {
        match self {
            Self::OpenGl(gl) => Some(gl.read_screen_rgba(dims)),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.read_screen_rgba(dims),
        }
    }

    pub(crate) fn suspend_for_sleep(
        &mut self,
        pending_delta: &mut egui::TexturesDelta,
        flush_delta: egui::TexturesDelta,
        delta: egui::TexturesDelta,
    ) {
        match self {
            Self::OpenGl(gl) => gl.suspend_for_sleep(pending_delta, flush_delta, delta),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.suspend_for_sleep(pending_delta, flush_delta, delta),
        }
    }

    /// Releases occluded GPU FBOs/shaders. Returns `Some(released_any)` when handled, or
    /// `None` if GL context could not be made current (caller should back off and retry).
    pub(crate) fn release_occluded_resources(&mut self) -> Option<bool> {
        match self {
            Self::OpenGl(gl) => gl.release_occluded_resources(),
            #[cfg(target_os = "linux")]
            Self::Software(_) => Some(false),
        }
    }

    /// Polls idle GPU FBO/shader release timers. Returns `Some((released_any, next_due))`
    /// when handled, or `None` if GL context could not be acquired.
    pub(crate) fn poll_idle_resources(
        &mut self,
        last_glass_frame_id: u64,
        last_ambient_frame_id: u64,
        now: Instant,
        idle_delay: Duration,
    ) -> Option<(bool, Option<Instant>)> {
        match self {
            Self::OpenGl(gl) => {
                gl.poll_idle_resources(last_glass_frame_id, last_ambient_frame_id, now, idle_delay)
            }
            #[cfg(target_os = "linux")]
            Self::Software(_) => Some((false, None)),
        }
    }

    pub(crate) fn destroy(&mut self) {
        match self {
            Self::OpenGl(gl) => gl.destroy(),
            #[cfg(target_os = "linux")]
            Self::Software(sw) => sw.destroy(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_ui_texture_side_bounds_valid_range() {
        assert_eq!(cap_ui_texture_side(1024), 1024);
        assert_eq!(cap_ui_texture_side(2048), 2048);
        assert_eq!(cap_ui_texture_side(4096), 2048);
        assert_eq!(cap_ui_texture_side(16384), 2048);
    }

    #[test]
    fn resolve_linux_render_mode_respects_cli_env_config_precedence() {
        // Default config (OpenGL)
        assert_eq!(
            resolve_linux_render_mode::<[&str; 0], &str>([], None, false),
            (RenderMode::OpenGl, RenderOverrideSource::Config)
        );
        // Saved config software
        assert_eq!(
            resolve_linux_render_mode::<[&str; 0], &str>([], None, true),
            (RenderMode::Software, RenderOverrideSource::Config)
        );
        // Env overrides config in both directions
        assert_eq!(
            resolve_linux_render_mode::<[&str; 0], &str>([], Some("software"), false),
            (RenderMode::Software, RenderOverrideSource::EnvVar)
        );
        assert_eq!(
            resolve_linux_render_mode::<[&str; 0], &str>([], Some(" OpenGL "), true),
            (RenderMode::OpenGl, RenderOverrideSource::EnvVar)
        );
        // Unknown env falls back to config cleanly
        assert_eq!(
            resolve_linux_render_mode::<[&str; 0], &str>([], Some("vulkan"), true),
            (RenderMode::Software, RenderOverrideSource::Config)
        );
        // CLI overrides env + config; last CLI flag wins
        assert_eq!(
            resolve_linux_render_mode(["--software"], Some("opengl"), false),
            (RenderMode::Software, RenderOverrideSource::CliFlag)
        );
        assert_eq!(
            resolve_linux_render_mode(["--software", "--opengl"], Some("software"), true),
            (RenderMode::OpenGl, RenderOverrideSource::CliFlag)
        );
    }
}
