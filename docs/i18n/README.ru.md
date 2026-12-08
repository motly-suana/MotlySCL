<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Лёгкий настольный клиент SoundCloud для Windows, Linux и macOS — написан на Rust.**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · [Deutsch](README.de.md) · **Русский** · [Español](README.es.md) · [简体中文](README.zh-CN.md)

[Сайт](https://motlysuana.org) · [Скачать](https://github.com/motly-suana/MotlySCL/releases/latest) · [Конфиденциальность](../../PRIVACY.md) · [Безопасность](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Сайт" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="Последняя версия v1.8.1" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/%D0%9B%D0%B8%D1%86%D0%B5%D0%BD%D0%B7%D0%B8%D1%8F-GPL--3.0-5B62E8?style=for-the-badge" alt="Лицензия GPL-3.0" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="Интерфейс MotlySCL" width="100%" />
</p>

MotlySCL — нативный плеер SoundCloud на Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). Без Electron, Chromium и WebView — всего один компактный файл ~10 МБ, который почти не тратит память во время работы или игр.

---

## Потребление ресурсов

| | **MotlySCL (`v1.8.1`)** | SoundCloud Web (вкладка) | Приложения Electron / WebView2 |
| :--- | :--- | :--- | :--- |
| **ОЗУ (свёрнут в трей)** | **2.0–8 МБ** (`0%` CPU) | Браузер остаётся в памяти | Chromium / WebView2 в памяти |
| **ОЗУ (открытое окно / плеер)** | **< 90 МБ** (обычно `35–85 МБ`) | Вкладка + JS VM + медиа | Встроенный рендер + аудио |
| **Размер загрузки** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | Нужен браузер | Тяжёлый установщик с runtime |
| **Встроенный браузер** | **Нет** (Rust + OpenGL) | Да | Да |

| Состояние | Диспетчер задач Windows |
| :--- | :--- |
| **Свёрнут в системный трей** (`5.2 МБ` · `0%` CPU) | <img src="../ram-tray.png" alt="MotlySCL в трее: 5.2 МБ ОЗУ, 0% CPU" width="686" /> |
| **Воспроизведение трека** (`35.2 МБ` · `0%` CPU) | <img src="../ram-playing.png" alt="MotlySCL при воспроизведении: 35.2 МБ ОЗУ, 0% CPU" width="685" /> |

<sub>Замеры на Windows 11 Pro (`v1.6.0`). Официальные сборки `v1.8.1` доступны для Windows MSVC, Linux `x86_64.AppImage` и macOS 11+ Universal `.dmg` / `.zip` — см. [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) и [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt).</sub>

---

## Возможности

- **Воспроизведение и звук:** Стриминг MP3, Ogg Opus, AAC и HLS напрямую с SoundCloud. Поддержка Go+ HQ (`256kbps` / `160kbps AAC`) без DRM; треки с Widevine/PlayReady DRM проигрывают официальное 30с превью с меткой `PREVIEW 30S`.
- **Управление звуком:** 10-полосный эквалайзер со своими пресетами, скорость (`0.5x–2.0x`) и тон (`-12`…`+12` полутонов), кроссфейд и AutoMix, нормализация громкости, повтор A–B, таймер сна, выбор аудиовыхода на лету и дисковый кэш (`50 МБ–5 ГБ`).
- **Обзор, библиотека и тексты:** Поиск треков и артистов, профили исполнителей, чарты «Обзор» и радио похожих треков, вставка ссылок SoundCloud (`Ctrl+V`), синхронные тексты `LRCLib`, локальная история (50 последних треков, работает и без входа) и импорт плейлистов из YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso или CSV.
- **Колонки и Discord:** Трансляция на Wi-Fi колонки Google Cast / DLNA и опциональный Discord Rich Presence.
- **Темы и Ultra-Lite:** 6 тем (Liquid Glass, OLED Чёрный, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 языков (`EN`, `VI`, `DE`, `RU`, `ES`, `简体中文`), мини-плеер (`Ctrl+M`) и **режим Ultra-Lite** с 14 отдельными переключателями.
- **Интеграция с ОС:** Системный трей / строка меню macOS с фоновым воспроизведением, медиа-клавиши (Windows SMTC, Linux MPRIS, macOS Now Playing) и опциональная разовая проверка обновлений (один `HEAD`-запрос без автозагрузки).

---

## Скриншоты

<p align="center">
  <img src="../showcase-features.png" alt="Скриншоты MotlySCL" width="100%" />
</p>

---

## Установка и быстрый старт

Скачайте сборку для вашей ОС на странице [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) или установите одной командой (скачивает с GitHub Releases и проверяет `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Публичные треки можно искать и слушать сразу без входа. Для авторизации откройте **Настройки → Аккаунт** (вход в 1 клик через [`motlysuana.org`](https://motlysuana.org), импорт cookie Firefox/Zen или ручной ввод `oauth_token`).

---

## Конфиденциальность, лицензия и авторы

- **Без телеметрии:** Нет аналитики, скрытых отчётов и фоновых автообновлений. Токены шифруются локально (Windows DPAPI, Linux Secret Service / `ChaCha20-Poly1305`, macOS `ChaCha20-Poly1305`). Подробнее в [PRIVACY.md](../../PRIVACY.md) и [SECURITY.md](../../SECURITY.md).
- **Лицензия:** **[GPL-3.0](../../LICENSE)**. Независимый проект с открытым исходным кодом, не аффилированный с SoundCloud.
- **Участники:** Полный список см. в [основном README](../../README.md#contributors).
