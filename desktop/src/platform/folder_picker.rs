// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Native cross-platform OS folder chooser (zero extra Cargo dependencies).
//!
//! Runs strictly on a dedicated `std::thread::Builder` OS thread (never on Tokio's compact
//! 4-thread blocking pool) behind a single-flight `AtomicBool` guard so rapid clicks cannot
//! spawn overlapping modal dialogs:
//! - **Windows**: modern Explorer `IFileOpenDialog` (`FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM |
//!   FOS_PATHMUSTEXIST`) via manual `#[repr(C)]` COM vtable on `windows-sys 0.61` (matching
//!   `platform/win_taskbar.rs`), STA `CoInitializeEx` (`S_OK` / `S_FALSE` paired with
//!   `CoUninitialize`, never calling `CoUninitialize` on `RPC_E_CHANGED_MODE`), RAII `Drop`
//!   guards for `Release()` and `CoTaskMemFree()`.
//! - **macOS**: `osascript` `choose folder` with prompt passed strictly via `on run argv`.
//! - **Linux**: `zenity --file-selection --directory` with `kdialog --getexistingdirectory`
//!   fallback (always paired with an in-app manual path box for minimal WMs).

use std::sync::atomic::{AtomicBool, Ordering};

static PICKER_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Returns `true` when a native OS folder picker dialog is currently open.
pub fn is_folder_picker_open() -> bool {
    PICKER_IN_FLIGHT.load(Ordering::Acquire)
}

/// Spawns the native OS folder chooser on a dedicated OS thread and invokes `on_done`
/// with the selected directory path (`None` on cancel/unavailable).
/// Returns `false` if a dialog is already open or thread spawn failed.
pub fn spawn_folder_picker<F>(title: String, on_done: F) -> bool
where
    F: FnOnce(Option<String>) + Send + 'static,
{
    if PICKER_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }

    let res = std::thread::Builder::new()
        .name("motly-folder-picker".into())
        .spawn(move || {
            struct FlightGuard;
            impl Drop for FlightGuard {
                fn drop(&mut self) {
                    PICKER_IN_FLIGHT.store(false, Ordering::Release);
                }
            }
            let _guard = FlightGuard;
            let picked = pick_folder_blocking(&title);
            // Clear `PICKER_IN_FLIGHT` BEFORE waking the UI thread so the Add Folder button
            // re-enables immediately on the woken frame.
            drop(_guard);
            on_done(picked);
        });

    if res.is_err() {
        PICKER_IN_FLIGHT.store(false, Ordering::Release);
        return false;
    }
    true
}

#[cfg(target_os = "windows")]
fn pick_folder_blocking(title: &str) -> Option<String> {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    use windows_sys::core::{GUID, HRESULT};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows_sys::Win32::UI::Shell::{
        FileOpenDialog, FILEOPENDIALOGOPTIONS, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
        FOS_PICKFOLDERS, SIGDN, SIGDN_FILESYSPATH,
    };

    const S_OK: HRESULT = 0;
    const S_FALSE: HRESULT = 1;
    const IID_IFILE_OPEN_DIALOG: GUID = GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960);

    /// Exact binary layout of `IFileDialog_Vtbl` (slots 0..=26) verified against Microsoft WinMD
    /// (`ShObjIdl_core.h` / `windows-0.62.2`). `IFileOpenDialog` inherits all 27 slots.
    #[repr(C)]
    struct IFileDialogVtbl {
        // IUnknown (0..=2)
        _query_interface: usize,
        _add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        // IModalWindow (3)
        show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
        // IFileDialog (4..=26)
        _set_file_types: usize,
        _set_file_type_index: usize,
        _get_file_type_index: usize,
        _advise: usize,
        _unadvise: usize,
        set_options: unsafe extern "system" fn(*mut c_void, FILEOPENDIALOGOPTIONS) -> HRESULT,
        get_options: unsafe extern "system" fn(*mut c_void, *mut FILEOPENDIALOGOPTIONS) -> HRESULT,
        _set_default_folder: usize,
        _set_folder: usize,
        _get_folder: usize,
        _get_current_selection: usize,
        _set_file_name: usize,
        _get_file_name: usize,
        set_title: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
        _set_ok_button_label: usize,
        _set_file_name_label: usize,
        get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
        _add_place: usize,
        _set_default_extension: usize,
        _close: usize,
        _set_client_guid: usize,
        _clear_client_data: usize,
        _set_filter: usize,
    }

    #[repr(C)]
    struct IFileDialogRaw {
        vtbl: *const IFileDialogVtbl,
    }

    /// Exact binary layout of `IShellItem_Vtbl` (slots 0..=7) verified against Microsoft WinMD.
    #[repr(C)]
    struct IShellItemVtbl {
        // IUnknown (0..=2)
        _query_interface: usize,
        _add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        // IShellItem (3..=7)
        _bind_to_handler: usize,
        _get_parent: usize,
        get_display_name: unsafe extern "system" fn(*mut c_void, SIGDN, *mut *mut u16) -> HRESULT,
        _get_attributes: usize,
        _compare: usize,
    }

    #[repr(C)]
    struct IShellItemRaw {
        vtbl: *const IShellItemVtbl,
    }

    struct ComInitGuard(bool);
    impl Drop for ComInitGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Paired strictly with a successful `S_OK` or `S_FALSE` `CoInitializeEx`
                // on this STA thread; never invoked on `RPC_E_CHANGED_MODE` or error.
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    struct DialogGuard(*mut IFileDialogRaw);
    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    if let Some(v) = (*self.0).vtbl.as_ref() {
                        (v.release)(self.0.cast::<c_void>());
                    }
                }
            }
        }
    }

    struct ShellItemGuard(*mut IShellItemRaw);
    impl Drop for ShellItemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    if let Some(v) = (*self.0).vtbl.as_ref() {
                        (v.release)(self.0.cast::<c_void>());
                    }
                }
            }
        }
    }

    struct CoTaskMemGuard(*mut u16);
    impl Drop for CoTaskMemGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CoTaskMemFree(self.0.cast::<c_void>());
                }
            }
        }
    }

    unsafe {
        let init_hr = CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        // `S_OK` (0) and `S_FALSE` (1) both increment the COM init refcount and require
        // `CoUninitialize()`; any negative HRESULT (including `RPC_E_CHANGED_MODE`) must not.
        let needs_uninit = init_hr == S_OK || init_hr == S_FALSE;
        let _com_guard = ComInitGuard(needs_uninit);
        if init_hr < 0 {
            return None;
        }

        let mut raw_dlg: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            &FileOpenDialog,
            null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IFILE_OPEN_DIALOG,
            &mut raw_dlg,
        );
        if hr < 0 || raw_dlg.is_null() {
            return None;
        }
        let dlg_guard = DialogGuard(raw_dlg.cast::<IFileDialogRaw>());
        let vtbl = (*dlg_guard.0).vtbl.as_ref()?;

        let mut opts: FILEOPENDIALOGOPTIONS = 0;
        if (vtbl.get_options)(raw_dlg, &mut opts) < 0 {
            return None;
        }
        let new_opts = opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
        if (vtbl.set_options)(raw_dlg, new_opts) < 0 {
            return None;
        }

        if !title.is_empty() {
            let mut wide: Vec<u16> = title.encode_utf16().collect();
            wide.push(0);
            let _ = (vtbl.set_title)(raw_dlg, wide.as_ptr());
        }

        // Pass NULL owner HWND on the dedicated STA thread so Explorer never attaches input
        // queues across threads and deadlocks winit's main message loop.
        if (vtbl.show)(raw_dlg, null_mut()) < 0 {
            return None;
        }

        let mut raw_item: *mut c_void = null_mut();
        if (vtbl.get_result)(raw_dlg, &mut raw_item) < 0 || raw_item.is_null() {
            return None;
        }
        let item_guard = ShellItemGuard(raw_item.cast::<IShellItemRaw>());
        let item_vtbl = (*item_guard.0).vtbl.as_ref()?;

        let mut psz: *mut u16 = null_mut();
        if (item_vtbl.get_display_name)(raw_item, SIGDN_FILESYSPATH, &mut psz) < 0 || psz.is_null()
        {
            return None;
        }
        let _mem_guard = CoTaskMemGuard(psz);

        let mut len = 0usize;
        while len < 32_768 && *psz.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(psz, len);
        let picked = String::from_utf16_lossy(slice);
        let trimmed = picked.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
}

#[cfg(target_os = "macos")]
fn pick_folder_blocking(title: &str) -> Option<String> {
    let prompt = if title.trim().is_empty() {
        "Select music folder"
    } else {
        title.trim()
    };
    // Pass prompt strictly via `on run argv` so localized text can never inject AppleScript.
    let output = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv\nPOSIX path of (choose folder with prompt (item 1 of argv))\nend run",
            "--",
            prompt,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = if trimmed.len() > 1 {
        trimmed.trim_end_matches('/')
    } else {
        trimmed
    };
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

#[cfg(target_os = "linux")]
fn pick_folder_blocking(title: &str) -> Option<String> {
    let dialog_title = if title.trim().is_empty() {
        "Select music folder"
    } else {
        title.trim()
    };
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());

    let title_arg = format!("--title={dialog_title}");
    let output = std::process::Command::new("zenity")
        .args(["--file-selection", "--directory", &title_arg])
        .output()
        .or_else(|_| {
            std::process::Command::new("kdialog")
                .args(["--getexistingdirectory", &home, &title_arg])
                .output()
        })
        .ok()?;

    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn pick_folder_blocking(_title: &str) -> Option<String> {
    None
}
