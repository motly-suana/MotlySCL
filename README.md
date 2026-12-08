<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**A lightweight SoundCloud desktop client for Windows, Linux, and macOS — written in Rust.**

**English** · [Tiếng Việt](README.vi.md) · [Deutsch](docs/i18n/README.de.md) · [Русский](docs/i18n/README.ru.md) · [Español](docs/i18n/README.es.md) · [简体中文](docs/i18n/README.zh-CN.md)

[Website](https://motlysuana.org) · [Download](https://github.com/motly-suana/MotlySCL/releases/latest) · [Privacy](PRIVACY.md) · [Security](SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="docs/badge-release-en.svg" alt="Latest Release v1.8.2" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-5B62E8?style=for-the-badge" alt="GPL-3.0 License" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="docs/showcase-hero.png" alt="MotlySCL desktop interface" width="100%" />
</p>

MotlySCL is a native SoundCloud player built with Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). There is no Electron, Chromium, or WebView inside — just a single ~10 MB executable that stays out of your way while you work or game.

---

## Benchmarks & Footprint

| | **MotlySCL (`v1.8.2`)** | SoundCloud Web (Browser Tab) | Electron / WebView2 Wrappers |
| :--- | :--- | :--- | :--- |
| **Memory (Minimized to Tray)** | **2.0–8 MB** (`0%` CPU) | Browser stays resident | Chromium / WebView2 stays resident |
| **Memory (Open / Playing)** | **< 90 MB** (typically `35–85 MB`) | Browser tab + JS VM + media stack | Embedded renderer + audio process |
| **Download Size** | **10.93 MiB** (`.exe`) · **9.18 MiB** (AppImage) · **11.62 MiB** (`.dmg`) | Browser required | Full runtime installer |
| **Runs a Browser Inside** | **No** (Native Rust + OpenGL) | Yes | Yes |

| State | Windows Task Manager Capture |
| :--- | :--- |
| **Minimized to System Tray** (`5.2 MB` capture · `0%` CPU) | <img src="docs/ram-tray.png" alt="MotlySCL Task Manager RAM usage in system tray: 5.2 MB, 0% CPU" width="686" /> |
| **Active Song Playback** (`35.2 MB` capture · `0%` CPU) | <img src="docs/ram-playing.png" alt="MotlySCL Task Manager RAM usage during playback: 35.2 MB, 0% CPU" width="685" /> |

<sub>Measured on Windows 11 Pro (`v1.6.0` captures). Official `v1.8.2` releases include Windows MSVC `motly-scl.exe`, Linux `MotlySCL-x86_64.AppImage`, and macOS 11+ Universal `.dmg` / `.zip` — see [Latest Release (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) and [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.2/SHA256SUMS.txt) (prior `v1.8.0` VirusTotal scans: [Windows `.exe`](https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3) · [Linux AppImage](https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1) · [macOS `.dmg`](https://www.virustotal.com/gui/file/566ad6e38dd6b3ab62c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1)).</sub>

---

## What It Does

- **Playback & Audio:** Streams MP3, Ogg Opus, AAC, and HLS directly from SoundCloud. Supports non-DRM Go+ HQ (`256kbps` / `160kbps AAC`) when your account has Go+; DRM-encrypted Go+ tracks (Widevine/PlayReady) fall back cleanly to SoundCloud's 30-second preview with a `PREVIEW 30S` badge.
- **Audio Controls:** 10-band equalizer with custom presets, speed (`0.5x–2.0x`) and pitch (`-12` to `+12` semitones) controls, crossfade & AutoMix, volume normalization, A–B section loop, sleep timer, output device switching, and configurable disk cache (`50 MB–5 GB`).
- **Discovery, Library & Lyrics:** Search tracks and artists, open artist profiles, browse your on-demand **Following Feed** (uploads + reposts), Discover charts and Related Tracks radio, paste SoundCloud URLs directly (`Ctrl+V`), view synced lyrics from `LRCLib`, keep your last 50 played tracks locally (works in guest mode too), optionally enable **YouTube-style Playback Progress Resume** (opt-in in **Settings → Performance**, ~4.8 KB RAM, exact cached & HLS sub-segment seek while keeping AutoMix untouched), and import public playlists from YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso, or CSV.
- **Casting & Discord:** Cast to local Google Cast or DLNA/UPnP speakers right from the player bar, and optionally show what you're listening to via Discord Rich Presence.
- **UI & Low-RAM Mode:** 6 built-in themes (Liquid Glass, OLED Pitch Black, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 languages (English, Tiếng Việt, Deutsch, Русский, Español, 简体中文 — zero heap RAM for unused languages), Arabic RTL & CJK text support, floating miniplayer (`Ctrl+M`), and an **Ultra-Lite Mode** with 15 individual toggles plus opt-in Playback Progress Resume in **Settings → Performance** to turn off any feature you don't use.
- **Native OS Integration:** System tray / macOS menu bar with background playback, hardware media keys (Windows SMTC, Linux MPRIS, macOS Now Playing), single-instance window focus, and an optional one-shot update check (`HEAD` request only, never auto-downloads).

---

## Screenshots

<p align="center">
  <img src="docs/showcase-features.png" alt="MotlySCL views: Library, Discover, Playlist Importer, Synced Lyrics, Artist Profile, Equalizer" width="100%" />
</p>

<details>
<summary>Full-resolution screenshots (10 views)</summary>

- **Liked Tracks & Waveform Seekbar:** [docs/preview-library.png](docs/preview-library.png)
- **Discover Charts & Recommended Playlists:** [docs/preview-discover.png](docs/preview-discover.png)
- **Playlists & Playlist Importer:** [docs/preview-import.png](docs/preview-import.png)
- **Now Playing & Queue:** [docs/preview-nowplaying.png](docs/preview-nowplaying.png)
- **Synced Lyrics (`LRCLib`):** [docs/preview-lyrics.png](docs/preview-lyrics.png)
- **Quick Audio Controls:** [docs/preview-overlays.png](docs/preview-overlays.png)
- **Queue & Recently Played Drawer:** [docs/preview-queue.png](docs/preview-queue.png)
- **Artist Profile:** [docs/preview-profile.png](docs/preview-profile.png)
- **10-Band Equalizer:** [docs/preview-equalizer.png](docs/preview-equalizer.png)
- **Performance & Ultra-Lite Toggles:** [docs/preview-performance.png](docs/preview-performance.png)

</details>

---

## Install & Quick Start

Download the binary for your OS from [Releases (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) (Windows `.exe`, Linux `x86_64.AppImage`, macOS Universal `.dmg` / `.zip`), or install via CLI (downloads from GitHub Releases and checks `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

You can search and play public SoundCloud tracks immediately without an account.

### Signing In

Open **Settings → Account** (or click **Sign in with SoundCloud**):

1. **Browser Allow (Recommended):** One-click SoundCloud OAuth via [`motlysuana.org`](https://motlysuana.org) (open-source Go server at [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)).
2. **Firefox / Zen / LibreWolf Cookie Import:** Reads your active browser `oauth_token` cookie directly without locking the browser.
3. **Manual Token (`F12`):** Paste `oauth_token` (or a Cookie header / cURL snippet) from [soundcloud.com](https://soundcloud.com) to talk directly to SoundCloud with no intermediary server.

Config paths:
- **Windows:** `%APPDATA%\MotlySCL\MotlySCL\config\config.json`
- **Linux:** `~/.config/MotlySCL/config.json` *(on Wayland, defaults to XWayland for resizing; set `MOTLY_FORCE_WAYLAND=1` to force native Wayland)*
- **macOS:** `~/Library/Application Support/org.motlysuana.MotlySCL/config.json`
- **Portable mode:** Create an empty `config.json` next to the binary.

---

## Privacy & Security

Full details: [Privacy Policy](PRIVACY.md) · [Terms of Use](TERMS.md) · [Security Policy](SECURITY.md)

- **No telemetry or tracking:** Zero analytics, zero crash uploaders, zero background auto-updaters.
- **Open-source OAuth gateway:** SoundCloud OAuth requires a server-side `client_secret`, handled by [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (pure Go stdlib, GPL-3.0). Audio streams redirect (`302`) straight to SoundCloud's CDN and never pass through `motlysuana.org`. Signing out deletes your session on the server immediately, or you can self-host the gateway.
- **Direct mode:** Using Firefox cookie import or manual token paste talks only to SoundCloud and never contacts `motlysuana.org`.
- **Encrypted local credentials:** Saved tokens are never stored in plaintext — encrypted via Windows DPAPI on Windows, Secret Service (with `ChaCha20-Poly1305` fallback) on Linux, and `ChaCha20-Poly1305` on macOS.
- **Optional third-party calls:** Lyrics (`lrclib.net`), playlist import (allowlisted music sites), Discord RPC (local IPC only), and LAN Cast/DLNA never receive your SoundCloud credentials.

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `Left` / `Right` or `J` / `L` | Seek `-5s` / `+5s` |
| `Ctrl + Right` / `Ctrl + Left` | Next / Previous track |
| `M` | Mute / Unmute |
| `Scroll on Volume` | Volume `±5%` |
| `Ctrl + V` | Open SoundCloud URL |
| `Right-click track` | Play Next, Move Up/Down, Copy Link, View Artist, Like |
| `Ctrl + M` *(macOS: `⇧⌘M`)* | Toggle Floating Miniplayer |
| `Ctrl + F` | Focus search |
| `Ctrl + +` / `-` / `0` | Zoom UI |
| `?` or `Ctrl + /` | Shortcuts overlay |
| `Esc` | Close overlay / Now Playing / Miniplayer |
| Media Keys | Play, Pause, Next, Previous, Seek (works in tray) |

*(On macOS, `Ctrl` shortcuts use `⌘`.)*

---

## Roadmap

- [x] **v1.7:** Windows DPAPI & Linux Secret Service, native Linux AppImage (`MPRIS`, tray), Discover charts, Radio, synced lyrics, playlist importer, 6 themes, Floating Miniplayer, update checker.
- [x] **v1.8:** Native macOS Universal `.dmg`/`.zip` (Apple Silicon + Intel), Discord Rich Presence, Google Cast & DLNA speakers, 15 Performance toggles + opt-in YouTube-style Playback Progress Resume, on-demand Following Feed (uploads + reposts), 6 UI languages + Arabic RTL shaping, YouTube playlist import, local history & library cache, `mmap` system fonts.
- [ ] **Next:** Linux `.deb` / `.rpm` packages, remappable global hotkeys, drag-and-drop playlist ordering & pinned playlists, optional GPU audio visualizer, custom `theme.conf` palettes, and more UI languages.

---

## Building from Source

Uses pure-Rust dependencies (`rustls`, no OpenSSL) and a committed `desktop/Cargo.lock`.

**Windows (MSVC):**
```powershell
cd desktop
cargo test --locked
cargo build --release --locked
```

**Linux:**
```bash
sudo apt-get install -y pkg-config libasound2-dev libdbus-1-dev
cd desktop
cargo test --locked
cargo build --release --locked
```

**Cross-compile Windows `.exe` from Linux:**
```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu
cd desktop
cargo build --release --locked --target x86_64-pc-windows-gnu
```

**macOS (Universal `.app` / `.dmg`):**
```bash
# Requires Rust toolchain + Xcode Command Line Tools
./scripts/build-macos.sh --universal --dmg
```

---

## Contributors

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Creator & Maintainer
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Linux AppImage port, MPRIS D-Bus, tray, Secret Service, custom EQ presets & stability fixes ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Discover & Radio, 6 themes, Speed/Pitch DSP, LRCLib lyrics, Floating Miniplayer & Playlist Importer ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — macOS Universal `.app` port, menu bar tray, media keys, background playback & local keystore ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Fedora PipeWire audio routing, Chrome audio recovery & single-instance bug reports ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Arabic text shaping, RTL/bidi layout & bundled `Noto Sans Arabic` subset ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Disclaimer & License

MotlySCL (and [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) is an independent, unofficial open-source project and is not affiliated with or endorsed by SoundCloud Global Limited & Co. KG. Users are responsible for complying with SoundCloud's Terms of Use.

Released under **[GPL-3.0](LICENSE)**. Core SoundCloud API foundations adapted from [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod). Full third-party attributions are in [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
