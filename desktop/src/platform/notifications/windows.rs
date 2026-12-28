// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-WinRT Windows notification backend via `Shell_NotifyIconW` (`NIF_INFO | NIF_GUID`).
//!
//! Piggybacks directly on MotlySCL's existing tray icon (identified by deterministic per-exe
//! `guidItem`) so zero extra HWNDs, zero ghost icons, and zero WinRT/COM DLLs are loaded,
//! working cleanly on both Installed Setup and Portable builds at ~0 KB idle RAM.
//!
//! GDI handle safety:
//! - Source `HBITMAP`s created for `CreateIconIndirect` are freed immediately via RAII guards.
//! - At most ONE custom `OwnedHicon` (`hBalloonIcon`) is retained while Explorer renders the
//!   toast, then automatically destroyed after `WIN_BALLOON_ICON_TTL` (~8 s), on replacement,
//!   when disabled, or synchronously in `TrayController::drop()` before `TrayIcon` is removed.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_GUID, NIF_INFO, NIF_REALTIME, NIF_TIP, NIIF_LARGE_ICON, NIIF_NONE,
    NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIIF_USER, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, HICON, ICONINFO,
};

use super::{encode_utf16_fixed, rgba_to_bgra, TransientThumbnail};

struct GdiObjGuard(HGDIOBJ);

impl Drop for GdiObjGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }
}

struct OwnedHicon(HICON);

// SAFETY: Win32 `HICON` handles created via `CreateIconIndirect` are process-scoped kernel
// objects that may be safely passed to `Shell_NotifyIconW` and destroyed via `DestroyIcon`
// from any thread while synchronized behind `WinBalloonState`'s mutex.
unsafe impl Send for OwnedHicon {}
unsafe impl Sync for OwnedHicon {}

impl OwnedHicon {
    fn raw(&self) -> HICON {
        self.0
    }
}

impl Drop for OwnedHicon {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
}

struct WinBalloonState {
    alive: bool,
    balloon_icon: Option<OwnedHicon>,
}

/// Shared lifetime-safe bridge between `TrayController` and `NotificationController`.
pub(crate) struct WinTrayNotifyTarget {
    hwnd: isize,
    guid: Option<u128>,
    state: Mutex<WinBalloonState>,
    pending_tooltip: Mutex<Option<String>>,
}

impl WinTrayNotifyTarget {
    pub(crate) fn new(hwnd: isize, guid: Option<u128>) -> Self {
        Self {
            hwnd,
            guid,
            state: Mutex::new(WinBalloonState {
                alive: true,
                balloon_icon: None,
            }),
            pending_tooltip: Mutex::new(None),
        }
    }

    /// Returns `true` when the tray icon was registered with an explicit Win32 `NIF_GUID`.
    pub(crate) fn has_guid(&self) -> bool {
        self.guid.is_some()
    }

    /// Updates the Win32 tray tooltip using `NIF_TIP | NIF_GUID` + `guidItem`, working around
    /// `tray-icon 0.28`'s `set_tooltip` omitting `NIF_GUID` on GUID-registered icons.
    /// Uses `try_lock` so a slow Explorer balloon RPC on the blocking pool never stalls the GUI;
    /// if contended, stores the latest tooltip so `windows::send` flushes it immediately on return.
    pub(crate) fn set_tooltip(&self, tooltip: &str) -> bool {
        let Some(guid) = self.guid else {
            return false;
        };
        if self.hwnd == 0 {
            return false;
        }
        let st = match self.state.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                *self
                    .pending_tooltip
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = Some(tooltip.to_string());
                return true;
            }
        };
        if !st.alive {
            return false;
        }
        *self
            .pending_tooltip
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        set_tooltip_raw(self.hwnd, guid, tooltip)
    }

    fn flush_pending_tooltip(&self, st: &WinBalloonState) {
        if !st.alive {
            return;
        }
        let Some(guid) = self.guid else {
            return;
        };
        let pending = self
            .pending_tooltip
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(tip) = pending {
            let _ = set_tooltip_raw(self.hwnd, guid, &tip);
        }
    }

    /// Synchronously clears any active balloon and destroys the retained `HICON` before
    /// `TrayIcon` drops its underlying `HWND`, preventing any use-after-free HWND race.
    pub(crate) fn deactivate_and_clear(&self) {
        *self
            .pending_tooltip
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.alive {
            st.alive = false;
            if let Some(guid) = self.guid {
                clear_balloon_raw(self.hwnd, guid);
            }
        }
        st.balloon_icon = None;
    }

    fn clear_balloon_and_icon(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let (true, Some(guid)) = (st.alive, self.guid) {
            clear_balloon_raw(self.hwnd, guid);
        }
        st.balloon_icon = None;
        self.flush_pending_tooltip(&st);
    }

    fn release_icon_only(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.balloon_icon = None;
        self.flush_pending_tooltip(&st);
    }
}

#[derive(Default)]
pub(super) struct PlatformState {
    target: Mutex<Option<Arc<WinTrayNotifyTarget>>>,
}

impl PlatformState {
    pub(super) fn attach_target(&self, target: Arc<WinTrayNotifyTarget>) {
        *self.target.lock().unwrap_or_else(|e| e.into_inner()) = Some(target);
    }

    pub(super) fn release_balloon_icon(&self) {
        let target = self
            .target
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(t) = target {
            t.release_icon_only();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WinSendOutcome {
    SentWithIcon,
    SentNoIcon,
    Failed,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn send(
    platform: &PlatformState,
    title: &str,
    body: &str,
    thumb: Option<TransientThumbnail>,
    is_test: bool,
    item_seq: u64,
    cancel_seq: &AtomicU64,
    enabled: &AtomicBool,
) -> WinSendOutcome {
    let target = platform
        .target
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(target) = target else {
        return WinSendOutcome::Failed;
    };
    let Some(guid) = target.guid else {
        return WinSendOutcome::Failed;
    };

    let new_icon = thumb.and_then(|img| create_hicon_from_rgba(img.width, img.height, &img.rgba));

    let mut st = target.state.lock().unwrap_or_else(|e| e.into_inner());
    if !st.alive
        || target.hwnd == 0
        || item_seq < cancel_seq.load(Ordering::Acquire)
        || (!is_test && !enabled.load(Ordering::Acquire))
    {
        return WinSendOutcome::Failed;
    }

    // SAFETY: `NOTIFYICONDATAW` is a plain C POD struct initialized with zeroed fields and
    // exact `cbSize`; `target.hwnd` is guaranteed alive while `st.alive == true` under the mutex.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = target.hwnd as HWND;
    // Track-change balloons use `NIF_REALTIME` so Windows discards stale queued notifications
    // instead of popping old songs late; explicit Send Test omits it so tests always appear.
    nid.uFlags = if is_test {
        NIF_INFO | NIF_GUID
    } else {
        NIF_INFO | NIF_GUID | NIF_REALTIME
    };
    nid.guidItem = u128_to_win_guid(guid);
    // Win32 `NIF_INFO` dismisses the balloon if `szInfo` is empty, so fall back to app name
    // when a track carries no artist metadata.
    let effective_body = if body.is_empty() { "MotlySCL" } else { body };
    nid.szInfoTitle = encode_utf16_fixed::<64>(title);
    nid.szInfo = encode_utf16_fixed::<256>(effective_body);

    let used_custom_icon = if let Some(ref icon) = new_icon {
        nid.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        nid.hBalloonIcon = icon.raw();
        true
    } else {
        nid.dwInfoFlags = NIIF_NONE | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        false
    };

    let sent = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 };
    // Flush any tooltip update deferred while `target.state` was busy sending the balloon.
    target.flush_pending_tooltip(&st);
    if !sent {
        return WinSendOutcome::Failed;
    }

    // Replace retained handle AFTER `Shell_NotifyIconW` succeeds so the previous `HICON` drops
    // cleanly while the new `HICON` stays valid until Explorer renders it or TTL expires.
    st.balloon_icon = new_icon;
    if used_custom_icon {
        WinSendOutcome::SentWithIcon
    } else {
        WinSendOutcome::SentNoIcon
    }
}

fn set_tooltip_raw(hwnd: isize, guid: u128, tooltip: &str) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd as HWND;
    nid.uFlags = NIF_TIP | NIF_GUID;
    nid.guidItem = u128_to_win_guid(guid);
    nid.szTip = encode_utf16_fixed::<128>(tooltip);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 }
}

pub(super) fn clear(platform: &PlatformState) {
    let target = platform
        .target
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(t) = target {
        t.clear_balloon_and_icon();
    }
}

fn clear_balloon_raw(hwnd: isize, guid: u128) {
    if hwnd == 0 {
        return;
    }
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd as HWND;
    nid.uFlags = NIF_INFO | NIF_GUID;
    nid.guidItem = u128_to_win_guid(guid);
    // Win32 contract: setting empty `szInfo` with `NIF_INFO` dismisses any active balloon.
    nid.szInfo[0] = 0;
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Matches `windows_core::GUID::from_u128` used internally by `tray-icon 0.28`.
fn u128_to_win_guid(uuid: u128) -> GUID {
    GUID {
        data1: (uuid >> 96) as u32,
        data2: ((uuid >> 80) & 0xFFFF) as u16,
        data3: ((uuid >> 64) & 0xFFFF) as u16,
        data4: (uuid as u64).to_be_bytes(),
    }
}

/// Creates a 32-bit alpha `HICON` from RGBA8 pixels, freeing both intermediate GDI bitmaps
/// immediately before returning.
fn create_hicon_from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<OwnedHicon> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected_len {
        return None;
    }
    let bgra = rgba_to_bgra(rgba);

    // SAFETY: `BITMAPINFO` is a C POD struct; negative `biHeight` requests a top-down 32-bit DIB.
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width as i32;
    bmi.bmiHeader.biHeight = -(height as i32);
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let hbm_color = unsafe {
        CreateDIBSection(
            std::ptr::null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            std::ptr::null_mut(),
            0,
        )
    };
    if hbm_color.is_null() || bits_ptr.is_null() {
        if !hbm_color.is_null() {
            unsafe {
                DeleteObject(hbm_color);
            }
        }
        return None;
    }
    let color_guard = GdiObjGuard(hbm_color);

    unsafe {
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits_ptr as *mut u8, bgra.len());
    }

    // Win32 `CreateBitmap` requires WORD (16-bit) aligned scanlines for monochrome bitmaps
    // and leaves bits uninitialized when `lpBits` is null; supply an explicit all-zero AND mask.
    let mask_row_bytes = (width as usize).div_ceil(16).checked_mul(2)?;
    let mask_bits = vec![0u8; mask_row_bytes.checked_mul(height as usize)?];
    let hbm_mask =
        unsafe { CreateBitmap(width as i32, height as i32, 1, 1, mask_bits.as_ptr().cast()) };
    if hbm_mask.is_null() {
        return None;
    }
    let mask_guard = GdiObjGuard(hbm_mask);

    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_guard.0,
        hbmColor: color_guard.0,
    };
    let hicon = unsafe { CreateIconIndirect(&icon_info) };
    // `CreateIconIndirect` copies both bitmaps; `mask_guard` and `color_guard` free them on return.
    if hicon.is_null() {
        None
    } else {
        Some(OwnedHicon(hicon))
    }
}
