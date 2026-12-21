// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Unified application storage paths, Setup vs. Portable resolution, and allowlisted data reset.
//!
//! Storage layout contract:
//! - **Windows Setup**: consolidated under a single local root `%LOCALAPPDATA%\MotlySCL\`
//!   (`config.json` + user JSONs at root, `cache\audio\`, `cache\library_cache.json`,
//!   `logs\crash.log`), cleanly separated from binaries in `%LOCALAPPDATA%\Programs\MotlySCL\`.
//!   Deliberately uses LocalAppData (not Roaming AppData) to avoid domain roaming profile
//!   quotas on cache-heavy media data and allow single-folder uninstall cleanup.
//! - **Linux Setup**: follows XDG Base Directory (`~/.config/motlyscl` for user state,
//!   `~/.cache/motlyscl` for rebuildable audio & library cache, `$XDG_STATE_HOME/motlyscl/logs`
//!   for logs) so standard backup tools automatically skip `~/.cache`.
//! - **macOS Setup**: follows Apple guidelines (`~/Library/Application Support/org.motlysuana.MotlySCL`
//!   for user state + `secrets.key`, `~/Library/Caches/org.motlysuana.MotlySCL` so Time Machine
//!   automatically excludes multi-GB audio cache, `~/Library/Logs/org.motlysuana.MotlySCL` for logs).
//! - **Portable (all 3 OSes)**: 100% self-contained inside `<portable_root>/data/`
//!   (or legacy `<portable_root>/` if `config.json` already exists directly beside the executable),
//!   leaving zero files in host OS directories or OS keyrings.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use directories::{BaseDirs, ProjectDirs};

/// Marker file placed inside `data_dir` after Windows legacy migration completes (or is skipped)
/// so manually resetting/deleting `config.json` never resurrects ancient `%APPDATA%` state.
pub const MIGRATION_V2_MARKER: &str = ".migrated_v2";

/// Primary marker file enabling Portable mode next to the executable / `.AppImage` / `.app` bundle.
pub const PORTABLE_FLAG_NAME: &str = "portable.flag";
const ALT_PORTABLE_FLAG_NAME: &str = ".portable";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageMode {
    Installed,
    Portable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupPathOverrides {
    pub data_dir: Option<PathBuf>,
    pub force_portable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub mode: StorageMode,
    pub custom_override: bool,
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
    pub cache_dir: PathBuf,
    pub audio_cache_dir: PathBuf,
    pub library_cache_path: PathBuf,
    pub logs_dir: PathBuf,
    pub crash_log_path: PathBuf,
    pub scope_key: String,
}

#[derive(Debug, Clone, Default)]
pub struct PurgeReport {
    pub removed_files: usize,
    pub warnings: Vec<String>,
}

impl AppPaths {
    /// Builds an [`AppPaths`] layout rooted at one single directory (`data_dir`),
    /// placing `cache/` and `logs/` directly inside `data_dir`.
    pub fn unified_root(
        mode: StorageMode,
        custom_override: bool,
        data_dir: PathBuf,
        is_windows: bool,
    ) -> Self {
        let config_path = data_dir.join("config.json");
        let cache_dir = data_dir.join("cache");
        let audio_cache_dir = cache_dir.join("audio");
        let library_cache_path = cache_dir.join("library_cache.json");
        let logs_dir = data_dir.join("logs");
        let crash_log_path = logs_dir.join("crash.log");
        let scope_key = compute_scope_key(mode, custom_override, &data_dir, is_windows);
        Self {
            mode,
            custom_override,
            data_dir,
            config_path,
            cache_dir,
            audio_cache_dir,
            library_cache_path,
            logs_dir,
            crash_log_path,
            scope_key,
        }
    }

    /// Builds an [`AppPaths`] layout with OS-separated config, cache, and log directories
    /// (used for Linux XDG and macOS `Library/` Setup installs).
    pub fn split_roots(
        data_dir: PathBuf,
        cache_dir: PathBuf,
        logs_dir: PathBuf,
        is_windows: bool,
    ) -> Self {
        let config_path = data_dir.join("config.json");
        let audio_cache_dir = cache_dir.join("audio");
        let library_cache_path = cache_dir.join("library_cache.json");
        let crash_log_path = logs_dir.join("crash.log");
        let scope_key = compute_scope_key(StorageMode::Installed, false, &data_dir, is_windows);
        Self {
            mode: StorageMode::Installed,
            custom_override: false,
            data_dir,
            config_path,
            cache_dir,
            audio_cache_dir,
            library_cache_path,
            logs_dir,
            crash_log_path,
            scope_key,
        }
    }

    pub fn is_portable(&self) -> bool {
        self.mode == StorageMode::Portable
    }

    pub fn migration_marker_path(&self) -> PathBuf {
        self.data_dir.join(MIGRATION_V2_MARKER)
    }

    pub fn migration_log_path(&self) -> PathBuf {
        self.logs_dir.join("migration.log")
    }
}

/// Parses `--data-dir <PATH>` / `--data-dir=<PATH>` / `--portable` CLI arguments
/// and `MOTLY_DATA_DIR` environment override.
pub fn parse_startup_overrides_from<I, S>(
    args: I,
    env_data_dir: Option<OsString>,
) -> Result<StartupPathOverrides, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut out = StartupPathOverrides::default();
    let mut iter = args.into_iter().map(Into::into);
    while let Some(arg) = iter.next() {
        if arg == OsStr::new("--portable") {
            out.force_portable = true;
            continue;
        }
        if arg == OsStr::new("--data-dir") {
            let Some(val) = iter.next().filter(|v| !v.is_empty()) else {
                return Err("--data-dir requires a non-empty directory path".to_string());
            };
            out.data_dir = Some(PathBuf::from(val));
            continue;
        }
        if let Some(s) = arg.to_str() {
            if let Some(rest) = s.strip_prefix("--data-dir=") {
                if rest.trim().is_empty() {
                    return Err("--data-dir= requires a non-empty directory path".to_string());
                }
                out.data_dir = Some(PathBuf::from(rest));
            }
        }
    }

    if out.data_dir.is_none() {
        if let Some(env_val) = env_data_dir.filter(|v| !v.is_empty()) {
            out.data_dir = Some(PathBuf::from(env_val));
        }
    }
    Ok(out)
}

pub fn parse_startup_overrides() -> Result<StartupPathOverrides, String> {
    parse_startup_overrides_from(
        std::env::args_os().skip(1),
        std::env::var_os("MOTLY_DATA_DIR"),
    )
}

/// Resolves the anchor directory used to check Portable markers:
/// - Linux AppImage: parent directory of `$APPIMAGE` (never the read-only `/tmp/.mount_*` mount).
/// - macOS `.app` bundle: parent directory of `MotlySCL.app` (never inside `Contents/`).
/// - Windows & generic Unix binaries: parent directory of `current_exe()`.
pub fn resolve_anchor_dir(
    exe_path: Option<&Path>,
    appimage_env: Option<&OsStr>,
    is_macos: bool,
) -> Option<PathBuf> {
    if let Some(ai) = appimage_env.filter(|v| !v.is_empty()) {
        if let Some(parent) = Path::new(ai).parent() {
            if !parent.as_os_str().is_empty() {
                return Some(parent.to_path_buf());
            }
        }
    }
    let exe = exe_path?;
    if is_macos {
        // Walk up `Foo.app/Contents/MacOS/MotlySCL` -> parent of `Foo.app`.
        if let Some(macos_dir) = exe.parent() {
            if macos_dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("MacOS"))
            {
                if let Some(contents_dir) = macos_dir.parent() {
                    if contents_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("Contents"))
                    {
                        if let Some(app_bundle) = contents_dir.parent() {
                            if app_bundle
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                            {
                                return app_bundle.parent().map(Path::to_path_buf);
                            }
                        }
                    }
                }
            }
        }
    }
    exe.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// Returns `true` when `anchor` belongs to a managed Setup or system package install location,
/// preventing Setup installs from ever being misclassified as Portable.
pub fn is_managed_install_dir(
    anchor: &Path,
    has_inno_uninstaller: bool,
    is_windows: bool,
    is_macos: bool,
) -> bool {
    let norm = normalize_slashes_lower(anchor);
    if is_windows {
        if has_inno_uninstaller {
            return true;
        }
        return norm.contains("/appdata/local/programs/motlyscl")
            || norm.contains("/program files/")
            || norm.ends_with("/program files")
            || norm.contains("/program files (x86)/")
            || norm.ends_with("/program files (x86)")
            || norm.contains("/microsoft/winget/packages/")
            || norm.contains("/winget/links");
    }
    if is_macos {
        return norm == "/applications"
            || norm.starts_with("/applications/")
            || norm.ends_with("/applications");
    }
    norm == "/usr/bin"
        || norm.starts_with("/usr/bin/")
        || norm == "/usr/local/bin"
        || norm.starts_with("/usr/local/bin/")
        || norm == "/bin"
        || norm == "/sbin"
        || norm == "/usr/sbin"
        || norm.starts_with("/opt/")
}

fn normalize_slashes_lower(p: &Path) -> String {
    let raw = p.to_string_lossy().replace('\\', "/");
    let stripped = raw
        .strip_prefix("//?/unc/")
        .or_else(|| raw.strip_prefix("//?/UNC/"))
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    stripped.trim_end_matches('/').to_ascii_lowercase()
}

/// Pure, filesystem-independent path normalization for deterministic single-instance scope keys
/// before `data_dir` has even been created on disk.
pub fn normalize_scope_path(path: &Path, is_windows: bool) -> String {
    let raw = path.to_string_lossy();
    if is_windows {
        let mut s = raw.replace('/', "\\");
        if let Some(rest) = s
            .strip_prefix(r"\\?\UNC\")
            .or_else(|| s.strip_prefix(r"\\?\unc\"))
        {
            s = format!(r"\\{rest}");
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            s = rest.to_string();
        }
        let is_unc = s.starts_with(r"\\");
        let mut collapsed = String::with_capacity(s.len());
        let mut prev_sep = false;
        for (idx, ch) in s.chars().enumerate() {
            if ch == '\\' {
                if is_unc && idx < 2 {
                    collapsed.push('\\');
                    continue;
                }
                if !prev_sep {
                    collapsed.push('\\');
                }
                prev_sep = true;
            } else {
                collapsed.push(ch);
                prev_sep = false;
            }
        }
        while collapsed.len() > 1
            && collapsed.ends_with('\\')
            && !(collapsed.len() == 3 && collapsed.as_bytes()[1] == b':')
        {
            collapsed.pop();
        }
        collapsed.to_ascii_lowercase()
    } else {
        let mut collapsed = String::with_capacity(raw.len());
        let mut prev_sep = false;
        for ch in raw.chars() {
            if ch == '/' {
                if !prev_sep {
                    collapsed.push('/');
                }
                prev_sep = true;
            } else {
                collapsed.push(ch);
                prev_sep = false;
            }
        }
        while collapsed.len() > 1 && collapsed.ends_with('/') {
            collapsed.pop();
        }
        collapsed
    }
}

/// Computes a stable 64-bit FNV-1a hex scope key purely from normalized `(mode, data_dir)`.
pub fn compute_scope_key(
    mode: StorageMode,
    custom_override: bool,
    data_dir: &Path,
    is_windows: bool,
) -> String {
    let prefix = if custom_override {
        "custom"
    } else {
        match mode {
            StorageMode::Installed => "installed",
            StorageMode::Portable => "portable",
        }
    };
    let norm = normalize_scope_path(data_dir, is_windows);
    let combined = format!("{prefix}:{norm}");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in combined.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Verifies that a Portable or custom data directory is a writable directory (not a regular
/// file, not on a read-only mount). Never falls back to host OS directories on failure.
pub fn verify_directory_writable(dir: &Path) -> Result<(), String> {
    static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);
    const MAX_PROBE_ATTEMPTS: usize = 32;

    match fs::metadata(dir) {
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "Data path '{}' exists as a file rather than a directory.",
                dir.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|err| {
                format!(
                    "Cannot create portable/custom data directory '{}': {err}",
                    dir.display()
                )
            })?;
        }
        Err(e) => {
            return Err(format!(
                "Cannot access data directory '{}': {e}",
                dir.display()
            ));
        }
    }

    for _ in 0..MAX_PROBE_ATTEMPTS {
        let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
        let probe = dir.join(format!(".motly_write_probe.{}.{seq}", std::process::id()));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                let _ = fs::remove_file(&probe);
                return Ok(());
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(format!(
                    "Data directory '{}' is not writable ({err}). Copy the portable folder to a writable drive or use the standard installer instead.",
                    dir.display()
                ));
            }
        }
    }

    Err(format!(
        "Could not allocate write probe inside '{}' after {MAX_PROBE_ATTEMPTS} attempts.",
        dir.display()
    ))
}

/// Pure testable resolver for [`AppPaths`]. Does not touch disk except inspecting portable markers.
pub fn resolve_app_paths_with(
    overrides: &StartupPathOverrides,
    exe_path: Option<&Path>,
    appimage_env: Option<&OsStr>,
    has_inno_uninstaller: bool,
    is_windows: bool,
    is_macos: bool,
) -> Result<AppPaths, String> {
    // 1. Explicit CLI / env override (`--data-dir` / `MOTLY_DATA_DIR`).
    //    Always runs with `StorageMode::Portable` isolation so custom data directories use
    //    their own local `secrets.key` / `exports/` and never collide with or wipe the host
    //    Installed OS keyring.
    if let Some(ref custom_dir) = overrides.data_dir {
        return Ok(AppPaths::unified_root(
            StorageMode::Portable,
            true,
            custom_dir.clone(),
            is_windows,
        ));
    }

    let anchor = resolve_anchor_dir(exe_path, appimage_env, is_macos);

    // 2. Explicit `--portable` flag always uses `<anchor>/data` (unless anchor is unavailable).
    if overrides.force_portable {
        let Some(anchor_dir) = anchor else {
            return Err(
                "Cannot resolve executable directory for --portable mode.".to_string(),
            );
        };
        return Ok(AppPaths::unified_root(
            StorageMode::Portable,
            false,
            anchor_dir.join("data"),
            is_windows,
        ));
    }

    // 3. Auto-detect Portable markers beside exe / .AppImage / .app — strictly blocked inside
    //    managed Setup/system directories so Setup installs are never misclassified as Portable.
    if let Some(ref anchor_dir) = anchor {
        if !is_managed_install_dir(anchor_dir, has_inno_uninstaller, is_windows, is_macos) {
            let has_flag = anchor_dir.join(PORTABLE_FLAG_NAME).is_file()
                || anchor_dir.join(ALT_PORTABLE_FLAG_NAME).is_file();
            let data_subdir = anchor_dir.join("data");
            let has_data_dir = data_subdir.is_dir();
            if has_flag || has_data_dir {
                return Ok(AppPaths::unified_root(
                    StorageMode::Portable,
                    false,
                    data_subdir,
                    is_windows,
                ));
            }
            // Backward compatibility for legacy v1.8.x portable layout (`config.json` next to exe).
            if anchor_dir.join("config.json").is_file() {
                return Ok(AppPaths::unified_root(
                    StorageMode::Portable,
                    false,
                    anchor_dir.clone(),
                    is_windows,
                ));
            }
        }
    }

    // 4. Standard Installed (Setup) mode per OS.
    Ok(resolve_installed_paths(is_windows, is_macos))
}

fn resolve_installed_paths(is_windows: bool, is_macos: bool) -> AppPaths {
    if is_windows {
        if let Some(base) = BaseDirs::new() {
            let root = base.data_local_dir().join("MotlySCL");
            return AppPaths::unified_root(StorageMode::Installed, false, root, true);
        }
        return AppPaths::unified_root(
            StorageMode::Installed,
            false,
            std::env::temp_dir().join("MotlySCL"),
            true,
        );
    }

    if is_macos {
        if let Some(proj) = ProjectDirs::from("org", "motlysuana", "MotlySCL") {
            let logs_dir = BaseDirs::new()
                .map(|b| b.home_dir().join("Library/Logs/org.motlysuana.MotlySCL"))
                .unwrap_or_else(|| proj.config_dir().join("logs"));
            return AppPaths::split_roots(
                proj.config_dir().to_path_buf(),
                proj.cache_dir().to_path_buf(),
                logs_dir,
                false,
            );
        }
    } else if let Some(proj) = ProjectDirs::from("com", "MotlySCL", "MotlySCL") {
        let logs_dir = proj
            .state_dir()
            .map(|s| s.join("logs"))
            .unwrap_or_else(|| proj.config_dir().join("logs"));
        return AppPaths::split_roots(
            proj.config_dir().to_path_buf(),
            proj.cache_dir().to_path_buf(),
            logs_dir,
            false,
        );
    }

    AppPaths::unified_root(
        StorageMode::Installed,
        false,
        std::env::temp_dir().join("MotlySCL"),
        is_windows,
    )
}

/// Resolves and validates startup storage paths for the running MotlySCL process.
///
/// Fails closed (returns `Err`) if:
/// - `--data-dir` / `MOTLY_DATA_DIR` points to an unwritable path or existing regular file, OR
/// - Portable mode is active on a read-only folder/drive (never silently scatters to host OS).
pub fn resolve_and_validate_startup_paths() -> Result<AppPaths, String> {
    let overrides = parse_startup_overrides()?;
    let exe = std::env::current_exe().ok();
    let appimage = std::env::var_os("APPIMAGE");
    let has_inno_uninstaller = exe
        .as_deref()
        .and_then(Path::parent)
        .is_some_and(|dir| dir.join("unins000.exe").is_file());

    let paths = resolve_app_paths_with(
        &overrides,
        exe.as_deref(),
        appimage.as_deref(),
        has_inno_uninstaller,
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
    )?;

    if paths.is_portable() || paths.custom_override {
        verify_directory_writable(&paths.data_dir)?;
    }

    Ok(paths)
}

/// Resolves default paths without CLI parsing (used by fallback helpers & tests).
pub fn resolve_default_app_paths() -> AppPaths {
    let exe = std::env::current_exe().ok();
    let appimage = std::env::var_os("APPIMAGE");
    let has_inno_uninstaller = exe
        .as_deref()
        .and_then(Path::parent)
        .is_some_and(|dir| dir.join("unins000.exe").is_file());
    resolve_app_paths_with(
        &StartupPathOverrides::default(),
        exe.as_deref(),
        appimage.as_deref(),
        has_inno_uninstaller,
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
    )
    .unwrap_or_else(|_| {
        resolve_installed_paths(cfg!(target_os = "windows"), cfg!(target_os = "macos"))
    })
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

fn remove_file_if_exists(path: &Path, report: &mut PurgeReport) {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                return;
            }
            match fs::remove_file(path) {
                Ok(()) => report.removed_files += 1,
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => report
                    .warnings
                    .push(format!("Failed to remove {}: {e}", path.display())),
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => report
            .warnings
            .push(format!("Failed to inspect {}: {e}", path.display())),
    }
}

/// Removes only MotlySCL audio cache artifacts inside `audio_dir`, leaving any foreign files intact
/// and never traversing symlinked/reparse directories.
fn purge_audio_cache_dir(audio_dir: &Path, report: &mut PurgeReport) {
    if !is_real_dir(audio_dir) {
        return;
    }
    let Ok(entries) = fs::read_dir(audio_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let is_motly_audio_file = name.starts_with("track_")
            && (name.ends_with(".audio")
                || name.ends_with(".q")
                || name.ends_with(".part")
                || name.ends_with(".tmp"));
        if is_motly_audio_file {
            remove_file_if_exists(&path, report);
        }
    }
    let _ = fs::remove_dir(audio_dir);
}

/// Deletes strictly allowlisted MotlySCL data files, caches, and logs without ever calling
/// blind `remove_dir_all` on `data_dir` (so unrelated files in a user-chosen `--data-dir` or
/// legacy portable folder are never touched).
///
/// On Windows and macOS Setup (`Installed` without custom override), preserves/writes
/// `.migrated_v2` (without following symlinks) so restarting after a factory reset does not
/// resurrect legacy `%APPDATA%` or `com.MotlySCL.MotlySCL` state.
pub fn purge_all_app_data(paths: &AppPaths) -> PurgeReport {
    purge_all_app_data_with_marker_policy(
        paths,
        cfg!(any(target_os = "windows", target_os = "macos")),
    )
}

fn purge_all_app_data_with_marker_policy(
    paths: &AppPaths,
    preserve_legacy_migration_marker: bool,
) -> PurgeReport {
    let mut report = PurgeReport::default();

    // 1. Allowlisted MotlySCL files inside `data_dir` (never touches foreign files or `portable.flag`).
    const DATA_FILES: &[&str] = &[
        "config.json",
        "config.json.bak",
        "config.json.bad",
        "secrets.key",
        "recent_history.json",
        "recent_history.json.bak",
        "bookmarks.json",
        "bookmarks.json.bak",
        "playback_progress.json",
        "playback_progress.json.bak",
        "listening_stats.json",
        "listening_stats.json.bak",
        "imported_playlists.json",
        "imported_playlists.json.bak",
        "library_cache.json",
        "library_cache.json.bak",
        "crash.log",
    ];
    if is_real_dir(&paths.data_dir) {
        for name in DATA_FILES {
            remove_file_if_exists(&paths.data_dir.join(name), &mut report);
        }

        // Also clear any stray MotlySCL atomic temp files (`.tmp.<pid>.<seq>`) left by a past crash.
        if let Ok(entries) = fs::read_dir(&paths.data_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let is_stray_tmp = name.contains(".json.tmp.")
                        || name.starts_with(".secrets.key.tmp.")
                        || name.starts_with(".motly_write_probe.");
                    if is_stray_tmp {
                        remove_file_if_exists(&p, &mut report);
                    }
                }
            }
        }
    }

    // 2. Cache directory: `library_cache.json` + audio cache files + remove empty dirs.
    if is_real_dir(&paths.cache_dir) {
        remove_file_if_exists(&paths.library_cache_path, &mut report);
        remove_file_if_exists(
            &paths.library_cache_path.with_extension("json.bak"),
            &mut report,
        );
        purge_audio_cache_dir(&paths.audio_cache_dir, &mut report);
        if paths.cache_dir != paths.data_dir {
            let _ = fs::remove_dir(&paths.cache_dir);
        }
    }

    // 3. Logs directory: `crash.log` + `migration.log` + remove empty logs dir.
    if is_real_dir(&paths.logs_dir) {
        remove_file_if_exists(&paths.crash_log_path, &mut report);
        remove_file_if_exists(&paths.migration_log_path(), &mut report);
        if paths.logs_dir != paths.data_dir {
            let _ = fs::remove_dir(&paths.logs_dir);
        }
    }

    // 4. Preserve `.migrated_v2` in Installed mode (Windows/macOS legacy guard) without following
    //    symlinks so a factory reset never resurrects legacy profiles on next launch.
    if preserve_legacy_migration_marker
        && paths.mode == StorageMode::Installed
        && !paths.custom_override
    {
        let marker = paths.migration_marker_path();
        if matches!(fs::symlink_metadata(&marker), Err(e) if e.kind() == ErrorKind::NotFound) {
            let _ = crate::migration::write_new_private_file(&marker, b"reset\n");
        }
    }

    report
}

/// Shows a native startup error dialog when Portable/custom data directory is read-only or invalid.
pub fn show_fatal_startup_error(title: &str, message: &str) {
    eprintln!("{title}: {message}");

    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let mut t: Vec<u16> = title.encode_utf16().collect();
        t.push(0);
        let mut m: Vec<u16> = message.encode_utf16().collect();
        m.push(0);
        unsafe {
            MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }

    #[cfg(target_os = "linux")]
    {
        // Best-effort GUI notice on Linux desktop environments without extra crate dependencies.
        let _ = std::process::Command::new("zenity")
            .args(["--error", "--no-markup", "--title", title, "--text", message])
            .status()
            .or_else(|_| {
                std::process::Command::new("kdialog")
                    .args(["--title", title, "--error", message])
                    .status()
            });
    }

    #[cfg(target_os = "macos")]
    {
        // Pass title & message via argv to `osascript` so no AppleScript injection is possible.
        let _ = std::process::Command::new("osascript")
            .args([
                "-e",
                "on run argv\ndisplay alert (item 1 of argv) message (item 2 of argv) as critical\nend run",
                "--",
                title,
                message,
            ])
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_paths_{tag}_{}_{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn cli_and_env_overrides_parse_correctly() {
        let parsed = parse_startup_overrides_from(
            ["--portable", "--data-dir", "/tmp/custom"],
            Some(OsString::from("/tmp/from-env")),
        )
        .expect("parse args");
        assert!(parsed.force_portable);
        assert_eq!(parsed.data_dir, Some(PathBuf::from("/tmp/custom")));

        let eq_form = parse_startup_overrides_from(["--data-dir=/tmp/eq"], None).expect("eq form");
        assert!(!eq_form.force_portable);
        assert_eq!(eq_form.data_dir, Some(PathBuf::from("/tmp/eq")));

        let env_only = parse_startup_overrides_from(
            std::iter::empty::<&str>(),
            Some(OsString::from("/tmp/from-env")),
        )
        .expect("env only");
        assert_eq!(env_only.data_dir, Some(PathBuf::from("/tmp/from-env")));

        assert!(parse_startup_overrides_from(["--data-dir"], None).is_err());
        assert!(parse_startup_overrides_from(["--data-dir="], None).is_err());

        // Custom `--data-dir` always runs with Portable isolation so it never touches host keyring.
        let custom_paths = resolve_app_paths_with(
            &eq_form,
            Some(Path::new("/usr/bin/motly-scl")),
            None,
            false,
            false,
            false,
        )
        .expect("resolve custom data-dir");
        assert_eq!(custom_paths.mode, StorageMode::Portable);
        assert!(custom_paths.custom_override);
        assert_eq!(custom_paths.data_dir, PathBuf::from("/tmp/eq"));
    }

    #[test]
    fn anchor_dir_handles_appimage_and_macos_bundle_outside_contents() {
        let ai_anchor = resolve_anchor_dir(
            Some(Path::new("/tmp/.mount_Motly123/usr/bin/motly-scl")),
            Some(OsStr::new("/media/usb/MotlySCL-x86_64.AppImage")),
            false,
        );
        assert_eq!(ai_anchor, Some(PathBuf::from("/media/usb")));

        let mac_anchor = resolve_anchor_dir(
            Some(Path::new("/Volumes/USB/MotlySCL.app/Contents/MacOS/MotlySCL")),
            None,
            true,
        );
        assert_eq!(mac_anchor, Some(PathBuf::from("/Volumes/USB")));
    }

    #[test]
    fn managed_install_dirs_never_auto_trigger_portable_mode() {
        let setup_dir = unique_temp_dir("managed_setup");
        fs::write(setup_dir.join(PORTABLE_FLAG_NAME), b"").expect("flag");
        fs::write(setup_dir.join("unins000.exe"), b"MZ").expect("unins");

        let paths = resolve_app_paths_with(
            &StartupPathOverrides::default(),
            Some(&setup_dir.join("motly-scl.exe")),
            None,
            true,
            true,
            false,
        )
        .expect("resolve");
        assert_eq!(paths.mode, StorageMode::Installed);
        assert!(is_managed_install_dir(
            Path::new(r"C:\Users\Alice\AppData\Local\Programs\MotlySCL"),
            false,
            true,
            false
        ));
        assert!(is_managed_install_dir(
            Path::new("/Applications"),
            false,
            false,
            true
        ));
        assert!(is_managed_install_dir(
            Path::new("/usr/bin"),
            false,
            false,
            false
        ));
        // Scoop dir is not blocked if user intentionally drops portable.flag.
        assert!(!is_managed_install_dir(
            Path::new(r"C:\Users\Alice\scoop\apps\motlyscl\current"),
            false,
            true,
            false
        ));

        let _ = fs::remove_dir_all(&setup_dir);
    }

    #[test]
    fn portable_markers_resolve_to_data_subdir_and_preserve_legacy_config_layout() {
        let usb = unique_temp_dir("portable_flag");
        fs::write(usb.join(PORTABLE_FLAG_NAME), b"").expect("write flag");
        let paths = resolve_app_paths_with(
            &StartupPathOverrides::default(),
            Some(&usb.join("motly-scl.exe")),
            None,
            false,
            true,
            false,
        )
        .expect("resolve");
        assert_eq!(paths.mode, StorageMode::Portable);
        assert_eq!(paths.data_dir, usb.join("data"));
        assert_eq!(paths.config_path, usb.join("data").join("config.json"));
        assert_eq!(paths.audio_cache_dir, usb.join("data").join("cache").join("audio"));
        assert_eq!(
            paths.library_cache_path,
            usb.join("data").join("cache").join("library_cache.json")
        );
        assert_eq!(paths.crash_log_path, usb.join("data").join("logs").join("crash.log"));
        let _ = fs::remove_dir_all(&usb);

        // Legacy v1.8 portable layout: config.json directly next to exe without portable.flag/data/.
        let legacy = unique_temp_dir("portable_legacy");
        fs::write(legacy.join("config.json"), b"{}").expect("write legacy config");
        let legacy_paths = resolve_app_paths_with(
            &StartupPathOverrides::default(),
            Some(&legacy.join("motly-scl.exe")),
            None,
            false,
            true,
            false,
        )
        .expect("resolve legacy");
        assert_eq!(legacy_paths.mode, StorageMode::Portable);
        assert_eq!(legacy_paths.data_dir, legacy);
        assert_eq!(legacy_paths.config_path, legacy.join("config.json"));
        let _ = fs::remove_dir_all(&legacy);
    }

    #[test]
    fn scope_key_is_pure_normalized_and_stable_before_and_after_mkdir() {
        let k1 = compute_scope_key(
            StorageMode::Portable,
            false,
            Path::new(r"C:\Portable\MotlySCL\data"),
            true,
        );
        let k2 = compute_scope_key(
            StorageMode::Portable,
            false,
            Path::new(r"\\?\c:/portable//motlyscl/data\"),
            true,
        );
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), 16);

        let setup_k = compute_scope_key(
            StorageMode::Installed,
            false,
            Path::new(r"C:\Portable\MotlySCL\data"),
            true,
        );
        assert_ne!(k1, setup_k);
        assert_eq!(normalize_scope_path(Path::new(r"C:\"), true), r"c:\");
        assert_eq!(normalize_scope_path(Path::new(r"foo\"), true), "foo");
    }

    #[test]
    fn verify_directory_writable_rejects_regular_file_and_readonly_dir() {
        let base = unique_temp_dir("writable_probe");
        let file_not_dir = base.join("actually_a_file");
        fs::write(&file_not_dir, b"x").expect("write file");
        assert!(verify_directory_writable(&file_not_dir).is_err());

        let writable = base.join("new_data");
        assert!(verify_directory_writable(&writable).is_ok());
        assert!(writable.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro = base.join("ro_dir");
            fs::create_dir_all(&ro).expect("mkdir ro");
            fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).expect("chmod ro");
            // Root user in some containers ignores 0555; only assert failure for non-root UIDs.
            let is_root = fs::metadata("/proc/self")
                .ok()
                .map(|m| {
                    use std::os::unix::fs::MetadataExt;
                    m.uid() == 0
                })
                .unwrap_or(false);
            if !is_root {
                assert!(verify_directory_writable(&ro).is_err());
            }
            let _ = fs::set_permissions(&ro, fs::Permissions::from_mode(0o700));
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn purge_all_app_data_deletes_only_allowlisted_files_and_preserves_foreign_files() {
        let root = unique_temp_dir("purge_allowlist");
        let paths = AppPaths::unified_root(StorageMode::Portable, false, root.clone(), false);
        fs::create_dir_all(&paths.audio_cache_dir).expect("mkdir audio");
        fs::create_dir_all(&paths.logs_dir).expect("mkdir logs");

        // MotlySCL-owned files that MUST be removed.
        fs::write(&paths.config_path, b"{}").expect("cfg");
        fs::write(root.join("config.json.bak"), b"{}").expect("bak");
        fs::write(root.join("secrets.key"), [7u8; 32]).expect("key");
        fs::write(root.join("bookmarks.json"), b"{}").expect("bm");
        fs::write(root.join("recent_history.json"), b"[]").expect("hist");
        fs::write(root.join("playback_progress.json"), b"{}").expect("prog");
        fs::write(root.join("listening_stats.json"), b"{}").expect("stats");
        fs::write(root.join("imported_playlists.json"), b"[]").expect("imp");
        fs::write(&paths.library_cache_path, b"{}").expect("libcache");
        fs::write(paths.audio_cache_dir.join("track_42.audio"), b"audio").expect("track");
        fs::write(paths.audio_cache_dir.join("track_42.q"), b"hq256").expect("q");
        fs::write(&paths.crash_log_path, b"panic").expect("crash");
        fs::write(paths.migration_log_path(), b"migrated").expect("miglog");

        // Foreign user files & portable marker MUST NOT be deleted.
        let foreign_file = root.join("my_important_notes.txt");
        let portable_flag = root.join(PORTABLE_FLAG_NAME);
        let foreign_subdir = root.join("exports");
        let foreign_png = foreign_subdir.join("MotlySCL-Wrapped-1.png");
        fs::write(&foreign_file, b"keep me").expect("foreign");
        fs::write(&portable_flag, b"").expect("portable flag");
        fs::create_dir_all(&foreign_subdir).expect("exports");
        fs::write(&foreign_png, b"png").expect("png");

        let report = purge_all_app_data(&paths);
        assert!(report.warnings.is_empty(), "warnings: {:?}", report.warnings);
        assert!(report.removed_files >= 13);

        assert!(!paths.config_path.exists());
        assert!(!root.join("secrets.key").exists());
        assert!(!root.join("bookmarks.json").exists());
        assert!(!paths.library_cache_path.exists());
        assert!(!paths.audio_cache_dir.join("track_42.audio").exists());
        assert!(!paths.crash_log_path.exists());
        assert!(!paths.migration_log_path().exists());

        // Foreign files & portable marker remain untouched!
        assert!(foreign_file.exists());
        assert!(portable_flag.exists());
        assert!(foreign_png.exists());

        // Windows/macOS Setup reset preserves/writes `.migrated_v2` so legacy profiles never resurrect.
        let win_root = unique_temp_dir("purge_win_marker");
        let win_paths =
            AppPaths::unified_root(StorageMode::Installed, false, win_root.clone(), true);
        fs::write(&win_paths.config_path, b"{}").expect("win cfg");
        let win_report = purge_all_app_data_with_marker_policy(&win_paths, true);
        assert!(win_report.warnings.is_empty());
        assert!(!win_paths.config_path.exists());
        assert!(win_paths.migration_marker_path().is_file());

        // Symlinked cache/logs directories must NEVER be traversed during purge.
        #[cfg(unix)]
        {
            let outside = unique_temp_dir("purge_symlink_target");
            let victim = outside.join("crash.log");
            fs::write(&victim, b"do not delete outside file").expect("victim");

            let sym_root = unique_temp_dir("purge_symlink_root");
            let sym_paths =
                AppPaths::unified_root(StorageMode::Portable, false, sym_root.clone(), false);
            std::os::unix::fs::symlink(&outside, &sym_paths.logs_dir).expect("symlink logs");

            let _ = purge_all_app_data(&sym_paths);
            assert!(victim.exists(), "purge must never traverse symlinked logs dir");
            let _ = fs::remove_dir_all(&sym_root);
            let _ = fs::remove_dir_all(&outside);
        }

        let _ = fs::remove_dir_all(&win_root);
        let _ = fs::remove_dir_all(&root);
    }
}
