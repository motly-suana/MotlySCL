// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

pub mod folder_picker;
pub mod font_mmap;
#[cfg(target_os = "macos")]
pub mod macos_app;
pub mod notifications;
pub mod render;
pub mod runner;
#[cfg(target_os = "linux")]
pub(crate) mod secret_service_linux;
pub mod secrets;
pub mod single_instance;
pub mod tray;
pub mod wayland_lifecycle;
#[cfg(target_os = "windows")]
pub mod win_frameless;
#[cfg(target_os = "windows")]
pub mod win_taskbar;
pub mod window_geometry;

pub use runner::{
    run_native_app, CloseDecision, HiddenTrimFn, NativeApp, NativeWindowConfig, TraySyncFn,
};
pub(crate) use single_instance::acquire_installed_app_mutex;
pub use single_instance::{acquire_or_activate_with_key, ActivateSlot, InstanceOutcome};
pub use tray::{TrayAction, TrayController, TrayWakeFn};

/// Platform `O_NOFOLLOW` open flag without requiring a direct `libc` crate dependency.
#[cfg(unix)]
pub(crate) const fn unix_o_nofollow() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x100
    }
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        )
    ))]
    {
        0x8000
    }
    #[cfg(all(
        target_os = "linux",
        not(any(
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        ))
    ))]
    {
        0x20000
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        0
    }
}

/// Platform `O_NONBLOCK` open flag without requiring a direct `libc` crate dependency.
/// Used when opening user-controlled local paths on Unix so swapped FIFOs never block
/// before post-open `file.metadata()?.is_file()` verification runs.
#[cfg(unix)]
pub(crate) const fn unix_o_nonblock() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0004
    }
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "riscv64",
            target_arch = "s390x"
        )
    ))]
    {
        0x0800
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        all(
            target_os = "linux",
            any(
                target_arch = "x86",
                target_arch = "x86_64",
                target_arch = "arm",
                target_arch = "aarch64",
                target_arch = "powerpc",
                target_arch = "powerpc64",
                target_arch = "riscv64",
                target_arch = "s390x"
            )
        )
    )))]
    {
        0
    }
}

/// Returns the current process effective UID (`geteuid(2)`) on Unix targets.
#[cfg(unix)]
pub(crate) fn unix_effective_uid() -> u32 {
    extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: `geteuid` is an always-successful, thread-safe POSIX syscall with no preconditions.
    unsafe { geteuid() }
}

/// Configures the OS heap allocator at startup before spawning background threads.
/// On Linux glibc, caps malloc arenas to 2 to curb multi-core arena fragmentation
/// while leaving dynamic mmap/trim thresholds at glibc defaults.
pub fn configure_process_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        const M_ARENA_MAX: std::ffi::c_int = -8;
        extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        let _ = mallopt(M_ARENA_MAX, 2);
    }
}

/// Advises the OS allocator to release unused heap pages back to the kernel
/// when idling in tray/menu bar, minimizing to taskbar/Dock, or unloading heavy features.
pub fn trim_process_memory() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }

    #[cfg(target_os = "macos")]
    unsafe {
        extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize);
        }
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        let _ = malloc_trim(0);
    }
}
