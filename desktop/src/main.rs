// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod artwork;
mod audio;
mod bookmarks;
mod cast;
mod config;
mod history;
mod i18n;
mod library_cache;
mod models;
mod platform;
mod playback_progress;
mod presence;
mod time_fmt;
mod ui;
mod updater;
mod waveform;
mod wrapped;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn load_window_icon() -> Option<(Vec<u8>, u32, u32)> {
    let decoded = image::load_from_memory(APP_ICON_PNG).ok()?;
    let small = image::imageops::resize(
        &decoded.to_rgba8(),
        64,
        64,
        image::imageops::FilterType::Triangle,
    );
    Some((small.into_raw(), 64, 64))
}

#[cfg(target_os = "linux")]
fn restore_appimage_preload_env() {
    if std::env::var_os("MOTLY_APPIMAGE_ALSA_PRELOAD").is_some() {
        std::env::remove_var("MOTLY_APPIMAGE_ALSA_PRELOAD");
        match std::env::var_os("MOTLY_ORIG_LD_PRELOAD") {
            Some(orig) if !orig.is_empty() => std::env::set_var("LD_PRELOAD", orig),
            _ => std::env::remove_var("LD_PRELOAD"),
        }
        std::env::remove_var("MOTLY_ORIG_LD_PRELOAD");
    }
}

#[cfg(not(target_os = "linux"))]
fn restore_appimage_preload_env() {}

#[cfg(target_os = "linux")]
fn select_linux_window_backend() {
    let force_wayland = std::env::var("MOTLY_FORCE_WAYLAND").is_ok_and(|value| value == "1");
    let wayland_available = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let xwayland_available = std::env::var_os("DISPLAY").is_some();

    // Prefer XWayland when both backends exist. This avoids compositor-specific
    // Wayland resize/maximize hangs while retaining native Wayland-only support.
    if !force_wayland && wayland_available && xwayland_available {
        std::env::remove_var("WAYLAND_DISPLAY");
    }
}

#[cfg(not(target_os = "linux"))]
fn select_linux_window_backend() {}

#[cfg(target_os = "windows")]
fn harden_windows_dll_search_order() {
    // Portable motly-scl.exe ships zero side-by-side DLLs and often launches directly
    // from %USERPROFILE%\Downloads; restrict default DLL search strictly to System32.
    #[link(name = "kernel32")]
    extern "system" {
        fn SetDefaultDllDirectories(directory_flags: u32) -> i32;
    }
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

#[cfg(not(target_os = "windows"))]
fn harden_windows_dll_search_order() {}

#[cfg(target_os = "windows")]
fn attach_parent_console_for_cli() {
    // Release Windows builds use `windows_subsystem = "windows"`, so stdout/stderr are
    // detached unless we attach to the caller's console when running a CLI subcommand.
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(target_os = "windows"))]
fn attach_parent_console_for_cli() {}

fn try_run_verify_sha256_cli() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--verify-sha256")) {
        return None;
    }
    attach_parent_console_for_cli();
    let (Some(asset), Some(sums)) = (args.next(), args.next()) else {
        eprintln!("Usage: motly-scl --verify-sha256 <asset-file> <SHA256SUMS.txt>");
        return Some(2);
    };
    match updater::verify_downloaded_asset(
        std::path::Path::new(&asset),
        std::path::Path::new(&sums),
    ) {
        Ok(hash) => {
            println!("OK: {hash}");
            Some(0)
        }
        Err(err) => {
            eprintln!("ERROR: {err}");
            Some(1)
        }
    }
}

fn main() -> Result<(), String> {
    harden_windows_dll_search_order();
    if let Some(code) = try_run_verify_sha256_cli() {
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }
    restore_appimage_preload_env();
    select_linux_window_backend();
    // macOS: claim the display name and Dark Aqua chrome before AppKit builds
    // its default menu so the menu bar reads "MotlySCL" instead of "motly-scl".
    #[cfg(target_os = "macos")]
    platform::macos_app::install();

    let (cfg_path, cache_dir) = config::resolve_app_paths();
    let activate_slot = platform::ActivateSlot::new();
    let demo_capture_active =
        cfg!(feature = "demo-capture") && std::env::var_os("MOTLY_DEMO_VIEW").is_some();
    let _instance_guard = if demo_capture_active {
        None
    } else {
        match platform::acquire_or_activate(&cfg_path, activate_slot.clone()) {
            Ok(platform::InstanceOutcome::Primary(guard)) => Some(guard),
            Ok(platform::InstanceOutcome::ActivatedExisting) => return Ok(()),
            Err(_) => None,
        }
    };

    let cfg = config::AppConfig::load_from(&cfg_path);

    // Compact Tokio pool (1 async worker + max 2 blocking threads, 512 KB stacks)
    // minimizes idle OS thread & work-stealing queue RAM overhead.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(2)
        .thread_stack_size(512 * 1024)
        .enable_all()
        .build()
        .expect("failed to build Tokio runtime");

    let frameless_win = (cfg!(target_os = "windows") && cfg.frameless_titlebar)
        || (cfg!(feature = "demo-capture") && std::env::var_os("MOTLY_DEMO_VIEW").is_some());

    let initial_window_size = if demo_capture_active {
        platform::window_geometry::DEFAULT_WINDOW_SIZE
    } else {
        cfg.window_size
            .and_then(platform::window_geometry::sanitize_window_size)
            .unwrap_or(platform::window_geometry::DEFAULT_WINDOW_SIZE)
    };
    let initial_window_maximized = !demo_capture_active && cfg.window_maximized;

    let win_cfg = platform::NativeWindowConfig {
        title: "MotlySCL".to_string(),
        inner_size: initial_window_size,
        min_inner_size: platform::window_geometry::MIN_WINDOW_SIZE,
        maximized: initial_window_maximized,
        decorations: !frameless_win,
        icon_rgba: load_window_icon(),
    };

    let rt_handle = rt.handle().clone();
    let window_hidden = Arc::new(AtomicBool::new(false));
    let hidden_flag = window_hidden.clone();

    platform::run_native_app(
        win_cfg,
        window_hidden,
        Some(activate_slot),
        Box::new(move |egui_ctx, window, wake_tray, sync_tray| {
            Box::new(ui::MotlyApp::new(
                egui_ctx,
                window,
                hidden_flag,
                wake_tray,
                sync_tray,
                rt_handle,
                cfg_path,
                cache_dir,
                cfg,
            ))
        }),
    )
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::restore_appimage_preload_env;
    use std::ffi::OsString;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvSnapshot {
        flag: Option<OsString>,
        orig: Option<OsString>,
        preload: Option<OsString>,
    }

    impl EnvSnapshot {
        fn capture() -> Self {
            Self {
                flag: std::env::var_os("MOTLY_APPIMAGE_ALSA_PRELOAD"),
                orig: std::env::var_os("MOTLY_ORIG_LD_PRELOAD"),
                preload: std::env::var_os("LD_PRELOAD"),
            }
        }
    }

    impl Drop for EnvSnapshot {
        fn drop(&mut self) {
            restore_opt("MOTLY_APPIMAGE_ALSA_PRELOAD", self.flag.as_ref());
            restore_opt("MOTLY_ORIG_LD_PRELOAD", self.orig.as_ref());
            restore_opt("LD_PRELOAD", self.preload.as_ref());
        }
    }

    fn restore_opt(key: &str, val: Option<&OsString>) {
        match val {
            Some(v) => std::env::set_var(key, v),
            None => std::env::remove_var(key),
        }
    }

    #[test]
    fn restore_appimage_preload_env_clears_when_orig_empty() {
        let _guard = ENV_LOCK.lock().unwrap();
        let _snap = EnvSnapshot::capture();

        std::env::set_var("MOTLY_APPIMAGE_ALSA_PRELOAD", "1");
        std::env::set_var("MOTLY_ORIG_LD_PRELOAD", "");
        std::env::set_var("LD_PRELOAD", "/usr/lib64/libasound.so.2");

        restore_appimage_preload_env();

        assert!(std::env::var_os("LD_PRELOAD").is_none());
        assert!(std::env::var_os("MOTLY_APPIMAGE_ALSA_PRELOAD").is_none());
        assert!(std::env::var_os("MOTLY_ORIG_LD_PRELOAD").is_none());
    }

    #[test]
    fn restore_appimage_preload_env_preserves_prior_preload() {
        let _guard = ENV_LOCK.lock().unwrap();
        let _snap = EnvSnapshot::capture();

        std::env::set_var("MOTLY_APPIMAGE_ALSA_PRELOAD", "1");
        std::env::set_var("MOTLY_ORIG_LD_PRELOAD", "/opt/custom.so");
        std::env::set_var("LD_PRELOAD", "/usr/lib64/libasound.so.2:/opt/custom.so");

        restore_appimage_preload_env();

        assert_eq!(
            std::env::var_os("LD_PRELOAD"),
            Some(OsString::from("/opt/custom.so"))
        );
        assert!(std::env::var_os("MOTLY_APPIMAGE_ALSA_PRELOAD").is_none());
        assert!(std::env::var_os("MOTLY_ORIG_LD_PRELOAD").is_none());
    }
}
