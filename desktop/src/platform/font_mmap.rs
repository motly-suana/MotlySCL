// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Read-only OS memory-mapped system font loader.
//!
//! Reading 13–45 MB CJK `.ttc`/`.ttf` system fonts via `std::fs::read` copies the
//! entire font collection into private heap RAM (`Vec<u8>`), inflating Windows Task
//! Manager's Private Working Set by 30–60+ MB the moment a single CJK track appears.
//!
//! Mapping immutable OS system font files read-only (`CreateFileMappingW` +
//! `MapViewOfFile` on Windows; `mmap(PROT_READ, MAP_SHARED)` on Unix) keeps font
//! data in OS-managed file-backed shared pages: Task Manager does not bill them as
//! private heap RAM, the kernel only faults in the 4 KB glyph pages actually touched,
//! and each mapped file is cached once for the process lifetime so repeated font
//! updates never re-read or double-allocate font buffers.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static FONT_MAP_CACHE: OnceLock<Mutex<HashMap<PathBuf, &'static [u8]>>> = OnceLock::new();

/// Loads a system font file as a zero-copy `'static` read-only mapping when supported,
/// falling back gracefully to an owned heap buffer if mapping is unavailable.
pub fn load_system_font_bytes(canonical_path: &Path) -> Option<Cow<'static, [u8]>> {
    let cache = FONT_MAP_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        if let Some(&slice) = guard.get(canonical_path) {
            return Some(Cow::Borrowed(slice));
        }
        if let Some(mapped) = map_file_readonly_static(canonical_path) {
            guard.insert(canonical_path.to_path_buf(), mapped);
            return Some(Cow::Borrowed(mapped));
        }
    }

    std::fs::read(canonical_path).ok().map(Cow::Owned)
}

#[cfg(target_os = "linux")]
fn advise_slice_dontneed(slice: &'static [u8]) {
    #[cfg(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64"
    ))]
    {
        if slice.is_empty() {
            return;
        }
        const MADV_DONTNEED: std::ffi::c_int = 4;
        extern "C" {
            fn madvise(
                addr: *mut std::ffi::c_void,
                length: usize,
                advice: std::ffi::c_int,
            ) -> std::ffi::c_int;
        }
        // SAFETY: `slice` is a page-aligned read-only file-backed `MAP_SHARED` mapping from
        // `mmap()`. On Linux, `MADV_DONTNEED` on a shared file mapping only clears PTEs to
        // reduce RSS; future reads transparently repopulate the exact file contents from cache.
        unsafe {
            let _ = madvise(
                slice.as_ptr() as *mut std::ffi::c_void,
                slice.len(),
                MADV_DONTNEED,
            );
        }
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64"
    )))]
    let _ = slice;
}

/// Advises the Linux kernel to unmap resident PTEs for cached system font files that are
/// no longer referenced by the active `FontDefinitions` (e.g. after unloading a CJK pack).
/// Active UI font files remain resident for zero page-fault overhead during rendering.
pub fn advise_dontneed_unused(keep_paths: &HashSet<PathBuf>) {
    #[cfg(target_os = "linux")]
    {
        let slices: Vec<&'static [u8]> = {
            let Some(cache) = FONT_MAP_CACHE.get() else {
                return;
            };
            let Ok(guard) = cache.lock() else {
                return;
            };
            guard
                .iter()
                .filter(|(path, _)| !keep_paths.contains(*path))
                .map(|(_, &slice)| slice)
                .collect()
        };
        for slice in slices {
            advise_slice_dontneed(slice);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = keep_paths;
    }
}

/// Advises the Linux kernel to unmap resident PTEs for ALL cached read-only system font
/// mappings when entering Tray or Minimized sleep (0 Hz rendering).
pub fn advise_dontneed_all() {
    #[cfg(target_os = "linux")]
    {
        let slices: Vec<&'static [u8]> = {
            let Some(cache) = FONT_MAP_CACHE.get() else {
                return;
            };
            let Ok(guard) = cache.lock() else {
                return;
            };
            guard.values().copied().collect()
        };
        for slice in slices {
            advise_slice_dontneed(slice);
        }
    }
}

#[cfg(target_os = "windows")]
fn map_file_readonly_static(path: &Path) -> Option<&'static [u8]> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, GetFileSizeEx, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let file = CreateFileW(
            wide.as_ptr(),
            FILE_GENERIC_READ,
            FILE_SHARE_READ,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if file == INVALID_HANDLE_VALUE || file.is_null() {
            return None;
        }

        let mut size_i64: i64 = 0;
        if GetFileSizeEx(file, &mut size_i64) == 0 || size_i64 <= 0 {
            CloseHandle(file);
            return None;
        }
        let Ok(len) = usize::try_from(size_i64) else {
            CloseHandle(file);
            return None;
        };

        let mapping = CreateFileMappingW(
            file,
            std::ptr::null(),
            PAGE_READONLY,
            0,
            0,
            std::ptr::null(),
        );
        // Safe to close the file handle once the section object holds its reference.
        CloseHandle(file);
        if mapping.is_null() {
            return None;
        }

        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len);
        // Safe to close the mapping handle once the view is mapped into the address space.
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }

        // Intentional process-lifetime read-only view of an OS system font file.
        Some(std::slice::from_raw_parts(view.Value as *const u8, len))
    }
}

#[cfg(unix)]
fn map_file_readonly_static(path: &Path) -> Option<&'static [u8]> {
    use std::fs::File;
    use std::os::unix::io::AsRawFd;

    const PROT_READ: i32 = 1;
    const MAP_SHARED: i32 = 1;

    extern "C" {
        fn mmap(
            addr: *mut std::ffi::c_void,
            length: usize,
            prot: i32,
            flags: i32,
            fd: i32,
            offset: i64,
        ) -> *mut std::ffi::c_void;
    }

    let file = File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if len == 0 {
        return None;
    }
    let ptr = unsafe {
        mmap(
            std::ptr::null_mut(),
            len,
            PROT_READ,
            MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    let map_failed = (-1isize) as *mut std::ffi::c_void;
    if ptr.is_null() || ptr == map_failed {
        return None;
    }
    // `file` can safely close after `mmap`; the kernel retains the vnode reference
    // for the lifetime of this process-scoped read-only mapping.
    Some(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) })
}

#[cfg(not(any(target_os = "windows", unix)))]
fn map_file_readonly_static(_path: &Path) -> Option<&'static [u8]> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    #[test]
    fn maps_file_readonly_and_reuses_cached_static_slice() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "motly_font_mmap_{}_{}.bin",
            std::process::id(),
            seq
        ));
        let payload = b"OTTO-test-font-header-payload-1234567890";
        std::fs::write(&path, payload).expect("write temp font");

        let first = load_system_font_bytes(&path).expect("first map");
        let second = load_system_font_bytes(&path).expect("second map");
        assert_eq!(first.as_ref(), payload);
        assert_eq!(second.as_ref(), payload);
        assert!(matches!(first, Cow::Borrowed(_)));
        assert_eq!(first.as_ptr(), second.as_ptr());

        // Advising MADV_DONTNEED on read-only MAP_SHARED font pages preserves file contents.
        let mut keep = HashSet::new();
        advise_dontneed_unused(&keep);
        assert_eq!(first.as_ref(), payload);
        keep.insert(path.clone());
        advise_dontneed_unused(&keep);
        advise_dontneed_all();
        assert_eq!(second.as_ref(), payload);

        let _ = std::fs::remove_file(&path);
    }
}
