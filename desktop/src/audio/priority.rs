// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Real-time audio thread priority helpers.
//!
//! On Windows, promotes the CPAL/rodio playback callback thread into the Multimedia Class
//! Scheduler Service (MMCSS) `"Pro Audio"` task via `avrt.dll` (loaded strictly from
//! `System32` to prevent DLL hijacking), falling back safely to
//! `SetThreadPriority(THREAD_PRIORITY_HIGHEST)` when MMCSS is unavailable (bounded above
//! normal apps without risking `TIME_CRITICAL` priority inversion).
//! Also nudges the background audio device-management worker slightly above normal so
//! reconnects stay responsive under heavy CPU load on low-core laptops.

/// Result of attempting to promote the current audio callback thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioPriorityOutcome {
    /// Registered with Windows MMCSS (`"Pro Audio"`).
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    MmcssProAudio,
    /// Fallback to Win32 `THREAD_PRIORITY_HIGHEST`.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    HighestPriorityFallback,
    /// No-op on platforms whose audio backend already manages real-time scheduling,
    /// or when the OS declined priority elevation.
    Unchanged,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::AudioPriorityOutcome;
    use std::cell::{Cell, RefCell};
    use std::ptr::null_mut;
    use std::sync::OnceLock;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_HIGHEST,
    };

    type AvSetMmThreadCharacteristicsWFn =
        unsafe extern "system" fn(task_name: *const u16, task_index: *mut u32) -> HANDLE;
    type AvRevertMmThreadCharacteristicsFn = unsafe extern "system" fn(avrt_handle: HANDLE) -> BOOL;

    #[derive(Clone, Copy)]
    struct AvrtApi {
        set_characteristics: AvSetMmThreadCharacteristicsWFn,
        revert_characteristics: AvRevertMmThreadCharacteristicsFn,
    }

    static AVRT_API: OnceLock<Option<AvrtApi>> = OnceLock::new();

    /// UTF-16 null-terminated `"avrt.dll"`.
    const AVRT_DLL_WIDE: &[u16] = &[
        b'a' as u16,
        b'v' as u16,
        b'r' as u16,
        b't' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];

    /// UTF-16 null-terminated `"Pro Audio"`.
    const PRO_AUDIO_TASK_WIDE: &[u16] = &[
        b'P' as u16,
        b'r' as u16,
        b'o' as u16,
        b' ' as u16,
        b'A' as u16,
        b'u' as u16,
        b'd' as u16,
        b'i' as u16,
        b'o' as u16,
        0,
    ];

    fn load_avrt_api() -> Option<AvrtApi> {
        *AVRT_API.get_or_init(|| unsafe {
            // Restrict search strictly to System32 so no untrusted local DLL can be hijacked.
            let module = LoadLibraryExW(
                AVRT_DLL_WIDE.as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            let set_sym = GetProcAddress(module, b"AvSetMmThreadCharacteristicsW\0".as_ptr())?;
            let revert_sym = GetProcAddress(module, b"AvRevertMmThreadCharacteristics\0".as_ptr())?;
            Some(AvrtApi {
                set_characteristics: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    AvSetMmThreadCharacteristicsWFn,
                >(set_sym),
                revert_characteristics: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    AvRevertMmThreadCharacteristicsFn,
                >(revert_sym),
            })
        })
    }

    struct MmcssGuard {
        handle: HANDLE,
        revert: AvRevertMmThreadCharacteristicsFn,
    }

    impl Drop for MmcssGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    let _ = (self.revert)(self.handle);
                }
            }
        }
    }

    thread_local! {
        static CALLBACK_PROMOTED: Cell<bool> = const { Cell::new(false) };
        static MMCSS_GUARD: RefCell<Option<MmcssGuard>> = const { RefCell::new(None) };
    }

    #[inline]
    pub fn promote_audio_callback_thread() -> AudioPriorityOutcome {
        if CALLBACK_PROMOTED.with(Cell::get) {
            return AudioPriorityOutcome::Unchanged;
        }
        CALLBACK_PROMOTED.with(|flag| flag.set(true));

        if let Some(api) = load_avrt_api() {
            let mut task_index: u32 = 0;
            let handle =
                unsafe { (api.set_characteristics)(PRO_AUDIO_TASK_WIDE.as_ptr(), &mut task_index) };
            if !handle.is_null() {
                MMCSS_GUARD.with(|slot| {
                    *slot.borrow_mut() = Some(MmcssGuard {
                        handle,
                        revert: api.revert_characteristics,
                    });
                });
                return AudioPriorityOutcome::MmcssProAudio;
            }
        }

        let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
        if ok != 0 {
            AudioPriorityOutcome::HighestPriorityFallback
        } else {
            AudioPriorityOutcome::Unchanged
        }
    }

    pub fn promote_audio_worker_thread() {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::AudioPriorityOutcome;

    #[inline]
    pub fn promote_audio_callback_thread() -> AudioPriorityOutcome {
        AudioPriorityOutcome::Unchanged
    }

    #[inline]
    pub fn promote_audio_worker_thread() {}
}

/// Promotes the current real-time audio callback thread once per OS thread.
///
/// Fast-path overhead after the first sample on a thread is a single thread-local `bool` load.
#[inline]
pub fn promote_audio_callback_thread() -> AudioPriorityOutcome {
    imp::promote_audio_callback_thread()
}

/// Slightly elevates the non-callback audio device worker thread on Windows.
pub fn promote_audio_worker_thread() {
    imp::promote_audio_worker_thread();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promote_audio_threads_is_safe_and_idempotent() {
        // Run on a dedicated throwaway thread so any Windows MMCSS registration is cleanly
        // reverted on thread exit and does not alter the test harness thread priority.
        let handle = std::thread::spawn(|| {
            let first = promote_audio_callback_thread();
            let second = promote_audio_callback_thread();
            promote_audio_worker_thread();
            (first, second)
        });

        let (first, second) = handle.join().expect("priority test thread panicked");
        // Second call on the same thread hits the fast-path guard and is always a no-op.
        assert_eq!(second, AudioPriorityOutcome::Unchanged);
        #[cfg(not(target_os = "windows"))]
        assert_eq!(first, AudioPriorityOutcome::Unchanged);
        #[cfg(target_os = "windows")]
        let _ = first;
    }
}
