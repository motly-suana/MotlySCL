<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Un cliente de escritorio ligero para SoundCloud en Windows, Linux y macOS — escrito en Rust.**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · **Español** · [简体中文](README.zh-CN.md)

[Sitio web](https://motlysuana.org) · [Descargar](https://github.com/motly-suana/MotlySCL/releases/latest) · [Privacidad](../../PRIVACY.md) · [Seguridad](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="Última versión v1.8.2" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/Licencia-GPL--3.0-5B62E8?style=for-the-badge" alt="Licencia GPL-3.0" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="Interfaz de escritorio de MotlySCL" width="100%" />
</p>

MotlySCL es un reproductor nativo de SoundCloud construido en Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). No usa Electron, Chromium ni WebView — solo un único ejecutable de ~10 MB que no estorba mientras trabajas o juegas.

---

## Benchmarks y consumo de recursos

| | **MotlySCL (`v1.8.2`)** | SoundCloud Web (Pestaña) | Wrappers Electron / WebView2 |
| :--- | :--- | :--- | :--- |
| **Memoria (Minimizado en bandeja)** | **2,0–8 MB** (`0%` CPU) | El navegador sigue residente | Chromium / WebView2 sigue residente |
| **Memoria (Abierto / Reproduciendo)** | **< 90 MB** (típico `35–85 MB`) | Pestaña + JS VM + pila multimedia | Renderizador embebido + proceso de audio |
| **Tamaño de descarga** | **10,93 MiB** (`.exe`) · **9,18 MiB** (AppImage) · **11,62 MiB** (`.dmg`) | Requiere navegador | Instalador completo del runtime |
| **Ejecuta un navegador dentro** | **No** (Rust nativo + OpenGL) | Sí | Sí |

| Estado | Captura del Administrador de tareas de Windows |
| :--- | :--- |
| **Minimizado en la bandeja del sistema** (`5,2 MB` · `0%` CPU) | <img src="../ram-tray.png" alt="Consumo de RAM de MotlySCL en bandeja: 5,2 MB, 0% CPU" width="686" /> |
| **Reproducción activa** (`35,2 MB` · `0%` CPU) | <img src="../ram-playing.png" alt="Consumo de RAM de MotlySCL reproduciendo: 35,2 MB, 0% CPU" width="685" /> |

<sub>Medido en Windows 11 Pro (capturas `v1.6.0`). Las versiones oficiales `v1.8.2` incluyen Windows MSVC `motly-scl.exe`, Linux `MotlySCL-x86_64.AppImage` y macOS 11+ Universal `.dmg` / `.zip` — consulta [Última versión (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) y [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.2/SHA256SUMS.txt) (análisis previos `v1.8.0` en VirusTotal: [Windows `.exe`](https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3) · [Linux AppImage](https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1) · [macOS `.dmg`](https://www.virustotal.com/gui/file/566ad6e38dd6b3ab6c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1)).</sub>

---

## Qué incluye

- **Reproducción y audio:** Transmite MP3, Ogg Opus, AAC y HLS directamente desde SoundCloud. Compatible con Go+ HQ sin DRM (`256kbps` / `160kbps AAC`) si tu cuenta tiene Go+; las pistas con DRM (Widevine/PlayReady) reproducen el avance oficial de 30s con la insignia `PREVIEW 30S`.
- **Controles de audio:** Ecualizador de 10 bandas con presets propios, velocidad (`0,5x–2,0x`) y tono (`-12` a `+12` semitonos), crossfade y AutoMix, normalización de volumen, bucle A–B, temporizador de apagado, cambio de dispositivo de salida y caché en disco configurable (`50 MB–5 GB`).
- **Descubrir, biblioteca y letras:** Busca pistas y artistas, abre perfiles de artistas, explora listas Discover y radio de pistas relacionadas, pega URLs de SoundCloud directamente (`Ctrl+V`), lee letras sincronizadas con `LRCLib`, guarda las últimas 50 pistas reproducidas localmente (también en modo invitado) e importa playlists públicas de YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso o CSV.
- **Casting y Discord:** Envía audio a altavoces locales Google Cast o DLNA/UPnP desde la barra del reproductor y muestra opcionalmente lo que escuchas en Discord Rich Presence.
- **Interfaz y modo de baja RAM:** 6 temas integrados (Liquid Glass, OLED Pitch Black, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 idiomas (English, Tiếng Việt, Deutsch, Русский, Español, 简体中文 — cero RAM heap para idiomas inactivos), soporte de texto árabe/CJK, minirreproductor flotante (`Ctrl+M`) y **Modo Ultra-Lite** con 15 interruptores individuales más reanudación exacta opcional estilo YouTube (Opt-in, ~4,8 KB RAM) en **Ajustes → Rendimiento**.
- **Integración nativa con el SO:** Bandeja del sistema / barra de menú de macOS con reproducción en segundo plano, teclas multimedia (Windows SMTC, Linux MPRIS, macOS Now Playing), enfoque de instancia única y comprobación opcional única de actualizaciones (solo petición `HEAD`, nunca descarga archivos automáticamente).

---

## Capturas de pantalla

<p align="center">
  <img src="../showcase-features.png" alt="Vistas de MotlySCL: Biblioteca, Descubrir, Importador de playlists, Letras sincronizadas, Perfil de artista, Ecualizador" width="100%" />
</p>

<details>
<summary>Capturas a resolución completa (10 vistas)</summary>

- **Me gusta y barra de onda:** [docs/preview-library.png](../preview-library.png)
- **Listas Discover y playlists recomendadas:** [docs/preview-discover.png](../preview-discover.png)
- **Playlists e importador:** [docs/preview-import.png](../preview-import.png)
- **Reproduciendo y cola:** [docs/preview-nowplaying.png](../preview-nowplaying.png)
- **Letras sincronizadas (`LRCLib`):** [docs/preview-lyrics.png](../preview-lyrics.png)
- **Controles rápidos de audio:** [docs/preview-overlays.png](../preview-overlays.png)
- **Cola e historial reciente:** [docs/preview-queue.png](../preview-queue.png)
- **Perfil de artista:** [docs/preview-profile.png](../preview-profile.png)
- **Ecualizador de 10 bandas:** [docs/preview-equalizer.png](../preview-equalizer.png)
- **Rendimiento e interruptores Ultra-Lite:** [docs/preview-performance.png](../preview-performance.png)

</details>

---

## Instalación e inicio rápido

Descarga el binario para tu sistema operativo desde [Releases (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) (Windows `.exe`, Linux `x86_64.AppImage`, macOS Universal `.dmg` / `.zip`) o instala por CLI (descarga desde GitHub Releases y verifica `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Puedes buscar y reproducir pistas públicas de SoundCloud al instante sin cuenta.

### Iniciar sesión

Abre **Ajustes → Cuenta** (o haz clic en **Iniciar sesión con SoundCloud**):

1. **Autorización en navegador (Recomendado):** OAuth en 1 clic mediante [`motlysuana.org`](https://motlysuana.org) (servidor Go abierto en [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)).
2. **Importación de cookies de Firefox / Zen / LibreWolf:** Lee directamente tu cookie `oauth_token` activa sin bloquear el navegador.
3. **Token manual (`F12`):** Pega `oauth_token` (o una cabecera Cookie / comando cURL) de [soundcloud.com](https://soundcloud.com) para hablar directamente con SoundCloud sin servidor intermedio.

Rutas de configuración:
- **Windows:** `%APPDATA%\MotlySCL\MotlySCL\config\config.json`
- **Linux:** `~/.config/MotlySCL/config.json` *(en Wayland usa XWayland por defecto para redimensionar; define `MOTLY_FORCE_WAYLAND=1` para forzar Wayland nativo)*
- **macOS:** `~/Library/Application Support/org.motlysuana.MotlySCL/config.json`
- **Modo portátil:** Crea un archivo `config.json` vacío junto al binario.

---

## Privacidad y seguridad

Detalles completos: [Política de privacidad](../../PRIVACY.md) · [Términos de uso](../../TERMS.md) · [Política de seguridad](../../SECURITY.md)

- **Sin telemetría ni rastreo:** Cero analíticas, cero envíos de fallos, cero actualizadores en segundo plano.
- **Pasarela OAuth de código abierto:** OAuth de SoundCloud requiere un `client_secret` en servidor, gestionado por [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (Go stdlib puro, GPL-3.0). Los flujos de audio redirigen (`302`) directo al CDN de SoundCloud y nunca pasan por `motlysuana.org`. Cerrar sesión borra tu sesión del servidor al instante, o puedes autoalojar la pasarela.
- **Modo directo:** Al importar cookies de Firefox o pegar el token manualmente, la app solo se comunica con SoundCloud y nunca contacta `motlysuana.org`.
- **Credenciales locales cifradas:** Los tokens guardados nunca quedan en texto plano — se cifran con Windows DPAPI en Windows, Secret Service (con respaldo `ChaCha20-Poly1305`) en Linux y `ChaCha20-Poly1305` en macOS.
- **Llamadas opcionales aisladas:** Letras (`lrclib.net`), importación de playlists (sitios permitidos), Discord RPC (solo IPC local) y LAN Cast/DLNA nunca reciben tus credenciales de SoundCloud.

---

## Atajos de teclado

| Atajo | Acción |
| :--- | :--- |
| `Space` | Reproducir / Pausar |
| `Izquierda` / `Derecha` o `J` / `L` | Saltar `-5s` / `+5s` |
| `Ctrl + Derecha` / `Ctrl + Izquierda` | Pista siguiente / anterior |
| `M` | Silenciar / Activar sonido |
| `Rueda sobre el volumen` | Volumen `±5%` |
| `Ctrl + V` | Abrir URL de SoundCloud |
| `Clic derecho en pista` | Reproducir siguiente, Subir/Bajar, Copiar enlace, Ver artista, Me gusta |
| `Ctrl + M` *(macOS: `⇧⌘M`)* | Mostrar / ocultar minirreproductor flotante |
| `Ctrl + F` | Enfocar búsqueda |
| `Ctrl + +` / `-` / `0` | Zoom de la interfaz |
| `?` o `Ctrl + /` | Ventana de atajos |
| `Esc` | Cerrar panel / Reproduciendo / Minirreproductor |
| Teclas multimedia | Play, Pause, Siguiente, Anterior, Buscar (funciona en bandeja) |

*(En macOS, los atajos con `Ctrl` usan `⌘`.)*

---

## Hoja de ruta (Roadmap)

- [x] **v1.7:** Windows DPAPI y Linux Secret Service, Linux AppImage nativo (`MPRIS`, bandeja), listas Discover, Radio, letras sincronizadas, importador de playlists, 6 temas, Minirreproductor flotante, comprobador de actualizaciones.
- [x] **v1.8:** macOS Universal `.dmg`/`.zip` nativo (Apple Silicon + Intel), Discord Rich Presence, altavoces Google Cast y DLNA, 15 controles de rendimiento + reanudación opcional, Feed de Seguidos (uploads + reposts), importación de playlists de YouTube, historial local y caché de biblioteca, fuentes del sistema con `mmap`, 6 idiomas con arquitectura de 0 heap RAM.
- [ ] **Próximamente:** Paquetes Linux `.deb` / `.rpm`, atajos globales personalizables, reordenamiento arrastrando y playlists fijadas, visualizador de audio GPU opcional, paletas `theme.conf` y más idiomas.

---

## Compilar desde código fuente

Usa dependencias en Rust puro (`rustls`, sin OpenSSL) y un `desktop/Cargo.lock` fijado.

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

**Compilación cruzada de Windows `.exe` desde Linux:**
```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu
cd desktop
cargo build --release --locked --target x86_64-pc-windows-gnu
```

**macOS (Universal `.app` / `.dmg`):**
```bash
# Requiere toolchain de Rust + Xcode Command Line Tools
./scripts/build-macos.sh --universal --dmg
```

---

## Colaboradores

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Creador y mantenedor
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Port a Linux AppImage, MPRIS D-Bus, bandeja, Secret Service, presets de EQ personalizados y mejoras de estabilidad ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Discover y Radio, 6 temas, DSP de velocidad/tono, letras LRCLib, minirreproductor flotante e importador de playlists ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — Port a macOS Universal `.app`, barra de menú, teclas multimedia, reproducción en segundo plano y almacén de claves local ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Enrutamiento de audio PipeWire en Fedora, recuperación de audio con Chrome y reportes de instancia única ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Conformación de texto árabe, diseño RTL/bidi y subconjunto compacto de `Noto Sans Arabic` ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Aviso legal y licencia

MotlySCL (y [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) es un proyecto independiente y no oficial de código abierto, sin afiliación ni respaldo de SoundCloud Global Limited & Co. KG. Los usuarios son responsables de cumplir los Términos de uso de SoundCloud.

Publicado bajo **[GPL-3.0](../../LICENSE)**. La base de la API de SoundCloud se adaptó de [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod). Las atribuciones completas de terceros están en [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
