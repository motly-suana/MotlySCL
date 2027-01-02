// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Single-instance process guard & activation IPC for Linux, macOS, and Windows.
//!
//! Prevents launching duplicate MotlySCL windows or duplicate system tray / menu-bar icons:
//! - On Linux & macOS: uses a kernel-enforced exclusive lockfile (`File::try_lock`) paired with
//!   a `0o600` Unix domain socket (`UnixListener`) inside a per-user runtime directory.
//! - On Windows: uses a per-user `Local\MotlySCL-*` named mutex (`CreateMutexW`) paired
//!   with a local named pipe (`\\.\pipe\MotlySCL-IPC-*`, `PIPE_REJECT_REMOTE_CLIENTS`)
//!   and `AllowSetForegroundWindow(pid)` so the running instance raises cleanly above other windows.

use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::platform::tray::sanitize_activation_token;

/// Wakeup handler triggered when another process asks this instance to raise its window,
/// optionally carrying a compositor-issued `XDG_ACTIVATION_TOKEN` (Wayland/X11).
pub type WakeCallback = Arc<dyn Fn(Option<String>) + Send + Sync>;

#[derive(Default)]
struct ActivateSlotInner {
    callback: Option<WakeCallback>,
    pending: Option<Option<String>>,
}

/// Shared slot allowing background single-instance IPC to wake the UI event loop once ready,
/// while buffering an early activation (and its token) that arrives before the event loop attaches.
/// Uses a single mutex so `attach` and `trigger_with_token` never suffer a lost-wakeup race.
#[derive(Clone, Default)]
pub struct ActivateSlot {
    inner: Arc<Mutex<ActivateSlotInner>>,
}

impl ActivateSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn attach(&self, cb: WakeCallback) {
        let queued = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.callback = Some(cb.clone());
            guard.pending.take()
        };
        if let Some(token) = queued {
            cb(token);
        }
    }

    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn trigger(&self) {
        self.trigger_with_token(None);
    }

    pub fn trigger_with_token(&self, token: Option<String>) {
        let token = sanitize_activation_token(token);
        let action = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cb) = guard.callback.clone() {
                guard.pending = None;
                Some((cb, token))
            } else {
                guard.pending = Some(token);
                None
            }
        };
        if let Some((cb, token)) = action {
            cb(token);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn encode_activate_message(token: Option<&str>) -> Vec<u8> {
    match sanitize_activation_token(token.map(str::to_string)) {
        Some(clean) => format!("ACTIVATE {clean}\n").into_bytes(),
        None => b"ACTIVATE\n".to_vec(),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn parse_activate_message(raw: &[u8]) -> Option<Option<String>> {
    let text = std::str::from_utf8(raw).ok()?;
    let line = text.lines().next()?.trim_end_matches('\r');
    if line == "ACTIVATE" {
        return Some(None);
    }
    let rest = line.strip_prefix("ACTIVATE ")?;
    Some(sanitize_activation_token(Some(rest.to_string())))
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows", test))]
const ACTIVATE_READ_BUDGET: std::time::Duration = std::time::Duration::from_millis(300);

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn read_activate_message_with_deadline<R, F>(
    reader: &mut R,
    deadline: std::time::Instant,
    mut set_timeout: F,
) -> Option<Option<String>>
where
    R: std::io::Read,
    F: FnMut(&mut R, std::time::Duration),
{
    let mut buf = [0u8; 384];
    let mut total = 0usize;
    while total < buf.len() {
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            break;
        };
        if remaining.is_zero() {
            break;
        }
        set_timeout(reader, remaining);
        match reader.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                if buf[..total].contains(&b'\n') {
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    parse_activate_message(&buf[..total])
}

pub enum InstanceOutcome {
    Primary(InstanceGuard),
    ActivatedExisting,
}

/// Computes a stable 64-bit hex scope key from `cfg_path` using pure string normalization
/// (no filesystem `canonicalize()` dependency), so first-launch locking before `mkdir`/migration
/// matches subsequent launches identically while independent portable profiles stay isolated.
#[cfg(test)]
pub fn instance_scope_key(cfg_path: &Path) -> String {
    let norm = crate::paths::normalize_scope_path(cfg_path, cfg!(target_os = "windows"));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in norm.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imp {
    use super::*;
    use std::fs::{self, File, OpenOptions, Permissions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::thread::JoinHandle;
    use std::time::Duration;

    pub struct InstanceGuard {
        lock_file: Option<File>,
        sock_path: PathBuf,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            let _ = UnixStream::connect(&self.sock_path);
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
            let _ = fs::remove_file(&self.sock_path);
            drop(self.lock_file.take());
        }
    }

    pub(super) fn ensure_private_runtime_dir(
        dir: PathBuf,
        expected_uid: u32,
    ) -> Result<PathBuf, String> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};

        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = fs::create_dir_all(parent);
        }
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(format!("create runtime dir: {err}")),
        }
        let meta = fs::symlink_metadata(&dir)
            .map_err(|e| format!("stat runtime dir {}: {e}", dir.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("unsafe runtime path {}", dir.display()));
        }
        if meta.uid() != expected_uid {
            return Err(format!("runtime dir {} owned by wrong uid", dir.display()));
        }
        if meta.mode() & 0o777 != 0o700 {
            fs::set_permissions(&dir, Permissions::from_mode(0o700))
                .map_err(|e| format!("chmod runtime dir {}: {e}", dir.display()))?;
        }
        Ok(dir)
    }

    #[cfg(target_os = "linux")]
    fn is_private_owned_dir(path: &Path, expected_uid: u32) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        !meta.file_type().is_symlink()
            && meta.is_dir()
            && meta.uid() == expected_uid
            && (meta.mode() & 0o077) == 0
    }

    #[cfg(target_os = "linux")]
    fn resolve_runtime_dir(cfg_path: &Path) -> Result<PathBuf, String> {
        let uid = crate::platform::unix_effective_uid();
        if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(xdg);
            if is_private_owned_dir(&p, uid) {
                return Ok(p);
            }
        }
        let uid_dir = PathBuf::from(format!("/run/user/{uid}"));
        if is_private_owned_dir(&uid_dir, uid) {
            return Ok(uid_dir);
        }
        if let Some(parent) = cfg_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let candidate = parent.join("runtime");
            if candidate
                .join("motly-scl-0123456789abcdef.sock")
                .as_os_str()
                .len()
                < 104
            {
                return ensure_private_runtime_dir(candidate, uid);
            }
        }
        let fallback = std::env::temp_dir().join(format!("motly-scl-uid-{uid}"));
        ensure_private_runtime_dir(fallback, uid)
    }

    #[cfg(target_os = "macos")]
    fn current_macos_uid(cfg_path: &Path) -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        if let Some(parent) = cfg_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            if let Ok(meta) = fs::metadata(parent) {
                return Some(meta.uid());
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            if let Ok(meta) = fs::metadata(home) {
                return Some(meta.uid());
            }
        }
        if let Ok(meta) = fs::metadata(std::env::temp_dir()) {
            return Some(meta.uid());
        }
        None
    }

    /// Ensures a private per-user runtime directory on macOS whose Unix socket path stays safely
    /// below Darwin's `104`-byte `sun_path` limit without reading `/proc/self`.
    #[cfg(target_os = "macos")]
    fn resolve_runtime_dir(cfg_path: &Path, scope_key: &str) -> Result<PathBuf, String> {
        let expected_uid = current_macos_uid(cfg_path)
            .ok_or_else(|| "cannot resolve user uid for runtime dir".to_string())?;
        let suffix = format!("motly-{expected_uid}");
        let sock_name = format!("m-{scope_key}.sock");
        let preferred = std::env::temp_dir().join(&suffix);
        let candidate = if preferred.join(&sock_name).as_os_str().len() < 100 {
            preferred
        } else {
            PathBuf::from(format!("/tmp/{suffix}"))
        };

        ensure_private_runtime_dir(candidate, expected_uid)
    }

    fn current_process_activation_token() -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            sanitize_activation_token(std::env::var("XDG_ACTIVATION_TOKEN").ok())
                .or_else(|| sanitize_activation_token(std::env::var("DESKTOP_STARTUP_ID").ok()))
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    fn notify_existing_instance(sock_path: &Path) -> bool {
        let token = current_process_activation_token();
        let payload = encode_activate_message(token.as_deref());
        for _ in 0..12 {
            match UnixStream::connect(sock_path) {
                Ok(mut stream) => {
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(400)));
                    if stream.write_all(&payload).is_ok() {
                        let _ = stream.flush();
                        let mut ack = [0u8; 8];
                        let _ = stream.read(&mut ack);
                    }
                    return true;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        false
    }

    #[cfg(test)]
    pub fn acquire_or_activate(
        cfg_path: &Path,
        activate: ActivateSlot,
    ) -> Result<InstanceOutcome, String> {
        let key = instance_scope_key(cfg_path);
        acquire_or_activate_with_key(&key, cfg_path, activate)
    }

    pub fn acquire_or_activate_with_key(
        key: &str,
        cfg_path: &Path,
        activate: ActivateSlot,
    ) -> Result<InstanceOutcome, String> {
        #[cfg(target_os = "macos")]
        let (dir, lock_name, sock_name) = (
            resolve_runtime_dir(cfg_path, key)?,
            format!("m-{key}.lock"),
            format!("m-{key}.sock"),
        );
        #[cfg(target_os = "linux")]
        let (dir, lock_name, sock_name) = (
            resolve_runtime_dir(cfg_path)?,
            format!("motly-scl-{key}.lock"),
            format!("motly-scl-{key}.sock"),
        );
        let lock_path = dir.join(lock_name);
        let sock_path = dir.join(sock_name);

        let lock_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(crate::platform::unix_o_nofollow())
            .open(&lock_path)
            .map_err(|e| format!("open instance lock {}: {e}", lock_path.display()))?;

        match lock_file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                let _ = notify_existing_instance(&sock_path);
                return Ok(InstanceOutcome::ActivatedExisting);
            }
            Err(fs::TryLockError::Error(e)) => {
                return Err(format!("lock instance file: {e}"));
            }
        }

        let _ = fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path)
            .map_err(|e| format!("bind instance socket {}: {e}", sock_path.display()))?;
        let _ = fs::set_permissions(&sock_path, Permissions::from_mode(0o600));

        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = shutdown.clone();
        let thread = std::thread::Builder::new()
            .name("single-instance-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut conn) = stream else {
                        continue;
                    };
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    let deadline = std::time::Instant::now() + ACTIVATE_READ_BUDGET;
                    if let Some(token) =
                        read_activate_message_with_deadline(&mut conn, deadline, |s, rem| {
                            let _ = s.set_read_timeout(Some(rem));
                        })
                    {
                        activate.trigger_with_token(token);
                        let _ = conn.write_all(b"OK\n");
                        let _ = conn.flush();
                    }
                }
            })
            .ok();

        Ok(InstanceOutcome::Primary(InstanceGuard {
            lock_file: Some(lock_file),
            sock_path,
            shutdown,
            thread,
        }))
    }

    pub(crate) struct InstalledAppMutexGuard;

    pub(crate) fn acquire_installed_app_mutex() -> Option<InstalledAppMutexGuard> {
        Some(InstalledAppMutexGuard)
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::thread::JoinHandle;
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
        ERROR_INSUFFICIENT_BUFFER, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        GENERIC_ALL, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::{
        AddAccessAllowedAce, GetLengthSid, GetTokenInformation, InitializeAcl,
        InitializeSecurityDescriptor, IsValidSid, SetSecurityDescriptorDacl, TokenUser,
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        SECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE,
        FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
        WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, GetCurrentProcess, OpenProcessToken, ResetEvent, SetEvent,
        WaitForMultipleObjects, INFINITE,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

    fn to_wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct RawHandle(isize);

    /// Owns an explicit current-user-only DACL (`SECURITY_DESCRIPTOR` + `ACL` + `TOKEN_USER`)
    /// so `CreateNamedPipeW` restricts local IPC access strictly to the current user SID.
    struct CurrentUserPipeSecurity {
        _token_buf: Vec<u64>,
        _acl_buf: Vec<u32>,
        sd: Box<SECURITY_DESCRIPTOR>,
    }

    impl CurrentUserPipeSecurity {
        fn build() -> Option<Self> {
            let mut token_handle: HANDLE = ptr::null_mut();
            let opened =
                unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token_handle) };
            if opened == 0 || token_handle.is_null() {
                return None;
            }
            struct TokenGuard(HANDLE);
            impl Drop for TokenGuard {
                fn drop(&mut self) {
                    unsafe {
                        let _ = CloseHandle(self.0);
                    }
                }
            }
            let _token_guard = TokenGuard(token_handle);

            let mut needed_bytes: u32 = 0;
            let _ = unsafe {
                GetTokenInformation(
                    token_handle,
                    TokenUser,
                    ptr::null_mut(),
                    0,
                    &mut needed_bytes,
                )
            };
            if needed_bytes == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
                return None;
            }
            let word_len = (needed_bytes as usize).div_ceil(size_of::<u64>());
            let mut token_buf = vec![0u64; word_len];
            let mut returned: u32 = 0;
            let ok = unsafe {
                GetTokenInformation(
                    token_handle,
                    TokenUser,
                    token_buf.as_mut_ptr() as *mut c_void,
                    (word_len * size_of::<u64>()) as u32,
                    &mut returned,
                )
            };
            if ok == 0 || (returned as usize) < size_of::<TOKEN_USER>() {
                return None;
            }
            let user_sid = unsafe { (*(token_buf.as_ptr() as *const TOKEN_USER)).User.Sid };
            if user_sid.is_null() || unsafe { IsValidSid(user_sid) } == 0 {
                return None;
            }
            let sid_len = unsafe { GetLengthSid(user_sid) } as usize;
            if sid_len == 0 {
                return None;
            }
            let acl_bytes = (size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() - size_of::<u32>()
                + sid_len
                + 3)
                & !3;
            let mut acl_buf = vec![0u32; acl_bytes / size_of::<u32>()];
            let acl_ptr = acl_buf.as_mut_ptr() as *mut ACL;
            if unsafe { InitializeAcl(acl_ptr, acl_bytes as u32, ACL_REVISION) } == 0 {
                return None;
            }
            if unsafe { AddAccessAllowedAce(acl_ptr, ACL_REVISION, GENERIC_ALL, user_sid) } == 0 {
                return None;
            }

            let mut sd: Box<SECURITY_DESCRIPTOR> = Box::new(unsafe { zeroed() });
            let sd_ptr = (&mut *sd as *mut SECURITY_DESCRIPTOR) as PSECURITY_DESCRIPTOR;
            if unsafe { InitializeSecurityDescriptor(sd_ptr, SECURITY_DESCRIPTOR_REVISION) } == 0 {
                return None;
            }
            if unsafe { SetSecurityDescriptorDacl(sd_ptr, 1, acl_ptr, 0) } == 0 {
                return None;
            }

            Some(Self {
                _token_buf: token_buf,
                _acl_buf: acl_buf,
                sd,
            })
        }

        fn as_security_attributes(&mut self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: (&mut *self.sd as *mut SECURITY_DESCRIPTOR) as *mut c_void,
                bInheritHandle: 0,
            }
        }
    }

    enum ConnectOutcome {
        Connected,
        Retry,
        Shutdown,
    }

    fn wait_overlapped_or_shutdown(
        ph: HANDLE,
        ov: &OVERLAPPED,
        io_event: HANDLE,
        shutdown_event: HANDLE,
        timeout_ms: u32,
    ) -> Option<u32> {
        let handles = [io_event, shutdown_event];
        let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) };
        if wait == WAIT_OBJECT_0 {
            let mut transferred: u32 = 0;
            if unsafe { GetOverlappedResult(ph, ov, &mut transferred, 0) } != 0 {
                return Some(transferred);
            }
            return None;
        }
        // Cancel pending kernel I/O and synchronize completion before `ov`/stack buffer drop.
        unsafe {
            let _ = CancelIoEx(ph, ov);
            let mut ignored: u32 = 0;
            let _ = GetOverlappedResult(ph, ov, &mut ignored, 1);
        }
        None
    }

    fn overlapped_connect(
        ph: HANDLE,
        io_event: HANDLE,
        shutdown_event: HANDLE,
        stop_flag: &AtomicBool,
    ) -> ConnectOutcome {
        unsafe {
            let _ = ResetEvent(io_event);
        }
        let mut ov = OVERLAPPED {
            hEvent: io_event,
            ..Default::default()
        };
        let ok = unsafe { ConnectNamedPipe(ph, &mut ov) };
        if ok != 0 {
            return ConnectOutcome::Connected;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_PIPE_CONNECTED {
            return ConnectOutcome::Connected;
        }
        if err == ERROR_IO_PENDING {
            return match wait_overlapped_or_shutdown(ph, &ov, io_event, shutdown_event, INFINITE) {
                Some(_) => ConnectOutcome::Connected,
                None if stop_flag.load(Ordering::Acquire) => ConnectOutcome::Shutdown,
                None => ConnectOutcome::Retry,
            };
        }
        ConnectOutcome::Retry
    }

    fn overlapped_read_bounded(
        ph: HANDLE,
        io_event: HANDLE,
        shutdown_event: HANDLE,
        buf: &mut [u8],
        timeout_ms: u32,
    ) -> Option<usize> {
        unsafe {
            let _ = ResetEvent(io_event);
        }
        let mut ov = OVERLAPPED {
            hEvent: io_event,
            ..Default::default()
        };
        let mut read: u32 = 0;
        let ok = unsafe { ReadFile(ph, buf.as_mut_ptr(), buf.len() as u32, &mut read, &mut ov) };
        if ok != 0 {
            return Some(read as usize);
        }
        if unsafe { GetLastError() } == ERROR_IO_PENDING {
            return wait_overlapped_or_shutdown(ph, &ov, io_event, shutdown_event, timeout_ms)
                .map(|n| n as usize);
        }
        None
    }

    fn overlapped_write_bounded(
        ph: HANDLE,
        io_event: HANDLE,
        shutdown_event: HANDLE,
        data: &[u8],
        timeout_ms: u32,
    ) -> bool {
        unsafe {
            let _ = ResetEvent(io_event);
        }
        let mut ov = OVERLAPPED {
            hEvent: io_event,
            ..Default::default()
        };
        let mut written: u32 = 0;
        let ok = unsafe { WriteFile(ph, data.as_ptr(), data.len() as u32, &mut written, &mut ov) };
        if ok != 0 {
            return true;
        }
        if unsafe { GetLastError() } == ERROR_IO_PENDING {
            return wait_overlapped_or_shutdown(ph, &ov, io_event, shutdown_event, timeout_ms)
                .is_some();
        }
        false
    }

    pub struct InstanceGuard {
        mutex: RawHandle,
        shutdown_event: RawHandle,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            if self.shutdown_event.0 != 0 {
                unsafe {
                    let _ = SetEvent(self.shutdown_event.0 as HANDLE);
                }
            }
            if let Some(h) = self.thread.take() {
                let _ = h.join();
            }
            unsafe {
                if self.shutdown_event.0 != 0 {
                    let _ = CloseHandle(self.shutdown_event.0 as HANDLE);
                }
                if self.mutex.0 != 0 {
                    let _ = CloseHandle(self.mutex.0 as HANDLE);
                }
            }
        }
    }

    fn notify_existing_pipe(pipe_w: &[u16]) -> bool {
        for _ in 0..12 {
            let handle = unsafe {
                CreateFileW(
                    pipe_w.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    0,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                unsafe {
                    let mut server_pid: u32 = 0;
                    if GetNamedPipeServerProcessId(handle, &mut server_pid) != 0 && server_pid != 0
                    {
                        let _ = AllowSetForegroundWindow(server_pid);
                    }
                    let msg = b"ACTIVATE\n";
                    let mut written: u32 = 0;
                    let _ = WriteFile(
                        handle,
                        msg.as_ptr(),
                        msg.len() as u32,
                        &mut written,
                        ptr::null_mut(),
                    );
                    let _ = FlushFileBuffers(handle);
                    let mut ack = [0u8; 8];
                    let mut read: u32 = 0;
                    let _ = ReadFile(
                        handle,
                        ack.as_mut_ptr(),
                        ack.len() as u32,
                        &mut read,
                        ptr::null_mut(),
                    );
                    let _ = CloseHandle(handle);
                }
                return true;
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                unsafe {
                    let _ = WaitNamedPipeW(pipe_w.as_ptr(), 50);
                }
            } else if err == ERROR_FILE_NOT_FOUND {
                std::thread::sleep(std::time::Duration::from_millis(50));
            } else {
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        }
        false
    }

    pub(crate) struct InstalledAppMutexGuard {
        handle: HANDLE,
    }

    impl Drop for InstalledAppMutexGuard {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
            }
        }
    }

    /// Holds the fixed per-user named mutex `Local\MotlySCL_Setup_Running` while running in
    /// Installed mode (including Scoop) so Inno Setup's `AppMutex=MotlySCL_Setup_Running`
    /// detects the running app before uninstalling or purging `%LOCALAPPDATA%\MotlySCL`.
    pub(crate) fn acquire_installed_app_mutex() -> Option<InstalledAppMutexGuard> {
        let mutex_w = to_wide_z("Local\\MotlySCL_Setup_Running");
        let handle = unsafe { CreateMutexW(ptr::null(), 0, mutex_w.as_ptr()) };
        if handle.is_null() {
            None
        } else {
            Some(InstalledAppMutexGuard { handle })
        }
    }

    #[cfg(test)]
    pub fn acquire_or_activate(
        cfg_path: &Path,
        activate: ActivateSlot,
    ) -> Result<InstanceOutcome, String> {
        let key = instance_scope_key(cfg_path);
        acquire_or_activate_with_key(&key, cfg_path, activate)
    }

    pub fn acquire_or_activate_with_key(
        key: &str,
        _cfg_path: &Path,
        activate: ActivateSlot,
    ) -> Result<InstanceOutcome, String> {
        let mutex_w = to_wide_z(&format!("Local\\MotlySCL-SingleInstance-{key}"));
        let pipe_w = to_wide_z(&format!("\\\\.\\pipe\\MotlySCL-IPC-{key}"));

        let mutex_handle = unsafe { CreateMutexW(ptr::null(), 0, mutex_w.as_ptr()) };
        if mutex_handle.is_null() {
            return Err(format!("CreateMutexW failed: {}", unsafe {
                GetLastError()
            }));
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            unsafe {
                let _ = CloseHandle(mutex_handle);
            }
            let _ = notify_existing_pipe(&pipe_w);
            return Ok(InstanceOutcome::ActivatedExisting);
        }

        let mut pipe_sec = CurrentUserPipeSecurity::build();
        let sa = pipe_sec
            .as_mut()
            .map(CurrentUserPipeSecurity::as_security_attributes);
        let sa_ptr = sa
            .as_ref()
            .map_or(ptr::null(), |s| s as *const SECURITY_ATTRIBUTES);

        let pipe_handle = unsafe {
            CreateNamedPipeW(
                pipe_w.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64,
                64,
                0,
                sa_ptr,
            )
        };
        drop(sa);
        drop(pipe_sec);
        if pipe_handle == INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(mutex_handle);
            }
            return Err(format!("CreateNamedPipeW failed: {}", unsafe {
                GetLastError()
            }));
        }

        let io_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        let shutdown_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if io_event.is_null() || shutdown_event.is_null() {
            unsafe {
                if !io_event.is_null() {
                    let _ = CloseHandle(io_event);
                }
                if !shutdown_event.is_null() {
                    let _ = CloseHandle(shutdown_event);
                }
                let _ = CloseHandle(pipe_handle);
                let _ = CloseHandle(mutex_handle);
            }
            return Err(format!("CreateEventW failed: {}", unsafe {
                GetLastError()
            }));
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let stop_flag = shutdown.clone();
        let pipe_raw = RawHandle(pipe_handle as isize);
        let io_evt_raw = RawHandle(io_event as isize);
        let stop_evt_raw = RawHandle(shutdown_event as isize);
        let io_timeout_ms = ACTIVATE_READ_BUDGET.as_millis() as u32;
        let thread = std::thread::Builder::new()
            .name("single-instance-ipc".into())
            .spawn(move || {
                let ph = pipe_raw.0 as HANDLE;
                let io_evt = io_evt_raw.0 as HANDLE;
                let stop_evt = stop_evt_raw.0 as HANDLE;
                while !stop_flag.load(Ordering::Acquire) {
                    match overlapped_connect(ph, io_evt, stop_evt, &stop_flag) {
                        ConnectOutcome::Connected => {}
                        ConnectOutcome::Shutdown => break,
                        ConnectOutcome::Retry => {
                            std::thread::sleep(std::time::Duration::from_millis(50));
                            continue;
                        }
                    }
                    if stop_flag.load(Ordering::Acquire) {
                        unsafe {
                            let _ = DisconnectNamedPipe(ph);
                        }
                        break;
                    }
                    let mut buf = [0u8; 32];
                    if let Some(read) =
                        overlapped_read_bounded(ph, io_evt, stop_evt, &mut buf, io_timeout_ms)
                    {
                        if read > 0
                            && !stop_flag.load(Ordering::Acquire)
                            && buf[..read].starts_with(b"ACTIVATE")
                        {
                            activate.trigger();
                            let _ = overlapped_write_bounded(
                                ph,
                                io_evt,
                                stop_evt,
                                b"OK\n",
                                io_timeout_ms,
                            );
                        }
                    }
                    unsafe {
                        let _ = DisconnectNamedPipe(ph);
                    }
                }
                unsafe {
                    let _ = CloseHandle(io_evt);
                    let _ = CloseHandle(ph);
                }
            });
        let (thread, guard_stop_evt) = match thread {
            Ok(h) => (Some(h), RawHandle(shutdown_event as isize)),
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(io_event);
                    let _ = CloseHandle(shutdown_event);
                    let _ = CloseHandle(pipe_handle);
                }
                (None, RawHandle(0))
            }
        };

        Ok(InstanceOutcome::Primary(InstanceGuard {
            mutex: RawHandle(mutex_handle as isize),
            shutdown_event: guard_stop_evt,
            shutdown,
            thread,
        }))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod imp {
    use super::*;

    pub struct InstanceGuard;

    #[cfg(test)]
    pub fn acquire_or_activate(
        _cfg_path: &Path,
        _activate: ActivateSlot,
    ) -> Result<InstanceOutcome, String> {
        Ok(InstanceOutcome::Primary(InstanceGuard))
    }

    pub fn acquire_or_activate_with_key(
        _key: &str,
        _cfg_path: &Path,
        _activate: ActivateSlot,
    ) -> Result<InstanceOutcome, String> {
        Ok(InstanceOutcome::Primary(InstanceGuard))
    }

    pub(crate) struct InstalledAppMutexGuard;

    pub(crate) fn acquire_installed_app_mutex() -> Option<InstalledAppMutexGuard> {
        Some(InstalledAppMutexGuard)
    }
}

pub(crate) use imp::acquire_installed_app_mutex;
#[cfg(test)]
pub use imp::acquire_or_activate;
pub use imp::{acquire_or_activate_with_key, InstanceGuard};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn scope_key_is_deterministic_and_separates_portable_profiles() {
        let a1 = instance_scope_key(Path::new("/home/u/.config/MotlySCL/config.json"));
        let a2 = instance_scope_key(Path::new("/home/u/.config/MotlySCL/config.json"));
        let b = instance_scope_key(Path::new("/opt/portable/config.json"));
        assert_eq!(a1, a2);
        assert_eq!(a1.len(), 16);
        assert_ne!(a1, b);
    }

    #[test]
    fn activate_slot_buffers_early_wake_and_token_until_event_loop_attaches() {
        let slot = ActivateSlot::new();
        let seen = Arc::new(Mutex::new(Vec::<Option<String>>::new()));

        slot.trigger_with_token(Some("kwin-early-1".into()));
        let seen_cb = seen.clone();
        slot.attach(Arc::new(move |tok| {
            seen_cb.lock().unwrap().push(tok);
        }));
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some("kwin-early-1".to_string())]
        );

        slot.trigger();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![Some("kwin-early-1".to_string()), None]
        );
    }

    #[test]
    fn activate_ipc_message_round_trips_and_sanitizes_tokens() {
        assert_eq!(encode_activate_message(None), b"ACTIVATE\n");
        assert_eq!(parse_activate_message(b"ACTIVATE\n"), Some(None));
        assert_eq!(parse_activate_message(b"ACTIVATE\r\n"), Some(None));

        let msg = encode_activate_message(Some("kwin-abc-123"));
        assert_eq!(msg, b"ACTIVATE kwin-abc-123\n");
        assert_eq!(
            parse_activate_message(&msg),
            Some(Some("kwin-abc-123".to_string()))
        );

        // Control chars / whitespace / oversized tokens degrade safely to `Some(None)` (still wakes).
        assert_eq!(encode_activate_message(Some("bad\nINJECT")), b"ACTIVATE\n");
        assert_eq!(parse_activate_message(b"ACTIVATE bad token\n"), Some(None));
        assert_eq!(parse_activate_message(b"NOPE\n"), None);
    }

    #[test]
    fn read_activate_message_handles_split_chunks_eintr_and_legacy_payloads() {
        struct ChunkedReader<'a> {
            steps: &'a [std::io::Result<&'a [u8]>],
            idx: usize,
        }

        impl std::io::Read for ChunkedReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.idx >= self.steps.len() {
                    return Ok(0);
                }
                let step = &self.steps[self.idx];
                self.idx += 1;
                match step {
                    Ok(chunk) => {
                        let n = chunk.len().min(buf.len());
                        buf[..n].copy_from_slice(&chunk[..n]);
                        Ok(n)
                    }
                    Err(e) => Err(std::io::Error::new(e.kind(), "simulated")),
                }
            }
        }

        let steps = [
            Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "eintr",
            )),
            Ok(b"ACTIVATE ".as_slice()),
            Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "eintr",
            )),
            Ok(b"kwin-split-tok\n".as_slice()),
        ];
        let mut r = ChunkedReader {
            steps: &steps,
            idx: 0,
        };
        let mut observed_timeouts = Vec::new();
        assert_eq!(
            read_activate_message_with_deadline(
                &mut r,
                std::time::Instant::now() + ACTIVATE_READ_BUDGET,
                |_, rem| observed_timeouts.push(rem),
            ),
            Some(Some("kwin-split-tok".to_string()))
        );
        assert_eq!(observed_timeouts.len(), 4);
        assert!(observed_timeouts.iter().all(|d| *d <= ACTIVATE_READ_BUDGET));

        // Legacy newline-less peer hits timeout/EOF and still wakes cleanly.
        let legacy_steps = [
            Ok(b"ACTIVATE".as_slice()),
            Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timeout")),
        ];
        let mut legacy = ChunkedReader {
            steps: &legacy_steps,
            idx: 0,
        };
        assert_eq!(
            read_activate_message_with_deadline(
                &mut legacy,
                std::time::Instant::now() + ACTIVATE_READ_BUDGET,
                |_, _| {},
            ),
            Some(None)
        );

        // Expired absolute deadline terminates immediately without issuing further reads.
        let slow_steps = [Ok(b"A".as_slice()), Ok(b"CTIVATE\n".as_slice())];
        let mut slow = ChunkedReader {
            steps: &slow_steps,
            idx: 0,
        };
        assert_eq!(
            read_activate_message_with_deadline(
                &mut slow,
                std::time::Instant::now(),
                |_, _| panic!("must not arm socket timeout after deadline expired"),
            ),
            None
        );
        assert_eq!(slow.idx, 0);
    }

    #[test]
    fn activate_slot_concurrent_attach_and_trigger_never_loses_wakeup() {
        for i in 0..200 {
            let slot = ActivateSlot::new();
            let got = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
            let barrier = Arc::new(std::sync::Barrier::new(2));

            let s_trig = slot.clone();
            let b_trig = barrier.clone();
            let expected = format!("tok-{i}");
            let expected_send = expected.clone();
            let handle = std::thread::spawn(move || {
                b_trig.wait();
                s_trig.trigger_with_token(Some(expected_send));
            });

            let got_cb = got.clone();
            barrier.wait();
            slot.attach(Arc::new(move |tok| {
                got_cb.lock().unwrap().push(tok);
            }));
            handle.join().unwrap();

            assert_eq!(*got.lock().unwrap(), vec![Some(expected)]);
        }
    }

    #[test]
    fn second_instance_activates_primary_and_releases_cleanly_on_drop() {
        static TEST_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_si_{}_{}", std::process::id(), id));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path: PathBuf = dir.join("config.json");

        let slot = ActivateSlot::new();
        let woke = Arc::new(AtomicUsize::new(0));
        let woke_cb = woke.clone();
        slot.attach(Arc::new(move |_token| {
            woke_cb.fetch_add(1, Ordering::Relaxed);
        }));

        let first = match acquire_or_activate(&cfg_path, slot.clone()).expect("primary") {
            InstanceOutcome::Primary(g) => g,
            InstanceOutcome::ActivatedExisting => panic!("first instance must become primary"),
        };

        let second = acquire_or_activate(&cfg_path, ActivateSlot::new()).expect("secondary");
        assert!(matches!(second, InstanceOutcome::ActivatedExisting));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while woke.load(Ordering::Relaxed) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(woke.load(Ordering::Relaxed), 1);

        drop(first);

        let third = acquire_or_activate(&cfg_path, ActivateSlot::new()).expect("reacquire");
        assert!(matches!(third, InstanceOutcome::Primary(_)));
        drop(third);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn ensure_private_runtime_dir_enforces_0700_and_rejects_symlinks() {
        use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

        let base = std::env::temp_dir().join(format!("motly_rt_dir_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let uid = std::fs::metadata(&base).unwrap().uid();

        let dir_path = base.join("rt");
        let created = imp::ensure_private_runtime_dir(dir_path.clone(), uid).unwrap();
        assert_eq!(created, dir_path);
        assert_eq!(
            std::fs::metadata(&dir_path).unwrap().permissions().mode() & 0o777,
            0o700
        );

        std::fs::set_permissions(&dir_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        imp::ensure_private_runtime_dir(dir_path.clone(), uid).unwrap();
        assert_eq!(
            std::fs::metadata(&dir_path).unwrap().permissions().mode() & 0o777,
            0o700
        );

        std::fs::set_permissions(&dir_path, std::fs::Permissions::from_mode(0o500)).unwrap();
        imp::ensure_private_runtime_dir(dir_path.clone(), uid).unwrap();
        assert_eq!(
            std::fs::metadata(&dir_path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let probe = dir_path.join("owner_write_probe");
        std::fs::write(&probe, b"ok").unwrap();
        let _ = std::fs::remove_file(&probe);

        let link_path = base.join("rt_link");
        symlink(&dir_path, &link_path).unwrap();
        let sym_err = imp::ensure_private_runtime_dir(link_path, uid).unwrap_err();
        assert!(sym_err.contains("unsafe runtime path"));

        let file_path = base.join("rt_file");
        std::fs::write(&file_path, b"x").unwrap();
        let file_err = imp::ensure_private_runtime_dir(file_path, uid).unwrap_err();
        assert!(file_err.contains("unsafe runtime path"));

        let wrong_uid_err =
            imp::ensure_private_runtime_dir(dir_path, uid.wrapping_add(1)).unwrap_err();
        assert!(wrong_uid_err.contains("owned by wrong uid"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn installed_app_mutex_acquires_and_releases_cleanly() {
        {
            let guard = acquire_installed_app_mutex();
            assert!(guard.is_some());
        }
        assert!(acquire_installed_app_mutex().is_some());
    }
}
