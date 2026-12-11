# MotlySCL Memory & CPU Benchmark Protocol

This document explains how MotlySCL measures memory and CPU usage, what Task Manager's numbers actually represent, and how anyone can reproduce the results on Windows.

---

## 1. Private Working Set vs. Private Commit (Full Transparency)

Windows reports several different memory counters for the same process:

| Counter | Where you see it | What it means |
| :--- | :--- | :--- |
| **Private Working Set (`WorkingSetPrivate`)** | Task Manager → **Memory** column | Physical RAM pages exclusively resident for this process right now. |
| **Total Working Set (`WorkingSet64`)** | Process Explorer / PerfMon | Private Working Set + shared OS pages (e.g., DLLs and read-only `mmap`'d system fonts). |
| **Private Bytes / Commit Size (`PrivateMemorySize64`)** | Task Manager → Details → **Commit size** | Total private virtual memory reserved/committed by the process (both resident in RAM and paged/standby). |

### How MotlySCL reaches ~5 MB in the system tray at 0% CPU

When you hide MotlySCL to the system tray (or minimize it to the taskbar), five concrete steps run in sequence:

1. **GPU & UI textures are freed (`desktop/src/ui/mod.rs` → `release_idle_ui_resources`):** All 28 cached cover thumbnails (`96×96`), the `320×320` Now Playing hero texture, the `64×48` dynamic backdrop texture, Lucide/heart rasterized icon textures, active animations, and inactive tab track lists (`Following Feed`, non-active tabs, unselected playlists) are dropped and shrunk.
2. **Heavy CJK / symbol font atlases are evicted (`desktop/src/ui/theme.rs` + `desktop/src/platform/runner.rs`):** OS fonts are read via zero-copy read-only `mmap` (`font_mmap.rs`, billed as shared OS file pages rather than private heap). On tray hide, `reset_heavy_script_fonts` runs followed by a single empty `egui_ctx.run` flush pass so `epaint::Fonts` drops its old glyph atlas before `gl.flush()`.
3. **Zero-spin event loop (`desktop/src/platform/runner.rs`):** The UI thread switches to `ControlFlow::Wait` (`0.0%` CPU). Background playback, auto-advance, media keys, and tray actions are handled by a dedicated sleeping thread (`desktop/src/audio/headless.rs`) blocked on `crossbeam_channel::Receiver::recv()`.
4. **OS working-set trim (`desktop/src/platform/mod.rs`):**
   - **Windows:** calls `K32EmptyWorkingSet` once after parking the UI thread.
   - **macOS:** calls `malloc_zone_pressure_relief(NULL, 0)`.
   - **Linux (`glibc`):** calls `malloc_trim(0)`.

**Honest trade-off to know:** On Windows, `K32EmptyWorkingSet` trims the **Private Working Set** (what Task Manager shows) by moving idle pages to standby/paged memory — it does **not** shrink **Private Bytes / Commit Size** to 5 MB. Private Commit remains higher (~25–45 MB depending on loaded library/playlists and OpenGL driver allocations). When you restore the window from the tray, Windows faults needed pages back in, rebuilds UI icons/fonts, and prioritizes fetching the active track's cover art via a dedicated priority lane (`desktop/src/artwork/mod.rs`).

---

## 2. Reproducible Benchmark Harness (`scripts/bench-memory.ps1`)

Run the included zero-dependency PowerShell harness on Windows 10/11 to sample **Private Working Set**, **Total Working Set**, **Private Commit**, **Virtual Memory**, and **CPU %** every 5 seconds for 60 seconds across 3 runs (reporting **median / min / max**):

```powershell
# 1. Start MotlySCL playing a standard public SoundCloud track, then minimize to System Tray.
# 2. Open Chrome with a single tab playing the same track on soundcloud.com (no extra tabs/extensions).
# 3. Wait 15 seconds, then run:
.\scripts\bench-memory.ps1 -Scenario "Playing (Minimized to Tray)" -CompareProcess chrome -OutCsv bench-playing-tray.csv

# Repeat while actively playing with the MotlySCL window open & visible:
.\scripts\bench-memory.ps1 -Scenario "Playing (Window Open)" -CompareProcess chrome -OutCsv bench-playing-window.csv
```

When measuring Chrome or any Chromium/Electron app, the script automatically sums **all child processes** (`browser + GPU + renderer + network + audio utility`) so the comparison is apples-to-apples.

---

## 3. Standard Test Conditions Checklist

Record these fields alongside any published benchmark table:

- **OS Build:** e.g., Windows 11 Pro (`Build 26100`)
- **CPU / RAM:** e.g., Ryzen / Core model, logical cores, total RAM
- **MotlySCL Version & Commit SHA:** e.g., `v1.8.x (<commit>)`, default settings (not Ultra-Lite unless stated)
- **Browser Version:** e.g., Chrome `13x.x`, clean profile, 1 tab on `soundcloud.com`
- **Track & Playback State:** Exact public track playing at normal volume, audio device active
- **Settle Time:** 10–15 seconds after hiding to tray before Run 1 starts
- **Sampling Window:** 3 runs × 60 seconds (5-second interval = 36 samples total), reporting **median**

---

## 4. Measured Results Table

<p align="center">
  <img src="ram-comparison.png" alt="MotlySCL memory and binary size comparison chart (3.9 MB tray / 34.9 MB window vs 246+ MB WebView2 and 286 MB browser tab)" width="100%" />
</p>

> **Status:** All **Private Working Set** figures below are measured directly on the same Windows 11 PC via Task Manager (*Memory* column) during active SoundCloud playback (`docs/ram-tray.png`, `docs/ram-playing.png`, `docs/ram-comparison.png`). **Private Bytes (Commit Size)** remain marked `[NEEDS FRESH v1.8.x MEASUREMENT]` pending a full 3-run `.\scripts\bench-memory.ps1` CSV run.

| App & Scenario | Private Working Set (Task Manager) | Private Bytes (Commit Size) | Avg CPU | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **MotlySCL (`v1.8.2`) — Playing (Minimized to Tray)** | **3.9 MB** *(73× less than browser tab; 89% freed vs open window)* | `[NEEDS FRESH v1.8.x MEASUREMENT]` | `0%` | Single native process (`10.9 MiB` `.exe`) |
| **MotlySCL (`v1.8.2`) — Playing (Window Open)** | **34.9 MB** *(8.2× less than browser tab; under 50 MB)* | `[NEEDS FRESH v1.8.x MEASUREMENT]` | `0%` | Single native process |
| **WebView2-based SoundCloud Client — Playing** | **246+ MB** *(WebView2 renderer processes only)* | `[NEEDS FRESH v1.8.x MEASUREMENT]` | — | Excludes host app process (~43 MB portable / ~220 MB installer) |
| **SoundCloud Web Tab (Browser) — Playing** | **286 MB** | `[NEEDS FRESH v1.8.x MEASUREMENT]` | — | Standard browser tab playing SoundCloud |
