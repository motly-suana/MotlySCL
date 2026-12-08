<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Un cliente de escritorio ligero para SoundCloud en Windows, Linux y macOS — escrito en Rust.**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · **Español** · [简体中文](README.zh-CN.md)

[Web](https://motlysuana.org) · [Descargar](https://github.com/motly-suana/MotlySCL/releases/latest) · [Privacidad](../../PRIVACY.md) · [Seguridad](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Web" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="Última versión v1.8.1" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/Licencia-GPL--3.0-5B62E8?style=for-the-badge" alt="Licencia GPL-3.0" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="Interfaz de MotlySCL" width="100%" />
</p>

MotlySCL es un reproductor nativo de SoundCloud escrito en Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). Sin Electron, Chromium ni WebView — solo un ejecutable de ~10 MB que apenas consume recursos mientras trabajas o juegas.

---

## Consumo de recursos

| | **MotlySCL (`v1.8.1`)** | SoundCloud Web (Pestaña) | Apps Electron / WebView2 |
| :--- | :--- | :--- | :--- |
| **RAM (En bandeja del sistema)** | **2.0–8 MB** (`0%` CPU) | El navegador sigue en memoria | Chromium / WebView2 en memoria |
| **RAM (Ventana abierta / Reproduciendo)** | **< 90 MB** (habitual `35–85 MB`) | Pestaña + motor JS + audio | Render embebido + audio |
| **Tamaño de descarga** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | Requiere navegador | Instalador completo con runtime |
| **Incluye navegador interno** | **No** (Rust + OpenGL) | Sí | Sí |

| Estado | Administrador de tareas de Windows |
| :--- | :--- |
| **Minimizado en la bandeja** (`5.2 MB` · `0%` CPU) | <img src="../ram-tray.png" alt="MotlySCL en bandeja: 5.2 MB RAM, 0% CPU" width="686" /> |
| **Reproduciendo música** (`35.2 MB` · `0%` CPU) | <img src="../ram-playing.png" alt="MotlySCL reproduciendo: 35.2 MB RAM, 0% CPU" width="685" /> |

<sub>Medido en Windows 11 Pro (`v1.6.0`). Las versiones oficiales `v1.8.1` incluyen Windows MSVC, Linux `x86_64.AppImage` y macOS 11+ Universal `.dmg` / `.zip` — consulta [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) y [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt).</sub>

---

## Qué incluye

- **Reproducción y audio:** Reproduce MP3, Ogg Opus, AAC y HLS directamente desde SoundCloud. Compatible con Go+ HQ sin DRM (`256kbps` / `160kbps AAC`); las pistas con DRM Widevine/PlayReady reproducen la vista previa oficial de 30s con insignia `PREVIEW 30S`.
- **Controles de audio:** Ecualizador de 10 bandas con presets propios, velocidad (`0.5x–2.0x`) y tono (`-12` a `+12` semitonos), Crossfade y AutoMix, normalización de volumen, bucle A–B, temporizador de apagado, cambio de salida de audio en vivo y caché en disco configurable (`50 MB–5 GB`).
- **Descubrimiento, biblioteca y letras:** Búsqueda de pistas y artistas, perfiles de creadores, listas de Explorar y radio de pistas similares, pegar enlaces de SoundCloud (`Ctrl+V`), letras sincronizadas desde `LRCLib`, historial local (últimas 50 pistas, también sin cuenta) e importación de playlists desde YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso o CSV.
- **Altavoces y Discord:** Envía audio a altavoces Google Cast / DLNA en tu red local y muestra lo que escuchas con Discord Rich Presence.
- **Temas y modo Ultra-Lite:** 6 temas (Liquid Glass, OLED Negro puro, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 idiomas (`EN`, `VI`, `DE`, `RU`, `ES`, `简体中文`), minireproductor flotante (`Ctrl+M`) y **modo Ultra-Lite** con 14 interruptores individuales.
- **Integración nativa:** Bandeja del sistema / barra de menús de macOS con reproducción en segundo plano, teclas multimedia (Windows SMTC, Linux MPRIS, macOS Now Playing) y comprobación opcional de actualizaciones (una única petición `HEAD`, sin descargas automáticas).

---

## Capturas

<p align="center">
  <img src="../showcase-features.png" alt="Capturas de MotlySCL" width="100%" />
</p>

---

## Instalación rápida

Descarga el binario para tu sistema desde [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) o instala por terminal (descarga desde GitHub Releases y verifica `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Puedes buscar y escuchar pistas públicas sin iniciar sesión. Para conectar tu cuenta, abre **Ajustes → Cuenta** (OAuth en 1 clic vía [`motlysuana.org`](https://motlysuana.org), importación de cookie de Firefox/Zen o token manual `oauth_token`).

---

## Privacidad, licencia y colaboradores

- **Sin telemetría:** Sin rastreadores, sin envío de fallos, sin actualizaciones silenciosas. Los tokens se cifran localmente (Windows DPAPI, Linux Secret Service / `ChaCha20-Poly1305`, macOS `ChaCha20-Poly1305`). Más detalles en [PRIVACY.md](../../PRIVACY.md) y [SECURITY.md](../../SECURITY.md).
- **Licencia:** Bajo **[GPL-3.0](../../LICENSE)**. Proyecto independiente de código abierto, no afiliado a SoundCloud.
- **Colaboradores:** Consulta la lista completa en el [README principal](../../README.md#contributors).
