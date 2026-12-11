# Changelog

All notable changes to **MotlySCL** are summarized below. Detailed bilingual release notes, download tables, and SHA-256 checksums live in [`docs/releases/`](docs/releases/) and [GitHub Releases](https://github.com/motly-suana/MotlySCL/releases).

## [Unreleased]

- **Security & Supply-Chain Hardening:**
  - Added GitHub Build Provenance Attestations (`actions/attest-build-provenance`) and automated VirusTotal scanning to the release pipeline (`.github/workflows/release.yml`), with preservation in `release-notes.yml`.
  - Added automated security scanning workflows: RustSec dependency advisory audit + Gitleaks secret scanning (`.github/workflows/security.yml`), CodeQL static analysis for `actions` & `rust` (`.github/workflows/codeql.yml`), OpenSSF Scorecard (`.github/workflows/scorecard.yml`), and weekly Dependabot updates (`.github/dependabot.yml`).
  - Added manual 2-step SignPath Foundation test-signing dry-run workflow (`.github/workflows/signpath-test.yml`).
  - Removed the Firefox `cookies.sqlite` browser profile scanner so MotlySCL never reads browser cookie databases.
  - Cleaned unused Cargo dependencies (`rustls-pki-types`, `tokio/process`, `getrandom 0.2`), migrated Linux Secret Service to `keyring-core` + `zbus-secret-service-keyring-store` (eliminating duplicate `zbus 3` stack), unified `tray-icon 0.28` across all three OSes, and bumped `windows-sys 0.61`, `souvlaki 0.9.3`, and `rustls 0.23.48`.
- **Community Standards:** Added `CODE_OF_CONDUCT.md`, `.github/CODEOWNERS`, `.github/ISSUE_TEMPLATE/config.yml`, and this `CHANGELOG.md`.

## [v1.8.3] — 2026-12-10

Full bilingual notes & checksums: [`docs/releases/v1.8.3.md`](docs/releases/v1.8.3.md) · [GitHub Release](https://github.com/motly-suana/MotlySCL/releases/tag/v1.8.3)

- Windows per-user Inno Setup installer (`MotlySCL-Setup-x64.exe`, no Admin/UAC required) alongside portable `motly-scl.exe`.
- Native Linux `.deb` and `.rpm` packages (`GLIBC <= 2.31`) alongside `AppImage`, plus Scoop & Winget manifest templates.
- Local **Motly Wrapped** (`1080×1350` PNG recap card), Playback Progress Resume enabled by default (16 performance toggles), full album/playlist track hydration beyond SoundCloud's 5-track inline preview, lower open-window RAM spikes, zero third-party OAuth fallback hosts, and built-in `--verify-sha256` CLI verification.

## [v1.8.2] — 2026-12-08

Full bilingual notes & checksums: [`docs/releases/v1.8.2.md`](docs/releases/v1.8.2.md) · [GitHub Release](https://github.com/motly-suana/MotlySCL/releases/tag/v1.8.2)

- Opt-in YouTube-style **Playback Progress & Exact Resume** (`playback_progress.json`, bounded ~4.8 KB RAM), on-demand **Following Feed** (uploads + reposts), 6 native UI languages (`EN`, `VI`, `DE`, `RU`, `ES`, `zh-CN`) with Arabic RTL text rendering, and OAuth 401 credential cleanup fixes.

## [v1.8.1] — 2026-12-07

[GitHub Release](https://github.com/motly-suana/MotlySCL/releases/tag/v1.8.1)

- Major pure-Rust memory optimization (read-only OS font `mmap`, disabled `egui` default fonts, minimal OpenGL framebuffer config, CJK font deduplication), YouTube & YouTube Music public playlist importer, leaner streaming disk cache, macOS App Nap playback assertion, persistent listening history & local library cache, Linux `ChaCha20-Poly1305` fallback keystore, and audio/Cast/Discord concurrency hardening.

## [v1.8.0] — 2026-12-06

[GitHub Release](https://github.com/motly-suana/MotlySCL/releases/tag/v1.8.0)

- Prebuilt **macOS 11+ Universal** (`arm64` + `x86_64`) `.dmg` and `.zip` builds, **Discord Rich Presence** over local IPC, 14 modular performance toggles, PipeWire idle poll suppression, and expanded AppImage runtime bundling.

## [v1.7.0 – v1.7.10] — 2026-12-04 to 2026-12-06

[GitHub Releases](https://github.com/motly-suana/MotlySCL/releases)

- Windows DPAPI & Linux Secret Service credential encryption (`v1.7.0`), Linux x86_64 `AppImage` port (`v1.7.5`), AutoMix / Crossfade / Loudness Normalization / one-shot update check (`v1.7.7`), Google Cast & DLNA/UPnP LAN Wi-Fi speaker streaming, and single-instance IPC lock hardening (`v1.7.10`).

## [v1.0.0 – v1.6.0] — 2026-12-02 to 2026-12-03

[GitHub Releases](https://github.com/motly-suana/MotlySCL/releases)

- Initial pure-Rust SoundCloud desktop client (`winit` + `glutin` + `egui_glow` + `rodio` + `rustls`), Liquid Glass multi-theme UI, 10-band EQ, WSOLA tempo/pitch DSP, zero-spin native runner, 1-click browser OAuth (`motlysuana.org`), and HLS AES-128 streaming playback.
