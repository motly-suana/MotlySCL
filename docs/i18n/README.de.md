<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Ein leichter SoundCloud-Desktop-Client für Windows, Linux und macOS — geschrieben in Rust.**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · **Deutsch** · [Русский](README.ru.md) · [Español](README.es.md) · [简体中文](README.zh-CN.md)

[Website](https://motlysuana.org) · [Download](https://github.com/motly-suana/MotlySCL/releases/latest) · [Datenschutz](../../PRIVACY.md) · [Sicherheit](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="Aktuelle Version v1.8.1" /></a>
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

MotlySCL ist ein nativer SoundCloud-Player in Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). Kein Electron, kein Chromium, kein WebView — nur eine ~10 MB große Anwendung, die beim Arbeiten oder Spielen unauffällig im Hintergrund läuft.

---

## Ressourcenverbrauch

| | **MotlySCL (`v1.8.1`)** | SoundCloud Web (Browser-Tab) | Electron / WebView2 Apps |
| :--- | :--- | :--- | :--- |
| **RAM (Im Infobereich / Tray)** | **2,0–8 MB** (`0%` CPU) | Browser bleibt im RAM | Chromium / WebView2 bleibt im RAM |
| **RAM (Geöffnet / Wiedergabe)** | **< 90 MB** (typisch `35–85 MB`) | Browser-Tab + JS-Engine + Media | Eingebetteter Renderer + Audio |
| **Download-Größe** | **10,47 MiB** (`.exe`) · **9,02 MiB** (AppImage) · **11,26 MiB** (`.dmg`) | Browser nötig | Großer Runtime-Installer |
| **Eingebetteter Browser** | **Nein** (Rust + OpenGL) | Ja | Ja |

| Zustand | Windows Task-Manager |
| :--- | :--- |
| **Im Infobereich minimiert** (`5,2 MB` · `0%` CPU) | <img src="../ram-tray.png" alt="MotlySCL im Infobereich: 5,2 MB RAM, 0% CPU" width="686" /> |
| **Aktive Wiedergabe** (`35,2 MB` · `0%` CPU) | <img src="../ram-playing.png" alt="MotlySCL bei Wiedergabe: 35,2 MB RAM, 0% CPU" width="685" /> |

<sub>Gemessen unter Windows 11 Pro (`v1.6.0`). Offizielle `v1.8.1`-Builds gibt es für Windows MSVC, Linux `x86_64.AppImage` und macOS 11+ Universal `.dmg` / `.zip` — siehe [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) und [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt).</sub>

---

## Funktionen

- **Wiedergabe & Audio:** Streamt MP3, Ogg Opus, AAC und HLS direkt von SoundCloud. Unterstützt DRM-freie Go+ HQ-Streams (`256kbps` / `160kbps AAC`) mit Go+-Konto; DRM-geschützte Titel (Widevine/PlayReady) spielen sauber die 30s-Vorschau mit `PREVIEW 30S`-Hinweis.
- **Audio-Steuerung:** 10-Band-Equalizer mit eigenen Presets, Tempo (`0,5x–2,0x`) & Tonhöhe (`-12` bis `+12` Halbtöne), Crossfade & AutoMix, Lautstärkenormalisierung, A–B-Schleife, Sleep-Timer, Live-Ausgabegerätewechsel und konfigurierbarer Disk-Cache (`50 MB–5 GB`).
- **Entdecken, Bibliothek & Songtexte:** Suche nach Titeln und Künstlern, Künstlerprofile, Discover-Charts & Radio, SoundCloud-Links direkt einfügen (`Ctrl+V`), synchronisierte Songtexte via `LRCLib`, lokaler Verlauf (letzte 50 Titel, auch ohne Login) und Playlist-Import von YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso oder CSV.
- **Casting & Discord:** Direkt auf Google Cast- oder DLNA/UPnP-Lautsprecher im WLAN streamen sowie optionale Discord Rich Presence.
- **Oberfläche & Ultra-Lite:** 6 Themes (Liquid Glass, OLED Tiefschwarz, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 Sprachen (`EN`, `VI`, `DE`, `RU`, `ES`, `简体中文`), schwebender Miniplayer (`Ctrl+M`) und **Ultra-Lite-Modus** mit 14 einzelnen Schaltern unter **Einstellungen → Leistung**.
- **Systemintegration:** Infobereich / macOS-Menüleiste mit Hintergrundwiedergabe, Media-Tasten (Windows SMTC, Linux MPRIS, macOS Now Playing) und optionaler einmaliger Update-Check (nur `HEAD`-Anfrage, kein Auto-Download).

---

## Screenshots

<p align="center">
  <img src="../showcase-features.png" alt="MotlySCL Ansichten" width="100%" />
</p>

---

## Installation & Schnellstart

Lade die passende Datei für dein Betriebssystem unter [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) herunter oder installiere per CLI (lädt von GitHub Releases und prüft `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Öffentliche Titel lassen sich sofort ohne Konto suchen und abspielen. Zum Anmelden öffne **Einstellungen → Konto** (1-Klick Browser-OAuth über [`motlysuana.org`](https://motlysuana.org), Firefox/Zen-Cookie-Import oder manuelles `oauth_token`).

---

## Datenschutz, Lizenz & Mitwirkende

- **Keine Telemetrie:** Keine Analyse-Skripte, keine Absturz-Uploads, kein Auto-Updater. Tokens werden lokal verschlüsselt (Windows DPAPI, Linux Secret Service / `ChaCha20-Poly1305`, macOS `ChaCha20-Poly1305`). Details in [PRIVACY.md](../../PRIVACY.md) und [SECURITY.md](../../SECURITY.md).
- **Lizenz:** Veröffentlicht unter **[GPL-3.0](../../LICENSE)**. Unabhängiges Open-Source-Projekt, nicht mit SoundCloud verbunden.
- **Mitwirkende:** Siehe vollständige Liste in der [englischen README](../../README.md#contributors).
