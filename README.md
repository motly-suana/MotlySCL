<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Ultra-lightweight pure Native Rust SoundCloud desktop client for Windows, Linux &amp; macOS.**

[English](README.md) · [Tiếng Việt](README.vi.md) · [Security Policy](SECURITY.md) · [Privacy Policy](PRIVACY.md) · [Terms of Use](TERMS.md) · [Roadmap](#roadmap-to-v20) · [Website](https://motlysuana.org) · [Download Release](https://github.com/motly-suana/MotlySCL/releases/latest) · [Auth API Source](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="https://img.shields.io/github/v/release/motly-suana/MotlySCL?style=for-the-badge&color=FF5C1A&label=Release" alt="Latest Release" /></a>
  <a href="desktop/Cargo.toml"><img src="https://img.shields.io/badge/Pure_Rust-OpenGL_%C2%B7_egui-18161F?style=for-the-badge&logo=rust&logoColor=FF5C1A" alt="Pure Rust OpenGL" /></a>
  <a href="#benchmarks--footprint"><img src="https://img.shields.io/badge/RAM-2.0%E2%80%938_MB_Tray_%C2%B7_%3C90_MB_Open-10B981?style=for-the-badge" alt="2.0–8 MB Tray RAM · Under 90 MB Open" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-5B62E8?style=for-the-badge" alt="GPL-3.0 License" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

<p>
  <sub>
    <a href="https://github.com/topics/rust"><code>#rust</code></a> ·
    <a href="https://github.com/topics/soundcloud"><code>#soundcloud</code></a> ·
    <a href="https://github.com/topics/soundcloud-client"><code>#soundcloud-client</code></a> ·
    <a href="https://github.com/topics/music-player"><code>#music-player</code></a> ·
    <a href="https://github.com/topics/egui"><code>#egui</code></a> ·
    <a href="https://github.com/topics/rodio"><code>#rodio</code></a> ·
    <a href="https://github.com/topics/windows"><code>#windows</code></a> ·
    <a href="https://github.com/topics/native-app"><code>#native-app</code></a> ·
    <a href="https://github.com/topics/no-electron"><code>#no-electron</code></a> ·
    <a href="https://github.com/topics/gplv3"><code>#gplv3</code></a>
  </sub>
</p>

</div>

---

<p align="center">
  <img src="docs/showcase-hero.png" alt="MotlySCL v1.7.9 Showcase — Discover Charts, 3rd-Party Playlist Importer, Synced LRCLib Lyrics, Verified Artist Profile, Waveform Seekbar & AutoMix" width="100%" />
</p>

## Benchmarks & Footprint

| | **MotlySCL (`v1.8.1`)** | SoundCloud Web (Browser Tab) | Electron / WebView2 Wrappers |
| :--- | :--- | :--- | :--- |
| **Memory (Minimized to Tray)** | **2.0–8 MB** (`0%` CPU) | Browser process stays resident | Embedded Chromium / WebView2 stays resident |
| **Memory (Open Window / Playback)** | **< 90 MB** (typically `35–85 MB`) | Full browser tab + JS VM + media stack | Embedded browser renderer + audio process |
| **Download Size** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | Browser required | Full runtime installer |
| **Installed Disk Size** | **10.47 MiB** (`.exe`) / **9.02 MiB** (AppImage) / **10.47 MiB** (`.zip`) | Browser installation + cache | Runtime + bundled web assets |
| **Runs a Web Browser Inside** | **No** (Native Rust OpenGL) | Yes | Yes |

| State | Windows Task Manager Capture |
| :--- | :--- |
| **Minimized to System Tray** (`2.0–8 MB` · `5.2 MB` capture · `0%` CPU) | <img src="docs/ram-tray.png" alt="MotlySCL Task Manager RAM usage in system tray: 5.2 MB, 0% CPU" width="686" /> |
| **Active Song Playback** (`35.2 MB` snapshot · `< 90 MB` open window) | <img src="docs/ram-playing.png" alt="MotlySCL Task Manager RAM usage during playback: 35.2 MB (under 90 MB open window), 0% CPU" width="685" /> |

<sub><b>Note:</b> RAM and CPU captures above were measured directly via Windows Task Manager on a <b>Windows 11 Pro PC</b> (<code>v1.6.0</code> captures). Official builds publish verified artifacts and checksums for Windows MSVC <code>motly-scl.exe</code>, Linux <code>MotlySCL-x86_64.AppImage</code> (Ubuntu 20.04+ / <code>GLIBC_2.30+</code>, bundled <code>libasound.so.2</code> &amp; X11/Wayland libs with host PipeWire-ALSA routing), and macOS 11+ Universal <code>MotlySCL-macos.dmg</code> / <code>.zip</code> — see <a href="https://github.com/motly-suana/MotlySCL/releases/latest">Latest Release (<code>v1.8.1</code>)</a> and <a href="https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt">SHA256SUMS.txt</a> (and prior <code>v1.8.0</code> VirusTotal Reports: <a href="https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3">Windows .exe</a> · <a href="https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1">Linux AppImage</a> · <a href="https://www.virustotal.com/gui/file/566ad6e38dd6b3ab62c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1">macOS .dmg</a>).</sub>

---

## Overview

MotlySCL is a standalone desktop SoundCloud player written entirely in native Rust using `winit`, `glutin`, `egui_glow`/`egui` (OpenGL), `rodio`/`symphonia`, and `rustls`. It contains no Electron runtime, no Chromium, no WebView2 process, and no `eframe` poll loop — delivering ultra-low memory overhead, zero UI redraw spin while minimized to the system tray, and direct high-bitrate streaming from SoundCloud. Windows x64, Linux x86_64 AppImage, and macOS 11+ Universal `.dmg` / `.app` builds are available.

- **Browser-Guided Authentication & Open-Source Auth API:** Supports **1-click Browser OAuth Allow sign-in** via Motly's open-source OAuth 2.1 + PKCE gateway ([`motlysuana.org`](https://motlysuana.org) · [Go source](https://github.com/motly-suana/motly-auth-api)), automatic **Firefox / Zen / LibreWolf cookie import**, smart Cookie/cURL/JSON token paste, or direct `oauth_token` entry talking straight to `api-v2.soundcloud.com` over TLS (`rustls`). Zero telemetry, zero analytics, and zero password collection.
- **Audio Quality & Partial Go+ Support (No Widevine/PlayReady CDM):** Plays all standard SoundCloud streams (MP3, pure-Rust Ogg Opus, AAC, **AES-128-CBC `encrypted-hls`**) plus **non-DRM Go+ HQ (`256kbps` / `160kbps AAC`)** streams when your signed-in account has Go+ and SoundCloud provides non-CENC transcodings. Major-label Go+ tracks encrypted with **Widevine / PlayReady CENC DRM** cannot be decrypted by a pure native Rust client (no Chromium/WebView2 CDM), so MotlySCL cleanly plays SoundCloud's **official 30-second preview** with a clear amber **`PREVIEW 30S`** badge instead of failing.
- **Zero-Deadlock Instant Seek & Distortion-Free WSOLA Speed/Pitch DSP:** Pre-append decoder seeking (`32 KB` post-startup disk cache flushes eliminating high-speed starvation, non-blocking `#EXTINF` HLS segment jumps, HTTP `206` Range offsets, and Ogg page re-sync) paired with a WSOLA overlap-add engine (`±12 ms` cross-correlation search, unity-gain entry/exit bridging, zero mid-pipeline hard-clipping) and live Catmull-Rom Cubic Hermite pitch shifting (with 3-tap anti-aliasing FIR, working across MP3, AAC, HLS, and `None`-span Ogg Opus) delivers glitch-free `0.50x–2.00x` playback and resilient audio device recovery.
- **Artist Profiles, User Search & Liquid Glass UI:** Click any artist name across track rows, bottom player bar, Now Playing, or playlists to inspect their full Creator Profile (`Popular`, `Tracks`, `Playlists & Albums`, `Likes`, `Follow`), toggle `Tracks | Artists & Users` search, and enjoy frameless floating glass islands (`20px`/`22px` radii) over an animated 3-color cover-extracted backdrop with Unicode NFC support.
- **Zero-Spin System Tray, Auto-Suspend & Working-Set Trim:** Driven strictly by `ControlFlow::Wait`/`WaitUntil`, a `Condvar`-driven audio watcher (zero busy-wait polling), and automatic idle audio-sink suspension, paired with a dedicated headless background playback controller for auto-advance, Sleep Timer, global Windows Media Keys (SMTC), and tray controls. Minimizing to taskbar or tray pauses GPU updates immediately, evicts transient artwork/backdrop/icon textures and heavy optional CJK font fallbacks, and trims the Windows working set (`K32EmptyWorkingSet`).
- **Smooth Beat-Synced AutoMix & Zero-Texture Vector Overlays:** Equal-power Crossfade + lightweight **AutoMix Beat-Sync**, `-14 dBFS` **Smart Volume Normalization**, interactive **A–B Section Loop**, fade-out **Sleep Timer**, 72-bar vector waveform seekbar, slide-out **Queue & Recently Played Drawer** (last 50 tracks saved locally), **Quick Audio Popover**, **Shortcuts Modal (`?`)**, and native Win32 DWM frameless maximize/restore/minimize animations.
- **On-Demand Read-Only `mmap` Fonts & Zero Embedded Default Font Bloat (`v1.8.1`):** Disables `egui`'s embedded `epaint_default_fonts`, maps OS UI/CJK/Emoji system font files read-only via zero-copy OS `mmap` (`CreateFileMappingW`/`MapViewOfFile` on Windows, `mmap` on Linux/macOS — keeping font pages in OS shared page cache instead of private process heap), deduplicates redundant CJK `.ttc` packs, and flushes evicted `epaint::Fonts` + animations on minimize/tray.
- **Persistent Listening History, Instant Library Cache & Relative Track Age (`v1.8.1`):** Automatically persists your last 50 played tracks (`recent_history.json`, works identically in Guest / no-login mode and surfaces directly on the Search landing view & Queue drawer), caches signed-in Liked Tracks & Playlists locally (`library_cache.json`, purged immediately on Sign Out), displays localized relative track upload age (`2d ago`, `3 months ago` / `2 ngày trước`, `3 tháng trước`), and recovers missing artwork via multi-size SoundCloud CDN + artist avatar fallbacks.
- **Modular Performance Toggles & Ultra-Lite Mode (`Settings -> Performance & Features`):** Every visual effect and feature ships **enabled by default**, while low-RAM users can click **Enable Ultra-Lite Mode** or toggle any of the **14 modules individually** (Dynamic Backdrop & Liquid Glass, Artwork Mode: All Covers / Now Playing Only / Off, On-Demand CJK Fonts, 10-Band EQ, Speed/Pitch DSP, Crossfade/AutoMix, Smart Volume Normalization, Discover Charts, Related Tracks Radio, Synced Lyrics, Floating Miniplayer, Playlist Importer, **Wi-Fi Speakers: Google Cast & DLNA**, and **Discord Rich Presence**). Disabled settings persist in `config.json`, migrate cleanly from older bundles, stay permanently off across restarts, stop background tasks immediately, and free GPU textures, fonts, sockets, and memory buffers cleanly (including Win32 `K32EmptyWorkingSet`).
- **Wi-Fi Speakers (Google Cast & DLNA/UPnP) with Zero-RAM Idle:** Cast audio to local LAN Google Cast or DLNA/UPnP speakers right from the player bar (`mDNS` + `SSDP` on-demand scan + authenticated local HTTP range relay with a random 128-bit path token, suspending the local audio sink while casting and consuming 0 heap RAM and 0 background sockets when idle or disabled).
- **Discord Rich Presence & Native macOS Universal Integration (`v1.8.0`–`v1.8.1`):** Publishes live `"Listening to MotlySCL"` activity over local Discord IPC (cover art URL or `motlyscl_logo` fallback, live timestamps, custom Application ID support, 2 quick buttons, 0 sockets/CPU when idle or disabled), alongside prebuilt macOS 11+ Universal (`arm64 + x86_64`) `.dmg` / `.zip` bundles (`NSStatusItem` menu bar tray, `MPNowPlayingInfoCenter` / `MPRemoteCommandCenter` media keys, `NSProcessInfo` App Nap playback assertion + occluded stepping for uninterrupted background playback, `NSLocalNetworkUsageDescription` for macOS Sequoia+ Cast/DLNA, and `ChaCha20-Poly1305` local keystore).

---

## Interface Showcase

Six live Liquid Glass views across MotlySCL `v1.7.9` — **Liked Tracks & Quick Audio Controls (AutoMix, A–B Loop, Sleep Timer)**, **Discover Charts & Radio**, **3rd-Party Playlist Importer (Spotify, Apple Music, Deezer, Tidal, Amazon, Resso)**, **Now Playing & Synced `LRCLib` Lyrics**, **Verified Artist Profiles**, and **10-Band Parametric Equalizer**:

<p align="center">
  <img src="docs/showcase-features.png" alt="MotlySCL v1.7.9 Interface Showcase — Quick Audio Controls, Discover Charts, Playlist Importer, Synced Lyrics, Artist Profile, and 10-Band Equalizer" width="100%" />
</p>

<details>
<summary>Inspect all individual full-resolution views (10 screens)</summary>

- **Liked Tracks & Waveform Seekbar:** [docs/preview-library.png](docs/preview-library.png)
- **Discover Charts & Recommended Playlists:** [docs/preview-discover.png](docs/preview-discover.png)
- **Playlists & 3rd-Party Playlist Importer:** [docs/preview-import.png](docs/preview-import.png)
- **Immersive Now Playing & Up Next Queue:** [docs/preview-nowplaying.png](docs/preview-nowplaying.png)
- **Now Playing & Synced Lyrics (`LRCLib`):** [docs/preview-lyrics.png](docs/preview-lyrics.png)
- **Quick Audio Popover (AutoMix, Normalization, Sleep Timer, A–B Loop):** [docs/preview-overlays.png](docs/preview-overlays.png)
- **Slide-Out Queue & Recently Played Drawer:** [docs/preview-queue.png](docs/preview-queue.png)
- **Artist & Creator Profiles:** [docs/preview-profile.png](docs/preview-profile.png)
- **10-Band Graphic Equalizer & Custom Presets:** [docs/preview-equalizer.png](docs/preview-equalizer.png)
- **Performance & Ultra-Lite Mode Toggles:** [docs/preview-performance.png](docs/preview-performance.png)

</details>

---

## Features

| Category | Capabilities |
| :--- | :--- |
| **Audio Engine** | Lean streaming disk cache (`16 KB` write / `32 KB` read buffers, configurable `50 MB`–`5 GB` LRU ceiling with zero-path-allocation eviction), **Wi-Fi Speakers (Google Cast & DLNA/UPnP)** with zero-RAM idle/on-demand discovery & local audio-sink suspend while casting, **Equal-Power Crossfade & AutoMix Beat-Sync** (`Off` / `Crossfade` / `AutoMix`), idle audio-sink auto-suspend, `Condvar`-driven playback watcher, AAC 256kbps/160kbps (non-DRM tier streams; **partial Go+**: Widevine/PlayReady CENC tracks play 30s official preview with `PREVIEW 30S` badge), MP3, pure-Rust Ogg Opus, AES-128-CBC HLS & MPEG-TS PES audio extraction, lock-free pre-append async seek, bounded 28-entry LRU artwork cache, resilient WASAPI recovery |
| **DSP & Controls** | **Smart Volume Normalization** (`-14 dBFS` RMS AGC + soft peak limiter), 10-band graphic equalizer (`31 Hz`–`16 kHz`) with Auto-Headroom anti-clip, 8 built-in presets + **user custom presets** (separated apply chip & delete `"×"` action), live `cpal` output device switcher, lazy-allocated **WSOLA Speed (`0.50x`–`2.00x`) & Cubic Hermite Pitch (`-12` to `+12 st`)** DSP (`0` buffer overhead in passthrough, works uniformly on Opus/MP3/AAC), **Sleep Timer** (`End of Track`, `15–60m` with 2.4s fade-out + tray SMTC sync), **A–B Section Loop** (seekbar band + pins), scroll-wheel volume (`±5%`), clickable remaining time (`-1:42`), Shuffle & Repeat |
| **Discovery, Library & Lyrics** | **Direct SoundCloud URL Resolver** (paste/submit SoundCloud track, playlist, or artist URLs from Search or `Ctrl+V` with strict HTTPS allowlist), right-click **Track Context Menu** (`Play Now`, `Play Next`, `Move Up/Down`, `Copy Link`, `View Artist`, `Like`), **Recently Played History** (`recent_history.json`, max 50 tracks, `Up Next \| Recently Played` tabs), **Discover** charts & **Related Tracks Radio**, clickable synced **Lyrics (`LRCLib`)**, **3rd-Party Playlist Importer**, Track & Artists search, full **Artist Profiles** |
| **Appearance & Miniplayer** | Native Win32 DWM frameless maximize/restore/minimize animations, 72-bar minimal vector waveform seekbar + `AUTOMIX · BPM` pill badge, **Quick Audio Popover**, **Slide-Out Queue Drawer**, **Shortcuts Modal (`?` / `Ctrl+/`)**, bilingual UI (**English** / **Tiếng Việt**), 6 themes (**Liquid Glass**, **OLED Pitch Black**, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 10 accent modes, **Floating Miniplayer (`Ctrl+M`)**, adaptive `620×400` layout, UI zoom (`Ctrl +/-/0`), lazy CJK/Emoji fonts, frameless 8-way resize |
| **Performance & Ultra-Lite Mode** | All features **ON by default**; 14 persistent granular toggles in `config.json` + **1-click Ultra-Lite Mode** (Backdrop/Liquid Glass, Artwork `Full`/`Now Playing Only`/`Off`, CJK fonts, independent EQ, Speed/Pitch, Crossfade/AutoMix, Normalization, Discover, Radio, Lyrics, Miniplayer, Importer, Wi-Fi Speakers, Discord Rich Presence), unfocused window frame throttling, minimize-to-taskbar deep sleep & GPU/RAM eviction |
| **Windows, Linux & macOS Integration** | Zero-spin System Tray / Menu Bar (`ControlFlow::Wait`, Win32 `K32EmptyWorkingSet`, Linux `malloc_trim` + `ksni`, macOS `malloc_zone_pressure_relief` + `NSStatusItem`), **Discord Rich Presence** (local IPC `"Listening to MotlySCL"`, live timestamps, artwork URL / `motlyscl_logo`, 2 links), **One-Shot Startup/Manual Update Checker** (single 0-byte `HEAD` request, zero background polling, zero auto-download, toggleable in **About**), global media keys (`SMTC` / `MPRIS D-Bus` / macOS `MPRemoteCommandCenter` & `MPNowPlayingInfoCenter`), bundled `Noto Sans` for Linux & macOS Vietnamese rendering, `Windows DPAPI`, Linux `Secret Service` & macOS `ChaCha20-Poly1305` encryption, `.json.bak` recovery |

---

## Quick Start

1. Download `motly-scl.exe` (Windows x64 MSVC), `MotlySCL-x86_64.AppImage` (Linux x86_64, `GLIBC >= 2.30` with bundled `libasound.so.2` + `libxkbcommon*`/`libXrandr`/`libX11-xcb`/Wayland runtime libs & host PipeWire/PulseAudio routing), or `MotlySCL-macos.dmg` / `MotlySCL-macos.zip` (macOS 11+ Universal Apple Silicon & Intel) from the [Latest Release (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) — verify downloads cleanly against [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt).

   Or install in one command via CLI (downloads directly from official GitHub Releases and verifies `SHA256SUMS.txt`):
   ```bash
   # Linux / macOS
   curl -fsSL https://motlysuana.org/install.sh | sh
   ```
   ```powershell
   # Windows PowerShell
   irm https://motlysuana.org/install.ps1 | iex
   ```
2. Run `motly-scl.exe` on Windows, `chmod +x MotlySCL-x86_64.AppImage && ./MotlySCL-x86_64.AppImage` on Linux, or drag `MotlySCL.app` from `MotlySCL-macos.dmg` to **Applications** on macOS. Single-instance detection (`flock` + `0o600` Unix socket on Linux & macOS, `Local\` mutex + Named Pipe on Windows) ensures launching again cleanly raises the running window without spawning duplicate windows or tray icons. You can search and play public tracks immediately, or sign in to sync your Liked Tracks, Playlists, and non-DRM stream quality supported by your SoundCloud account (**partial Go+**: non-DRM Go+ HQ 256kbps streams play in full; Widevine/PlayReady CENC DRM tracks play their 30s official preview with a `PREVIEW 30S` badge).

Linux AppImages support X11/Wayland, native window decorations and resizing, **MPRIS D-Bus** media controls, **StatusNotifier (`ksni`)** system tray, automatic default audio route switching, and embedded `Noto Sans` for crisp Vietnamese rendering across distributions. On Wayland sessions with XWayland available, MotlySCL defaults to XWayland for reliable window resizing (`MOTLY_FORCE_WAYLAND=1` opts into native Wayland). Credentials on Linux are stored via **Secret Service** (GNOME Keyring / KWallet) and automatically fall back to encrypted `ChaCha20-Poly1305` (`local:v1:` with `0o600` `secrets.key`) when no Secret Service daemon is running so sessions persist across restarts without plaintext on disk.

### Signing In (Browser-Guided Login & Motly Auth API)

Open **Settings -> Account & General** (or click **Sign in with SoundCloud** from Liked Tracks / Playlists) and pick the tab matching your browser:

1. **Chrome / Edge / Brave & All Browsers (Recommended):** Click **Sign in with SoundCloud (Browser Allow)** to authorize via Motly's primary OAuth 2.1 + PKCE gateway (`https://motlysuana.org`, with automatic fallback — or click **Use Backup Auth Server** manually if needed).
2. **Firefox / Zen / LibreWolf / Floorp / Waterfox:** Click **Auto-Import Firefox / Zen Cookie** to safely copy and read your active `oauth_token` without locking the browser.
3. **Manual Token (`oauth_token` / Smart Paste via F12):** Log in at [soundcloud.com](https://soundcloud.com), press `F12` -> **Application** (Chrome/Edge) or **Storage** (Firefox) -> **Cookies**, copy `oauth_token` (or paste any Cookie header / cURL / JSON snippet), and click **Sign In**.

Your credentials are saved locally in `%APPDATA%\MotlySCL\MotlySCL\config\config.json` on Windows, `~/.config/MotlySCL/config.json` on Linux, or `~/Library/Application Support/org.motlysuana.MotlySCL/config.json` on macOS (or beside the binary if you create an empty `config.json` next to it for portable mode).

---

## Privacy & Security

MotlySCL is built to be auditable end-to-end across both the desktop client and the optional OAuth gateway — see **[Privacy Policy (`PRIVACY.md`)](PRIVACY.md)** (also live at [`motlysuana.org/privacy`](https://motlysuana.org/privacy)), **[Terms of Use (`TERMS.md`)](TERMS.md)** ([`motlysuana.org/terms`](https://motlysuana.org/terms)), and **[Security Policy (`SECURITY.md`)](SECURITY.md)** for full data handling, trust boundaries, outbound-network inventory, and private vulnerability reporting:

- **How `motlysuana.org` (Motly Auth API) works — 100% Open Source:**
  - SoundCloud's OAuth 2.1 + PKCE `Authorization Code` flow requires an app `client_secret` during code exchange and token refresh, so a lightweight gateway handles that exchange without ever embedding app secrets in the desktop binary.
  - The gateway source is completely public under the GPL-3.0 license at [`motly-suana/motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (pure Go standard library `net/http`, zero external frameworks).
  - **No token/query logging & strict headers:** Access/refresh tokens and URL query strings (OAuth `code`/`state`) are never written to access logs, responses enforce `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, outbound requests enforce strict SoundCloud host allowlists (SSRF protection), and `GET /tracks/{urn}/stream` returns an HTTP `302` directly to SoundCloud's CDN so audio bytes never transit `motlysuana.org`.
  - **Encrypted sessions & instant revocation:** OAuth tokens needed for session refresh are sealed at rest with **AES-256-GCM**, bound to an opaque random `session_id` (and strictly host-pinned so `motlysuana.org` sessions are never sent to backup hosts), and deleted server-side immediately via `POST /auth/logout` when you sign out. You can also self-host `motly-auth-api` with Docker or Fly.io.
- **Zero-Intermediary Mode (Direct SoundCloud Only):** If you prefer not to touch any OAuth gateway at all, use **Firefox / Zen Auto-Import** or paste your `oauth_token` directly (`F12` / Smart Paste). In direct-token mode, MotlySCL connects directly to SoundCloud (`soundcloud.com`, `api-v2.soundcloud.com`, and SoundCloud CDN hosts) over `rustls` TLS and never calls `motlysuana.org`.
- **Outbound Network Transparency:** MotlySCL includes **zero telemetry, zero crash-reporting uploaders, zero background polling / silent binary auto-updaters, and zero external audio downloaders**. Audio streaming and HTTPS-allowlisted `/resolve` links connect strictly to official SoundCloud endpoints (plus your selected OAuth gateway when signed in via 1-click Browser Allow). **Synced Lyrics** (`https://lrclib.net`), **Playlist Importer** (allowlisted YouTube/YouTube Music/Spotify/Apple/Deezer/Tidal/Amazon/Resso hosts with hop-by-hop redirect validation, 15s timeout, and 2 MiB size cap), and optional **Discord Rich Presence** (local Unix/NamedPipe IPC only, passing SoundCloud cover URL directly with zero image downloads and 0 tasks when OFF) run strictly without sending SoundCloud auth/origin headers. Optional **Wi-Fi Speakers (Google Cast & DLNA/UPnP)** run `mDNS`/`SSDP` LAN scans strictly when opened and only relay to verified private RFC1918 LAN speakers via an ephemeral localhost/LAN HTTP server guarded by a random 128-bit token (0 SoundCloud auth headers sent to speakers, 0 background sockets when closed or disabled). The **One-Shot Update Checker** sends at most a single 0-byte `HEAD` request to `https://github.com/motly-suana/MotlySCL/releases/latest` at startup (toggleable in **Settings → About**) or on manual button click using an isolated transient client dropped immediately, opening the GitHub Release page in your browser instead of downloading binaries. Listening history (`recent_history.json`, capped at 50 tracks) stays strictly local. See [`SECURITY.md`](SECURITY.md#3-complete-outbound-network-inventory) for the full inventory.
- **Local Token Encryption (`Windows DPAPI`, `Linux Secret Service` + `ChaCha20-Poly1305`, `macOS ChaCha20-Poly1305`):** On Windows, both `oauth_token` and `oauth_session_id` persisted in `config.json` are automatically sealed at rest via **Windows DPAPI** (`CryptProtectData` with `CRYPTPROTECT_UI_FORBIDDEN`, `dpapi:v1:` format) tied to your Windows user account. On Linux, they are stored in your **Secret Service** (`GNOME Keyring` / `KWallet` under `org.motlysuana.MotlySCL`) with automatic encrypted **ChaCha20-Poly1305** (`local:v1:` + `0o600` `secrets.key`) fallback when Secret Service is unavailable (never plaintext on disk). On macOS, they are sealed with **ChaCha20-Poly1305** (`ring`, `local:v1:` format) using a CSPRNG `0o600` `secrets.key` beside `config.json`, with temporary key/plaintext buffers volatile-zeroized after use (avoiding ad-hoc Keychain prompt loops).

---

## Roadmap to v2.0

Inspired by leading native desktop music players like [`ytm-rs`](https://github.com/grapedjuice/ytm-rs) and [`soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod):

### `v1.7` — Security, Linux AppImage, Rich Presence & Compact Mode
- [x] **Windows DPAPI & Linux Secret Service (`v1.7.0`–`v1.7.5`):** Encrypt stored `oauth_token` and `oauth_session_id` via **Windows DPAPI** (`CryptProtectData`) on Windows and **Secret Service** (`org.motlysuana.MotlySCL`) on Linux, with `0o600`/`O_EXCL` temp cookie import, strict host pinning, native Windows MSVC CI release builds, `PREVIEW 30S` handling, and custom EQ presets.
- [x] **Native Linux x86_64 AppImage (`v1.7.5`):** Pure Rust X11/Wayland support (`egui`/`winit`/`glutin`/`cpal`), **MPRIS D-Bus** media controls, **`ksni` StatusNotifierItem** tray, automatic default audio route switching, and bundled Noto Sans fonts.
- [x] **Discord Rich Presence (`v1.8.0`):** Live Discord `"Listening to MotlySCL"` status over local IPC (cover art URL / `motlyscl_logo`, artist, elapsed/remaining timestamps, 2 quick buttons, safe pause/quit clearing, zero-CPU reconnect) with an independent Performance toggle.
- [ ] **Compact Mini Player & Remappable Hotkeys:** [x] Always-on-top Floating Miniplayer (`Ctrl+M`) shipped; [ ] customizable global shortcuts in Settings remains planned.

### `v1.8` — Packaging Expansion, macOS & Update Experience
- [ ] **Linux `.deb` / `.rpm` Packages:** Native distro packages alongside the existing `x86_64.AppImage` artifact.
- [x] **Native macOS Universal `.dmg` / `.app` Builds & RAM/Stability Hardening (`v1.8.0`–`v1.8.1`):** Prebuilt Apple Silicon + Intel `.dmg` / `.zip` targeting macOS 11+, menu bar (`NSStatusItem`) tray controls with `NSProcessInfo` App Nap playback assertion & occluded stepping (uninterrupted background playback), `NSLocalNetworkUsageDescription` for Sequoia+ Cast/DLNA, native `MPNowPlayingInfoCenter` / `MPRemoteCommandCenter` media keys & Now Playing, `Window` menu, `ChaCha20-Poly1305` local credential store (plus Linux fallback & offline `library_cache.json`), read-only OS `mmap` font loading (zero embedded default font bloat), minimal OpenGL config, relative track upload age, resilient artwork CDN/avatar fallbacks, and audio mutex/crossfade + cancel-safe Cast/Discord hardening.
- [x] **One-Shot Update Checker (`v1.7.7`):** Non-intrusive release badge in Sidebar & Settings → **About** checking GitHub Releases once at launch (toggleable) or manually via a single 0-byte `HEAD` request (zero background polling, zero auto-download).

### `v1.9` — Playback Depth, Queue Organization & Visualizer
- [x] **Crossfade, AutoMix Beat-Sync, WSOLA Speed/Pitch DSP, Wi-Fi Speakers & 14 Modular Toggles (`v1.7.7`–`v1.8.0`):** Equal-power crossfade + lightweight BPM beat-matching (`AutoMix`), `-14 dBFS` RMS volume normalization with soft peak limiter, interactive seekbar A–B section loop, fade-out Sleep Timer, glitch-free WSOLA speed (`0.50x–2.00x`), Catmull-Rom Cubic Hermite live pitch shifting (including Ogg Opus), `v1.7.9` **Wi-Fi Speakers (Google Cast & DLNA/UPnP)**, `v1.7.10` **PipeWire/PulseAudio master-volume compliance** on Fedora/Arch AppImages (bundled `usr/lib/libasound.so.2` with host ALSA `LD_PRELOAD` preference), resilient cross-app audio reconnect & zero idle ALSA poll leaks, WASAPI friendly endpoint names, and cross-platform **single-instance activation**, plus `v1.8.0` **Discord Rich Presence**, **14 independent Performance toggles**, shared CJK/symbol font deduplication, and expanded X11/AppImage runtime bundling.
- [ ] **Queue Controls & Playlist Organization:** [x] Recently Played history (`recent_history.json`), `Play Next`, and queue Move Up/Down reordering shipped in `v1.7.7`; [ ] drag-and-drop playlist ordering and pinned sidebar playlists remain planned (online streaming only — no offline downloading).
- [ ] **Synced Lyrics (`LRCLib`) & Audio Visualizer:** [x] Clickable time-synced `LRCLib` lyrics shipped in Now Playing; [ ] optional low-CPU GPU spectrum/waveform visualizer remains planned.

### `v2.0` — Discovery, Theme Engine & Ecosystem
- [x] **Personalized Feed, Charts & Autoplay Radio:** Discover `Trending` / `Top 50` charts across 11 genres, recommended playlists (`/mixed-selections`), and Related Tracks Radio (`/tracks/{id}/related`).
- [ ] **Playlist Importer & Custom Theme Engine:** [x] Public playlist/CSV importer and 6 theme presets (`OLED Pitch Black`, `Midnight Navy`, `Nord Arctic`, `Rosé Pine`, `Flat Minimal`, `Liquid Glass`) shipped; [ ] custom `theme.conf` palettes & Win11 Mica remain planned.
- [ ] **Opt-In In-App Updater & Multi-Language Pack:** Optional one-click updates (Windows & Linux AppImage) and community translations alongside English & Tiếng Việt.

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `Left` / `Right` or `J` / `L` | Seek `-5s` / `+5s` |
| `Ctrl + Right` / `Ctrl + Left` | Next / Previous track (or restart if past 3s) |
| `M` | Mute / Unmute |
| `Scroll on Volume` | Adjust volume `±5%` |
| `Ctrl + V` | Paste & open SoundCloud URL directly |
| `Right-click track` | Context menu (`Play Now`, `Play Next`, `Move Up/Down`, `Copy Link`, `View Artist`, `Like`) |
| `Ctrl + M` | Toggle Floating Miniplayer |
| `Ctrl + F` | Focus search bar |
| `Ctrl + +` / `-` / `0` | Zoom UI in / out / reset |
| `?` or `Ctrl + /` | Toggle Keyboard & Mouse Shortcuts modal |
| `Esc` | Dismiss active overlay / Close Now Playing / Exit Miniplayer |
| Hardware Media Keys | Play, Pause, Next, Previous, Seek (works while minimized to tray) |

---

## Building from Source

MotlySCL uses pure-Rust crates (`rustls-tls`, zero OpenSSL/native-tls dependencies), commits `desktop/Cargo.lock` for reproducible dependency resolution (`--locked`), and supports both native Windows MSVC builds and Linux-to-Windows cross-compilation.

### Build Natively on Windows (MSVC — Official Release Target)

Requires the Rust MSVC toolchain and Windows SDK (`rc.exe`, included with Visual Studio Build Tools C++):

```powershell
cd desktop
cargo test --locked
cargo build --release --locked
```

Output binary: `desktop/target/release/motly-scl.exe`

### Build Natively on Linux

```bash
sudo apt-get install -y pkg-config libasound2-dev libdbus-1-dev
cd desktop
cargo test --locked
cargo build --release --locked
```

Output binary: `desktop/target/release/motly-scl`

### Cross-Compile Windows `.exe` from Linux

```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu

cd desktop
cargo test --locked
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Output binary: `desktop/target/x86_64-pc-windows-gnu/release/motly-scl.exe`
### Build on macOS (Universal `.app`)

Requires the Rust toolchain and Xcode Command Line Tools (`xcode-select --install`). No Homebrew packages, no Electron or WebView.

```bash
# Builds arm64 + x86_64, assembles MotlySCL.app, ad-hoc signs it, and packs a zip/dmg
./scripts/build-macos.sh --universal --dmg

# Native architecture only, no .dmg
./scripts/build-macos.sh
```

Outputs:

| Path | What it is |
| :--- | :--- |
| `dist/MotlySCL.app` | App bundle with the native macOS squircle icon |
| `dist/MotlySCL-<version>-macos.zip` | Zipped bundle |
| `dist/MotlySCL-<version>-macos.dmg` | Drag-to-Applications image (`--dmg`) |
| `dist/SHA256SUMS.txt` | Checksums |

Manual build without the script:

```bash
cd desktop
cargo test --locked
cargo build --release --locked
```

#### macOS integration

| Area | Behaviour |
| :--- | :--- |
| Window chrome | Native titlebar and traffic lights; AppKit is pinned to Dark Aqua so the chrome matches the bundled themes |
| Menu bar | `MotlySCL` App menu plus a native **Window** menu (`⌘M` minimize, `⌘W` close, Zoom, Bring All to Front) |
| Menu-bar extra | `NSStatusItem` (Hide/Show, Play/Pause, Next, Previous, Quit); closing the window with *Minimize to Menu Bar* parks the app there and drops the Dock icon |
| Media keys | F8/F9/F10, AirPods and keyboard transport buttons via `MPRemoteCommandCenter` |
| Now Playing | Title, artist, elapsed time and album art in Control Center, the Lock Screen and the Touch Bar |
| Shortcuts | Every `Ctrl` binding becomes **⌘**; the floating miniplayer is **⇧⌘M** because ⌘M is *Window ▸ Minimize* |
| Credentials | ChaCha20-Poly1305 envelope (`local:v1:`) with a `0600` `secrets.key` beside `config.json` |
| Configuration | `~/Library/Application Support/org.motlysuana.MotlySCL/` (portable mode still works) |

#### Regenerating the macOS icon

```bash
python3 -m pip install Pillow      # tooling only
python3 scripts/make-macos-icon.py # rewrites packaging/macos/AppIcon.icns
```

---

## Contributors

Thanks to everyone helping push native Rust performance and cross-platform polish forward:

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Creator & Maintainer (OpenGL engine, HLS/seek pipeline, Windows DPAPI, `motly-auth-api`)
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Native Linux `x86_64` AppImage port, MPRIS D-Bus, `ksni` tray, Secret Service storage, custom EQ presets & 20-point stability/security fixes ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Discover charts & Radio, 6 themes (OLED Pitch Black), Speed/Pitch Shift DSP, Synced LRCLib Lyrics, Floating Miniplayer, Playlist Importer & Win32 resize controls ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — Native macOS universal `.app` port, `NSStatusItem` Menu Bar tray & background playback, `MPNowPlayingInfoCenter` / `MPRemoteCommandCenter` media controls, Dock/Window menu integration, `ChaCha20-Poly1305` local credential store & legacy macOS key/config migration ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Reported & isolated Linux Fedora 45 PipeWire master-volume routing, Chrome audio contention recovery, and single-instance duplicate window/tray fixes for `v1.7.10` ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Contextual Arabic text shaping & Unicode bidirectional (RTL/mixed-script) layout across desktop labels, lyrics copy preservation, and bundled Arabic-only `Noto Sans Arabic` subset ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Disclaimer

**MotlySCL** (and the optional OAuth gateway [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) is an **independent, unofficial open-source project**. It is **not affiliated with, associated with, endorsed, sponsored, or certified by SoundCloud Global Limited & Co. KG** ("SoundCloud").

All product names, logos, and trademarks — including **SoundCloud** and **SoundCloud Go+** — remain the property of their respective owners and are used strictly to identify service compatibility. MotlySCL only accesses audio streams, official previews, and account endpoints permitted by SoundCloud for your active session; users are solely responsible for complying with SoundCloud's Terms of Use.

---

## License

MotlySCL (`Copyright (C) 2026 Motlysuana`) is released under the **[GNU General Public License v3.0 (GPLv3)](LICENSE)**.

Core SoundCloud API, authentication, and design foundations adapted from [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) as well as all bundled open-source Rust dependencies (`egui`, `winit`, `rodio`, `symphonia`, `rustls`, `reqwest`, `tokio`, etc.) are attributed with full copyright and license notices in **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)** (generated via `cargo-about`). See also **[Privacy Policy (`PRIVACY.md`)](PRIVACY.md)**, **[Terms of Use (`TERMS.md`)](TERMS.md)**, and **[Security Policy (`SECURITY.md`)](SECURITY.md)**.

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
