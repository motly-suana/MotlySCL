<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Лёгкий десктопный клиент SoundCloud для Windows, Linux и macOS — написан на Rust.**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · [Deutsch](README.de.md) · **Русский** · [Español](README.es.md) · [简体中文](README.zh-CN.md)

[Сайт](https://motlysuana.org) · [Скачать](https://github.com/motly-suana/MotlySCL/releases/latest) · [Конфиденциальность](../../PRIVACY.md) · [Безопасность](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="Последний релиз v1.8.2" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-5B62E8?style=for-the-badge" alt="Лицензия GPL-3.0" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="Интерфейс MotlySCL" width="100%" />
</p>

MotlySCL — нативный плеер SoundCloud на Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). Внутри нет Electron, Chromium или WebView — только один исполняемый файл размером ~10 МБ, который не мешает во время работы или игр.

---

## Бенчмарки и потребление памяти

| | **MotlySCL (`v1.8.2`)** | SoundCloud Web (вкладка браузера) | Обёртки Electron / WebView2 |
| :--- | :--- | :--- | :--- |
| **Память (Свёрнут в трей)** | **2.0–8 MB** (`0%` CPU) | Браузер остаётся в памяти | Chromium / WebView2 остаётся в памяти |
| **Память (Открыт / Воспроизведение)** | **< 90 MB** (обычно `35–85 MB`) | Вкладка + JS VM + медиастек | Встроенный рендерер + аудиопроцесс |
| **Размер загрузки** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | Требуется браузер | Полный установщик среды |
| **Встроенный браузер** | **Нет** (Нативный Rust + OpenGL) | Да | Да |

| Состояние | Снимок Диспетчера задач Windows |
| :--- | :--- |
| **Свёрнут в системный трей** (`5.2 MB` · `0%` CPU) | <img src="../ram-tray.png" alt="Потребление RAM MotlySCL в системном трее: 5.2 MB, 0% CPU" width="686" /> |
| **Активное воспроизведение** (`35.2 MB` · `0%` CPU) | <img src="../ram-playing.png" alt="Потребление RAM MotlySCL при воспроизведении: 35.2 MB, 0% CPU" width="685" /> |

<sub>Замеры выполнены на Windows 11 Pro (снимки `v1.6.0`). Официальные сборки `v1.8.2` включают Windows MSVC `motly-scl.exe`, Linux `MotlySCL-x86_64.AppImage` и macOS 11+ Universal `.dmg` / `.zip` — см. [Последний релиз (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) и [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.2/SHA256SUMS.txt) (предыдущие проверки `v1.8.0` на VirusTotal: [Windows `.exe`](https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3) · [Linux AppImage](https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1) · [macOS `.dmg`](https://www.virustotal.com/gui/file/566ad6e38dd6b3ab6c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1)).</sub>

---

## Возможности

- **Воспроизведение и звук:** Потоковое воспроизведение MP3, Ogg Opus, AAC и HLS напрямую с SoundCloud. Поддерживает Go+ HQ без DRM (`256kbps` / `160kbps AAC`) при наличии подписки Go+; треки с защитой DRM (Widevine/PlayReady) корректно воспроизводят официальный 30-секундный фрагмент с пометкой `PREVIEW 30S`.
- **Управление звуком:** 10-полосный эквалайзер с пользовательскими пресетами, регулировка скорости (`0.5x–2.0x`) и тональности (`-12` до `+12` полутонов), кроссфейд и AutoMix, нормализация громкости, повтор фрагмента A–B, таймер сна, переключение аудиовыхода и настраиваемый дисковый кэш (`50 MB–5 GB`).
- **Обзор, медиатека и тексты:** Поиск треков и исполнителей, профили артистов, чарты Discover и радио похожих треков, вставка ссылок SoundCloud напрямую (`Ctrl+V`), синхронные тексты через `LRCLib`, локальная история последних 50 треков (работает и без входа) и импорт публичных плейлистов из YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso или CSV.
- **Трансляция и Discord:** Вывод на локальные колонки Google Cast и DLNA/UPnP прямо с панели плеера, а также опциональный статус прослушивания в Discord Rich Presence.
- **Интерфейс и режим малого расхода RAM:** 6 встроенных тем (Liquid Glass, OLED Pitch Black, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 языков интерфейса (English, Tiếng Việt, Deutsch, Русский, Español, 简体中文 — нулевой расход heap RAM для неиспользуемых языков), поддержка арабского/CJK текста, плавающий мини-плеер (`Ctrl+M`) и режим **Ultra-Lite** с 15 независимыми переключателями плюс опциональным запоминанием позиции прослушивания (Opt-in, ~4.8 КБ ОЗУ) в **Настройки → Производительность**.
- **Интеграция с ОС:** Системный трей / строка меню macOS с фоновым воспроизведением, аппаратные медиа-клавиши (Windows SMTC, Linux MPRIS, macOS Now Playing), фокус единственного окна и опциональная разовая проверка обновлений (только `HEAD`-запрос, без автозагрузки).

---

## Скриншоты

<p align="center">
  <img src="../showcase-features.png" alt="Экраны MotlySCL: Библиотека, Обзор, Импорт плейлистов, Синхронные тексты, Профиль артиста, Эквалайзер" width="100%" />
</p>

<details>
<summary>Скриншоты в полном разрешении (10 экранов)</summary>

- **Понравившиеся треки и волновая шкала:** [docs/preview-library.png](../preview-library.png)
- **Чарты Discover и рекомендуемые плейлисты:** [docs/preview-discover.png](../preview-discover.png)
- **Плейлисты и импорт плейлистов:** [docs/preview-import.png](../preview-import.png)
- **Сейчас играет и очередь:** [docs/preview-nowplaying.png](../preview-nowplaying.png)
- **Синхронные тексты (`LRCLib`):** [docs/preview-lyrics.png](../preview-lyrics.png)
- **Быстрое управление звуком:** [docs/preview-overlays.png](../preview-overlays.png)
- **Очередь и недавние треки:** [docs/preview-queue.png](../preview-queue.png)
- **Профиль артиста:** [docs/preview-profile.png](../preview-profile.png)
- **10-полосный эквалайзер:** [docs/preview-equalizer.png](../preview-equalizer.png)
- **Производительность и переключатели Ultra-Lite:** [docs/preview-performance.png](../preview-performance.png)

</details>

---

## Установка и быстрый старт

Скачайте сборку для вашей ОС со страницы [Releases (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) (Windows `.exe`, Linux `x86_64.AppImage`, macOS Universal `.dmg` / `.zip`) или установите через CLI (загружает с GitHub Releases и проверяет `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Искать и слушать публичные треки SoundCloud можно сразу без входа в аккаунт.

### Вход в аккаунт

Откройте **Настройки → Аккаунт** (или нажмите **Войти через SoundCloud**):

1. **Через браузер (Рекомендуется):** OAuth в 1 клик через [`motlysuana.org`](https://motlysuana.org) (открытый Go-сервер [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)).
2. **Импорт cookie Firefox / Zen / LibreWolf:** Считывает активное cookie `oauth_token` напрямую без блокировки браузера.
3. **Вручную по токену (`F12`):** Вставьте `oauth_token` (или заголовок Cookie / cURL) с [soundcloud.com](https://soundcloud.com) для прямого подключения к SoundCloud без промежуточного сервера.

Пути конфигурации:
- **Windows:** `%APPDATA%\MotlySCL\MotlySCL\config\config.json`
- **Linux:** `~/.config/MotlySCL/config.json` *(в Wayland по умолчанию используется XWayland для корректного изменения размера окна; установите `MOTLY_FORCE_WAYLAND=1` для нативного Wayland)*
- **macOS:** `~/Library/Application Support/org.motlysuana.MotlySCL/config.json`
- **Портативный режим:** Создайте пустой файл `config.json` рядом с исполняемым файлом.

---

## Конфиденциальность и безопасность

Подробнее: [Политика конфиденциальности](../../PRIVACY.md) · [Условия использования](../../TERMS.md) · [Политика безопасности](../../SECURITY.md)

- **Никакой телеметрии и слежки:** Ноль аналитики, ноль отправки отчётов о сбоях, никакого фонового автообновления.
- **Открытый OAuth-шлюз:** OAuth SoundCloud требует серверный `client_secret`, который обрабатывает [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (чистая стандартная библиотека Go, GPL-3.0). Аудиопотоки перенаправляются (`302`) напрямую на CDN SoundCloud и никогда не проходят через `motlysuana.org`. При выходе сессия на сервере удаляется мгновенно; при желании вы можете поднять собственный экземпляр шлюза.
- **Прямой режим:** При импорте cookie Firefox или ручной вставке токена приложение общается только с SoundCloud и не обращается к `motlysuana.org`.
- **Шифрование локальных данных:** Сохранённые токены никогда не лежат в открытом виде — на Windows используется DPAPI, на Linux Secret Service (с резервным `ChaCha20-Poly1305`), на macOS — `ChaCha20-Poly1305`.
- **Изоляция опциональных сервисов:** Тексты (`lrclib.net`), импорт плейлистов (разрешённые музыкальные сайты), Discord RPC (только локальный IPC) и LAN Cast/DLNA никогда не получают ваши учётные данные SoundCloud.

---

## Горячие клавиши

| Клавиши | Действие |
| :--- | :--- |
| `Space` | Воспроизведение / Пауза |
| `Влево` / `Вправо` или `J` / `L` | Перемотка `-5с` / `+5с` |
| `Ctrl + Вправо` / `Ctrl + Влево` | Следующий / Предыдущий трек |
| `M` | Выключить / Включить звук |
| `Колёсико на громкости` | Громкость `±5%` |
| `Ctrl + V` | Открыть ссылку SoundCloud |
| `ПКМ по треку` | Играть следующим, вверх/вниз, копировать ссылку, профиль, лайк |
| `Ctrl + M` *(macOS: `⇧⌘M`)* | Показать / скрыть мини-плеер |
| `Ctrl + F` | Фокус на поиск |
| `Ctrl + +` / `-` / `0` | Масштаб интерфейса |
| `?` или `Ctrl + /` | Список горячих клавиш |
| `Esc` | Закрыть окно поверх / Сейчас играет / мини-плеер |
| Медиа-клавиши | Play, Pause, Next, Previous, Seek (работают в трее) |

*(На macOS вместо `Ctrl` используется `⌘`.)*

---

## Дорожная карта (Roadmap)

- [x] **v1.7:** Windows DPAPI и Linux Secret Service, нативный Linux AppImage (`MPRIS`, трей), чарты Discover, радио, синхронные тексты, импорт плейлистов, 6 тем, плавающий мини-плеер, проверка обновлений.
- [x] **v1.8:** Нативный macOS Universal `.dmg`/`.zip` (Apple Silicon + Intel), Discord Rich Presence, колонки Google Cast и DLNA, 15 переключателей производительности + опциональное запоминание позиции, лента подписок (Following Feed), импорт плейлистов YouTube, локальная история и кэш библиотеки, системные шрифты через `mmap`, 6 языков интерфейса без лишнего расхода RAM.
- [ ] **Далее:** Пакеты Linux `.deb` / `.rpm`, переназначаемые глобальные клавиши, перетаскивание треков и закреплённые плейлисты, опциональный GPU-визуализатор, пользовательские палитры `theme.conf` и новые языки.

---

## Сборка из исходников

Используются зависимости на чистом Rust (`rustls`, без OpenSSL) и зафиксированный `desktop/Cargo.lock`.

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

**Кросс-компиляция Windows `.exe` из Linux:**
```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu
cd desktop
cargo build --release --locked --target x86_64-pc-windows-gnu
```

**macOS (Universal `.app` / `.dmg`):**
```bash
# Требуется инструментарий Rust + Xcode Command Line Tools
./scripts/build-macos.sh --universal --dmg
```

---

## Участники

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Создатель и мейнтейнер
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Порт Linux AppImage, MPRIS D-Bus, трей, Secret Service, пользовательские пресеты EQ и исправления стабильности ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Discover и Радио, 6 тем, DSP скорости/тональности, тексты LRCLib, мини-плеер и импорт плейлистов ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — Порт macOS Universal `.app`, меню-бар, медиа-клавиши, фоновое воспроизведение и локальное хранилище ключей ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Маршрутизация аудио PipeWire на Fedora, восстановление звука после Chrome и отчёты по single-instance ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Арабское контекстное начертание, RTL/bidi-вёрстка и компактный subset `Noto Sans Arabic` ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Отказ от ответственности и лицензия

MotlySCL (и [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) — независимый неофициальный проект с открытым исходным кодом, не связанный с SoundCloud Global Limited & Co. KG и не одобренный ею. Пользователи сами несут ответственность за соблюдение Условий использования SoundCloud.

Распространяется под лицензией **[GPL-3.0](../../LICENSE)**. Базовая работа с API SoundCloud адаптирована из [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod). Полные уведомления сторонних библиотек приведены в [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md).

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
