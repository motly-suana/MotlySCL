<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Ein leichter SoundCloud-Desktop-Client für Windows, Linux und macOS — geschrieben in Rust.**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · **Deutsch** · [Русский](README.ru.md) · [Español](README.es.md) · [简体中文](README.zh-CN.md)

[Website](https://motlysuana.org) · [Download](https://github.com/motly-suana/MotlySCL/releases/latest) · [Datenschutz](../../PRIVACY.md) · [Sicherheit](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="Aktuelle Version v1.8.2" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/Lizenz-GPL--3.0-5B62E8?style=for-the-badge" alt="GPL-3.0 Lizenz" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="MotlySCL Desktop-Oberfläche" width="100%" />
</p>

MotlySCL ist ein nativer SoundCloud-Player in Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). Kein Electron, kein Chromium und kein WebView — nur eine einzelne ~10 MB große ausführbare Datei, die beim Arbeiten oder Spielen unauffällig im Hintergrund bleibt.

---

## Benchmarks & Speicherbedarf

| | **MotlySCL (`v1.8.2`)** | SoundCloud Web (Browser-Tab) | Electron / WebView2-Wrapper |
| :--- | :--- | :--- | :--- |
| **RAM (Im Infobereich / Tray)** | **2,0–8 MB** (`0%` CPU) | Browser bleibt im Speicher | Chromium / WebView2 bleibt im Speicher |
| **RAM (Geöffnet / Wiedergabe)** | **< 90 MB** (typisch `35–85 MB`) | Browser-Tab + JS-VM + Media-Stack | Eingebetteter Renderer + Audioprozess |
| **Download-Größe** | **10,93 MiB** (`.exe`) · **9,18 MiB** (AppImage) · **11,62 MiB** (`.dmg`) | Browser erforderlich | Vollständiger Runtime-Installer |
| **Eingebetteter Webbrowser** | **Nein** (Natives Rust + OpenGL) | Ja | Ja |

| Zustand | Windows Task-Manager-Aufnahme |
| :--- | :--- |
| **Im Infobereich minimiert** (`5,2 MB` · `0%` CPU) | <img src="../ram-tray.png" alt="MotlySCL RAM-Verbrauch im Systemtray: 5,2 MB, 0% CPU" width="686" /> |
| **Aktive Musikwiedergabe** (`35,2 MB` · `0%` CPU) | <img src="../ram-playing.png" alt="MotlySCL RAM-Verbrauch bei Wiedergabe: 35,2 MB, 0% CPU" width="685" /> |

<sub>Gemessen unter Windows 11 Pro (`v1.6.0`-Messungen). Offizielle `v1.8.2`-Releases umfassen Windows MSVC `motly-scl.exe`, Linux `MotlySCL-x86_64.AppImage` und macOS 11+ Universal `.dmg` / `.zip` — siehe [Neuestes Release (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) und [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.2/SHA256SUMS.txt) (vorherige `v1.8.0` VirusTotal-Prüfungen: [Windows `.exe`](https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3) · [Linux AppImage](https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1) · [macOS `.dmg`](https://www.virustotal.com/gui/file/566ad6e38dd6b3ab6c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1)).</sub>

---

## Funktionsumfang

- **Wiedergabe & Audio:** Streamt MP3, Ogg Opus, AAC und HLS direkt von SoundCloud. Unterstützt DRM-freies Go+ HQ (`256kbps` / `160kbps AAC`) bei aktivem Go+-Konto; DRM-geschützte Go+-Titel (Widevine/PlayReady) fallen sauber auf die offizielle 30-Sekunden-Vorschau mit dem Hinweis `PREVIEW 30S` zurück.
- **Audio-Steuerung:** 10-Band-Equalizer mit eigenen Presets, Tempo- (`0,5x–2,0x`) und Tonhöhenregelung (`-12` bis `+12` Halbtöne), Crossfade & AutoMix, Lautstärkenormalisierung, A–B-Schleife, Einschlaf-Timer, Umschalten des Ausgabegeräts und konfigurierbarer Disk-Cache (`50 MB–5 GB`).
- **Entdecken, Mediathek & Songtexte:** Suche nach Titeln und Künstlern, Künstlerprofile, Discover-Charts und Ähnliche-Titel-Radio, direktes Einfügen von SoundCloud-URLs (`Ctrl+V`), synchronisierte Songtexte via `LRCLib`, lokaler Verlauf der letzten 50 Titel (auch im Gastmodus) und Playlist-Import von YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso oder CSV.
- **Casting & Discord:** Direkt aus der Wiedergabeleiste auf lokale Google-Cast- oder DLNA/UPnP-Lautsprecher streamen und optional den aktuellen Titel über Discord Rich Presence anzeigen.
- **Oberfläche & Low-RAM-Modus:** 6 integrierte Designs (Liquid Glass, OLED Pitch Black, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 Sprachen (English, Tiếng Việt, Deutsch, Русский, Español, 简体中文 — null Heap-RAM für ungenutzte Sprachen), Unterstützung für Arabisch/CJK, schwebender Miniplayer (`Ctrl+M`) und ein **Ultra-Lite-Modus** mit 15 einzelnen Schaltern sowie optionaler YouTube-artiger Fortsetzungsposition (Opt-in, ~4,8 KB RAM) unter **Einstellungen → Leistung**, um nicht genutzte Module komplett abzuschalten.
- **Native Systemintegration:** Systemtray / macOS-Menüleiste mit Hintergrundwiedergabe, Hardware-Medientasten (Windows SMTC, Linux MPRIS, macOS Now Playing), Single-Instance-Fensterfokus und optionale einmalige Update-Prüfung (nur `HEAD`-Anfrage, niemals automatische Downloads).

---

## Screenshots

<p align="center">
  <img src="../showcase-features.png" alt="MotlySCL Ansichten: Mediathek, Entdecken, Playlist-Importer, Synchrone Songtexte, Künstlerprofil, Equalizer" width="100%" />
</p>

<details>
<summary>Screenshots in voller Auflösung (10 Ansichten)</summary>

- **Gefällt mir & Wellenform-Fortschritt:** [docs/preview-library.png](../preview-library.png)
- **Discover-Charts & Empfohlene Playlists:** [docs/preview-discover.png](../preview-discover.png)
- **Playlists & Playlist-Importer:** [docs/preview-import.png](../preview-import.png)
- **Aktuelle Wiedergabe & Warteschlange:** [docs/preview-nowplaying.png](../preview-nowplaying.png)
- **Synchrone Songtexte (`LRCLib`):** [docs/preview-lyrics.png](../preview-lyrics.png)
- **Schnell-Audiosteuerung:** [docs/preview-overlays.png](../preview-overlays.png)
- **Warteschlange & Zuletzt gespielt:** [docs/preview-queue.png](../preview-queue.png)
- **Künstlerprofil:** [docs/preview-profile.png](../preview-profile.png)
- **10-Band-Equalizer:** [docs/preview-equalizer.png](../preview-equalizer.png)
- **Leistung & Ultra-Lite-Schalter:** [docs/preview-performance.png](../preview-performance.png)

</details>

---

## Installation & Schnellstart

Lade das passende Paket für dein Betriebssystem unter [Releases (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) herunter (Windows `.exe`, Linux `x86_64.AppImage`, macOS Universal `.dmg` / `.zip`) oder installiere per CLI (lädt von GitHub Releases und prüft `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Du kannst öffentliche SoundCloud-Titel sofort ohne Konto suchen und abspielen.

### Anmelden

Öffne **Einstellungen → Konto** (oder klicke auf **Mit SoundCloud anmelden**):

1. **Browser-Freigabe (Empfohlen):** 1-Klick SoundCloud-OAuth über [`motlysuana.org`](https://motlysuana.org) (Open-Source-Go-Server unter [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)).
2. **Firefox / Zen / LibreWolf Cookie-Import:** Liest dein aktives `oauth_token`-Cookie direkt aus dem Browser, ohne ihn zu sperren.
3. **Manueller Token (`F12`):** Füge `oauth_token` (oder einen Cookie-Header / cURL-Ausschnitt) von [soundcloud.com](https://soundcloud.com) ein, um ohne Zwischenserver direkt mit SoundCloud zu kommunizieren.

Konfigurationspfade:
- **Windows:** `%APPDATA%\MotlySCL\MotlySCL\config\config.json`
- **Linux:** `~/.config/MotlySCL/config.json` *(nutzt unter Wayland standardmäßig XWayland für sauberes Skalieren; mit `MOTLY_FORCE_WAYLAND=1` lässt sich natives Wayland erzwingen)*
- **macOS:** `~/Library/Application Support/org.motlysuana.MotlySCL/config.json`
- **Portabler Modus:** Lege eine leere `config.json` neben der ausführbaren Datei ab.

---

## Datenschutz & Sicherheit

Vollständige Details: [Datenschutzerklärung](../../PRIVACY.md) · [Nutzungsbedingungen](../../TERMS.md) · [Sicherheitsrichtlinie](../../SECURITY.md)

- **Keine Telemetrie & kein Tracking:** Null Analyse-Skripte, null Absturz-Uploads, kein Hintergrund-Auto-Updater.
- **Open-Source-OAuth-Gateway:** SoundCloud-OAuth erfordert ein serverseitiges `client_secret`, verwaltet durch [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (reine Go-Standardbibliothek, GPL-3.0). Audiostreams leiten per HTTP `302` direkt auf SoundClouds CDN weiter und laufen niemals über `motlysuana.org`. Beim Abmelden wird deine Sitzung sofort auf dem Server gelöscht, oder du hostest das Gateway selbst.
- **Direktmodus:** Beim Cookie-Import aus Firefox oder manuellem Token-Einfügen spricht die App ausschließlich mit SoundCloud und kontaktiert niemals `motlysuana.org`.
- **Verschlüsselte lokale Zugangsdaten:** Gespeicherte Tokens werden niemals im Klartext abgelegt — verschlüsselt über Windows DPAPI unter Windows, Secret Service (mit `ChaCha20-Poly1305`-Fallback) unter Linux und `ChaCha20-Poly1305` unter macOS.
- **Optionale Drittanbieter-Aufrufe:** Songtexte (`lrclib.net`), Playlist-Import (Allowlist-Musikdienste), Discord RPC (nur lokales IPC) und LAN Cast/DLNA erhalten niemals deine SoundCloud-Zugangsdaten.

---

## Tastenkürzel

| Tastenkürzel | Aktion |
| :--- | :--- |
| `Space` | Wiedergabe / Pause |
| `Links` / `Rechts` oder `J` / `L` | `-5s` / `+5s` springen |
| `Ctrl + Rechts` / `Ctrl + Links` | Nächster / Vorheriger Titel |
| `M` | Stummschalten / Ton an |
| `Mausrad auf Lautstärke` | Lautstärke `±5%` |
| `Ctrl + V` | SoundCloud-URL direkt öffnen |
| `Rechtsklick auf Titel` | Als Nächstes, Hoch/Runter verschieben, Link kopieren, Künstler öffnen, Gefällt mir |
| `Ctrl + M` *(macOS: `⇧⌘M`)* | Schwebenden Miniplayer umschalten |
| `Ctrl + F` | Suche fokussieren |
| `Ctrl + +` / `-` / `0` | UI-Zoom anpassen |
| `?` oder `Ctrl + /` | Tastenkürzel-Übersicht |
| `Esc` | Overlay / Aktuelle Wiedergabe / Miniplayer schließen |
| Medientasten | Wiedergabe, Pause, Nächster, Vorheriger, Spulen (funktioniert auch im Tray) |

*(Unter macOS verwenden `Ctrl`-Kürzel die Taste `⌘`.)*

---

## Roadmap

- [x] **v1.7:** Windows DPAPI & Linux Secret Service, natives Linux AppImage (`MPRIS`, Tray), Discover-Charts, Radio, synchrone Songtexte, Playlist-Importer, 6 Designs, schwebender Miniplayer, Update-Checker.
- [x] **v1.8:** Natives macOS Universal `.dmg`/`.zip` (Apple Silicon + Intel), Discord Rich Presence, Google Cast & DLNA-Lautsprecher, 15 Leistungsschalter + Opt-in-Wiedergabeposition, Following-Feed (Uploads + Reposts), YouTube-Playlist-Import, lokaler Verlauf & Mediathek-Cache, `mmap`-Systemschriften, 6 UI-Sprachen mit 0-Heap-Speicherarchitektur.
- [ ] **Als Nächstes:** Native Linux-`.deb`- / `.rpm`-Pakete, frei belegbare globale Hotkeys, Drag-and-Drop-Playlist-Sortierung & angeheftete Playlists, optionaler GPU-Audio-Visualizer, eigene `theme.conf`-Paletten und weitere UI-Sprachen.

---

## Aus dem Quellcode bauen

Nutzt reine Rust-Abhängigkeiten (`rustls`, kein OpenSSL) und eine versionierte `desktop/Cargo.lock`.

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

**Windows `.exe` unter Linux cross-kompilieren:**
```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu
cd desktop
cargo build --release --locked --target x86_64-pc-windows-gnu
```

**macOS (Universal `.app` / `.dmg`):**
```bash
# Erfordert Rust-Toolchain + Xcode Command Line Tools
./scripts/build-macos.sh --universal --dmg
```

---

## Mitwirkende

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Ersteller & Maintainer
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Linux-AppImage-Port, MPRIS D-Bus, Tray, Secret Service, eigene EQ-Presets & Stabilitätsfixes ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Discover & Radio, 6 Designs, Tempo/Tonhöhe-DSP, LRCLib-Songtexte, schwebender Miniplayer & Playlist-Importer ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — macOS Universal `.app`-Port, Menüleisten-Tray, Medientasten, Hintergrundwiedergabe & lokaler Keystore ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Fedora-PipeWire-Audiorouting, Chrome-Audio-Wiederherstellung & Single-Instance-Fehlerberichte ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Arabische Textformung, RTL/Bidi-Layout & kompaktes `Noto Sans Arabic`-Subset ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Haftungsausschluss & Lizenz

MotlySCL (sowie [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) ist ein unabhängiges, inoffizielles Open-Source-Projekt und steht in keiner Verbindung zu SoundCloud Global Limited & Co. KG. Nutzer sind selbst dafür verantwortlich, die Nutzungsbedingungen von SoundCloud einzuhalten.

Veröffentlicht unter **[GPL-3.0](../../LICENSE)**. Zentrale SoundCloud-API-Grundlagen wurden von [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) adaptiert. Vollständige Drittanbieter-Hinweise finden sich in [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
