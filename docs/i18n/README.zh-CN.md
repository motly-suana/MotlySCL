<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**使用 Rust 编写的轻量级 SoundCloud 桌面客户端，支持 Windows、Linux 和 macOS。**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [Español](README.es.md) · **简体中文**

[官网](https://motlysuana.org) · [下载](https://github.com/motly-suana/MotlySCL/releases/latest) · [隐私政策](../../PRIVACY.md) · [安全说明](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="官网" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="最新版本 v1.8.1" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/%E8%AE%B8%E5%8F%AF%E8%AF%81-GPL--3.0-5B62E8?style=for-the-badge" alt="GPL-3.0 许可证" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="MotlySCL 桌面界面" width="100%" />
</p>

MotlySCL 是一款基于原生 Rust（`winit`、`glutin`、`egui`、`rodio`、`symphonia`、`rustls`）构建的 SoundCloud 播放器。不内置 Electron、Chromium 或 WebView —— 只有一个约 10 MB 的程序文件，工作或游戏时在后台静默运行，几乎不占资源。

---

## 内存与体积对比

| | **MotlySCL (`v1.8.1`)** | SoundCloud 网页版 | Electron / WebView2 封装 |
| :--- | :--- | :--- | :--- |
| **内存（最小化到托盘）** | **2.0–8 MB**（`0%` CPU） | 浏览器常驻内存 | Chromium / WebView2 常驻内存 |
| **内存（打开窗口 / 播放中）** | **< 90 MB**（通常 `35–85 MB`） | 标签页 + JS 引擎 + 媒体栈 | 内嵌渲染进程 + 音频进程 |
| **安装包体积** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | 需安装浏览器 | 完整运行时安装包 |
| **内置浏览器内核** | **无**（Rust + OpenGL） | 有 | 有 |

| 状态 | Windows 任务管理器实测 |
| :--- | :--- |
| **最小化到系统托盘**（实测 `5.2 MB` · `0%` CPU） | <img src="../ram-tray.png" alt="MotlySCL 托盘内存占用：5.2 MB，0% CPU" width="686" /> |
| **播放音乐中**（实测 `35.2 MB` · `0%` CPU） | <img src="../ram-playing.png" alt="MotlySCL 播放中内存占用：35.2 MB，0% CPU" width="685" /> |

<sub>实测于 Windows 11 Pro（`v1.6.0` 截图）。`v1.8.1` 官方提供 Windows MSVC、Linux `x86_64.AppImage` 与 macOS 11+ Universal `.dmg` / `.zip` — 详见 [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) 与 [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt)。</sub>

---

## 主要功能

- **播放与音质：** 直接播放 SoundCloud 的 MP3、Ogg Opus、AAC 与 HLS 流。支持无 DRM 的 Go+ 高码率（`256kbps` / `160kbps AAC`）；受 Widevine/PlayReady DRM 加密的曲目会自动播放官方 30 秒试听并显示 `PREVIEW 30S` 标记。
- **音频控制：** 10 段均衡器与自定义预设、变速（`0.5x–2.0x`）与变调（`-12` 至 `+12` 半音）、淡入淡出与 AutoMix、音量均衡、A–B 循环、睡眠定时、实时切换音频设备与可调磁盘缓存（`50 MB–5 GB`）。
- **发现、曲库与歌词：** 搜索曲目与艺人、查看艺人主页、热门发现榜单与相似电台、直接粘贴 SoundCloud 链接（`Ctrl+V`）、`LRCLib` 同步歌词、本地保留最近 50 首播放历史（游客模式也可用），并支持导入 YouTube、YouTube Music、Spotify、Apple Music、Deezer、Tidal、Amazon、Resso 或 CSV 歌单。
- **无线音箱与 Discord：** 支持向局域网 Google Cast / DLNA 音箱投屏播放，以及可选的 Discord Rich Presence 状态展示。
- **外观与极简模式：** 6 套内置主题（液态玻璃、OLED 纯黑、午夜深蓝、Nord、Rosé Pine、极简扁平）、6 种界面语言（`EN`、`VI`、`DE`、`RU`、`ES`、`简体中文` — 通过只读系统字体 `mmap` 按需映射，切换语言立即释放旧字体缓存）、悬浮迷你播放器（`Ctrl+M`）以及 **极简模式**（14 个独立性能开关）。
- **系统集成：** 系统托盘 / macOS 菜单栏后台播放、硬件媒体键（Windows SMTC、Linux MPRIS、macOS Now Playing），以及可选的一次性更新检查（仅发送单次 `HEAD` 请求，不自动下载）。

---

## 界面预览

<p align="center">
  <img src="../showcase-features.png" alt="MotlySCL 界面预览" width="100%" />
</p>

---

## 安装与快速开始

在 [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) 下载对应系统的安装包，或使用命令行一键安装（直接从 GitHub Releases 下载并校验 `SHA256SUMS.txt`）：

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

无需登录即可直接搜索和播放公开曲目。如需同步喜欢与歌单，请打开 **设置 → 账号**（通过 [`motlysuana.org`](https://motlysuana.org) 浏览器一键授权、导入 Firefox/Zen Cookie 或手动填入 `oauth_token`）。

---

## 隐私、许可证与贡献者

- **零遥测：** 无统计追踪、无后台崩溃上传、无静默自动更新。本地凭据采用系统级加密（Windows DPAPI、Linux Secret Service / `ChaCha20-Poly1305`、macOS `ChaCha20-Poly1305`），详情见 [PRIVACY.md](../../PRIVACY.md) 与 [SECURITY.md](../../SECURITY.md)。
- **开源协议：** 基于 **[GPL-3.0](../../LICENSE)** 发布。独立非官方开源项目，与 SoundCloud 无隶属关系。
- **贡献者：** 完整名单请见 [英文主 README](../../README.md#contributors)。
