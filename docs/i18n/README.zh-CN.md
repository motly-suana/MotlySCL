<div align="center">

<img src="../../desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**适用于 Windows、Linux 与 macOS 的轻量级 SoundCloud 桌面客户端 —— 使用纯 Rust 编写。**

[English](../../README.md) · [Tiếng Việt](../../README.vi.md) · [Deutsch](README.de.md) · [Русский](README.ru.md) · [Español](README.es.md) · **简体中文**

[官网](https://motlysuana.org) · [下载](https://github.com/motly-suana/MotlySCL/releases/latest) · [隐私政策](../../PRIVACY.md) · [安全政策](../../SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Website" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="../badge-release-en.svg" alt="最新版本 v1.8.2" /></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-5B62E8?style=for-the-badge" alt="GPL-3.0 协议" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="../showcase-hero.png" alt="MotlySCL 桌面端主界面" width="100%" />
</p>

MotlySCL 是一款基于纯原生 Rust（`winit`、`glutin`、`egui`、`rodio`、`symphonia`、`rustls`）打造的 SoundCloud 音乐播放器。无 Electron、无 Chromium、无 WebView——仅一个约 10 MB 的独立可执行文件，在你工作或游戏时安静陪伴，不占资源。

---

## 性能基准与内存占用

| | **MotlySCL (`v1.8.2`)** | SoundCloud 网页版（浏览器标签） | Electron / WebView2 套壳应用 |
| :--- | :--- | :--- | :--- |
| **内存（最小化到托盘）** | **2.0–8 MB**（`0%` CPU） | 浏览器进程常驻内存 | Chromium / WebView2 常驻内存 |
| **内存（打开窗口 / 播放中）** | **< 90 MB**（典型 `35–85 MB`） | 完整标签页 + JS 引擎 + 媒体栈 | 内置渲染器 + 音频进程 |
| **下载体积** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | 需安装浏览器 | 完整运行时安装包 |
| **是否内嵌浏览器** | **否**（原生 Rust + OpenGL） | 是 | 是 |

| 运行状态 | Windows 任务管理器实测截图 |
| :--- | :--- |
| **最小化至系统托盘**（`5.2 MB` · `0%` CPU） | <img src="../ram-tray.png" alt="MotlySCL 系统托盘内存占用：5.2 MB，0% CPU" width="686" /> |
| **正在播放音乐**（`35.2 MB` · `0%` CPU） | <img src="../ram-playing.png" alt="MotlySCL 播放时内存占用：35.2 MB，0% CPU" width="685" /> |

<sub>于 Windows 11 Pro 实测（`v1.6.0` 截图）。`v1.8.2` 官方构建包含 Windows MSVC `motly-scl.exe`、Linux `MotlySCL-x86_64.AppImage` 与 macOS 11+ Universal `.dmg` / `.zip` —— 详见 [最新发行版 (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) 与 [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.2/SHA256SUMS.txt)（`v1.8.0` VirusTotal 扫描记录：[Windows `.exe`](https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3) · [Linux AppImage](https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1) · [macOS `.dmg`](https://www.virustotal.com/gui/file/566ad6e38dd6b3ab6c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1)）。</sub>

---

## 核心功能

- **流媒体与音质：** 直接从 SoundCloud 串流 MP3、Ogg Opus、AAC 与 HLS。Go+ 账号支持非 DRM Go+ HQ（`256kbps` / `160kbps AAC`）；受 DRM 保护的 Go+ 曲目（Widevine/PlayReady）会自动平滑回退到官方 30 秒试听并显示 `PREVIEW 30S` 标识。
- **音频控制：** 10 段均衡器（支持自定义预设）、变速（`0.5x–2.0x`）与变调（`-12` 至 `+12` 半音）、交叉淡入淡出与 AutoMix、响度均衡、A–B 片段循环、定时休眠、输出设备切换及可配置磁盘缓存（`50 MB–5 GB`）。
- **发现、曲库与歌词：** 搜索单曲与艺人、查看艺人主页、浏览发现榜单与相似曲目电台、直接粘贴 SoundCloud 链接（`Ctrl+V`）、`LRCLib` 同步歌词、本地保留最近 50 首播放历史（未登录也可使用），并支持从 YouTube、YouTube Music、Spotify、Apple Music、Deezer、Tidal、Amazon、Resso 或 CSV 导入公开歌单。
- **无线投播与 Discord：** 直接从播放栏投屏至局域网 Google Cast 或 DLNA/UPnP 音箱，并可选择通过 Discord Rich Presence 展示正在聆听的曲目。
- **界面与极简低内存模式：** 内置 6 套主题（Liquid Glass、OLED 纯黑、Midnight Navy、Nord Arctic、Rosé Pine、Flat Minimal），支持 6 国界面语言（English、Tiếng Việt、Deutsch、Русский、Español、简体中文 —— 未选语言零堆内存，系统只读 `mmap` 加载中文字体并在切换/托盘时立即回收），支持阿拉伯语/中日韩字符、悬浮迷你播放器（`Ctrl+M`），并在 **设置 → 性能** 提供 **超轻模式** 与 15 个独立功能开关以及可选的精准进度续播开关（Opt-in，约 4.8 KB 内存）。
- **原生系统集成：** 系统托盘 / macOS 菜单栏常驻与后台播放、硬件媒体键支持（Windows SMTC、Linux MPRIS、macOS Now Playing）、单实例窗口唤醒以及可选的单次更新检查（仅 `HEAD` 请求，绝不自动下载）。

---

## 界面截图

<p align="center">
  <img src="../showcase-features.png" alt="MotlySCL 界面展示：曲库、发现、歌单导入、同步歌词、艺人主页、均衡器" width="100%" />
</p>

<details>
<summary>高清原图预览（10 个界面）</summary>

- **喜欢的曲目与波形进度条：** [docs/preview-library.png](../preview-library.png)
- **发现榜单与推荐歌单：** [docs/preview-discover.png](../preview-discover.png)
- **歌单列表与歌单导入器：** [docs/preview-import.png](../preview-import.png)
- **正在播放与播放队列：** [docs/preview-nowplaying.png](../preview-nowplaying.png)
- **同步歌词（`LRCLib`）：** [docs/preview-lyrics.png](../preview-lyrics.png)
- **快捷音效浮层：** [docs/preview-overlays.png](../preview-overlays.png)
- **播放队列与最近播放侧栏：** [docs/preview-queue.png](../preview-queue.png)
- **艺人主页：** [docs/preview-profile.png](../preview-profile.png)
- **10 段均衡器：** [docs/preview-equalizer.png](../preview-equalizer.png)
- **性能设置与超轻模式开关：** [docs/preview-performance.png](../preview-performance.png)

</details>

---

## 安装与快速上手

从 [Releases (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) 下载对应系统的安装包（Windows `.exe`、Linux `x86_64.AppImage`、macOS Universal `.dmg` / `.zip`），或通过命令行一键安装（自动从 GitHub Releases 下载并校验 `SHA256SUMS.txt`）：

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

无需登录账号即可立即搜索和播放公开 SoundCloud 曲目。

### 登录账号

打开 **设置 → 账号**（或点击 **使用 SoundCloud 登录**）：

1. **浏览器授权（推荐）：** 通过 [`motlysuana.org`](https://motlysuana.org)（开源 Go 服务 [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)）一键完成 SoundCloud OAuth 授权。
2. **Firefox / Zen / LibreWolf Cookie 导入：** 直接读取浏览器当前有效的 `oauth_token` Cookie，不会锁定浏览器。
3. **手动填入令牌（`F12`）：** 从 [soundcloud.com](https://soundcloud.com) 复制 `oauth_token`（或 Cookie 头 / cURL 片段），直接连接 SoundCloud，不经过任何中转服务器。

配置文件路径：
- **Windows：** `%APPDATA%\MotlySCL\MotlySCL\config\config.json`
- **Linux：** `~/.config/MotlySCL/config.json` *（在 Wayland 下默认通过 XWayland 运行以确保窗口缩放稳定；设置 `MOTLY_FORCE_WAYLAND=1` 可强制原生 Wayland）*
- **macOS：** `~/Library/Application Support/org.motlysuana.MotlySCL/config.json`
- **便携模式：** 在程序同级目录下新建空文件 `config.json` 即可。

---

## 隐私与安全

完整说明：[隐私政策](../../PRIVACY.md) · [使用条款](../../TERMS.md) · [安全政策](../../SECURITY.md)

- **零遥测、零追踪：** 无任何统计分析 SDK，无自动崩溃上报，无后台静默更新器。
- **开源 OAuth 网关：** SoundCloud OAuth 需要服务端保管 `client_secret`，由 [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)（纯 Go 标准库，GPL-3.0）处理。音频流通过 HTTP `302` 直接重定向到 SoundCloud CDN，绝不经过 `motlysuana.org`。退出登录会立即删除服务端会话，你也可以自行部署网关。
- **直连模式：** 使用 Firefox Cookie 导入或手动填入令牌时，客户端仅与 SoundCloud 通信，完全不连接 `motlysuana.org`。
- **本地凭证加密：** 绝不明文保存令牌 —— Windows 使用 DPAPI，Linux 使用 Secret Service（自动回退至 `ChaCha20-Poly1305`），macOS 使用 `ChaCha20-Poly1305`。
- **可选第三方调用严格隔离：** 同步歌词（`lrclib.net`）、歌单导入（白名单音乐网站）、Discord RPC（仅本地 IPC）与局域网 Cast/DLNA 绝不会收到你的 SoundCloud 凭证。

---

## 键盘快捷键

| 快捷键 | 功能 |
| :--- | :--- |
| `Space` | 播放 / 暂停 |
| `Left` / `Right` 或 `J` / `L` | 快退 `-5s` / 快进 `+5s` |
| `Ctrl + Right` / `Ctrl + Left` | 下一首 / 上一首 |
| `M` | 静音 / 取消静音 |
| `在音量条上滚动` | 音量 `±5%` |
| `Ctrl + V` | 直接打开 SoundCloud 链接 |
| `右键点击曲目` | 下一首播放、上移/下移、复制链接、查看艺人、喜欢 |
| `Ctrl + M` *（macOS：`⇧⌘M`）* | 切换悬浮迷你播放器 |
| `Ctrl + F` | 聚焦搜索框 |
| `Ctrl + +` / `-` / `0` | 调整界面缩放 |
| `?` 或 `Ctrl + /` | 快捷键帮助浮层 |
| `Esc` | 关闭浮层 / 正在播放 / 迷你播放器 |
| 媒体键 | 播放、暂停、上一首、下一首、进度拖动（托盘下同样可用） |

*（在 macOS 上，`Ctrl` 快捷键对应 `⌘`。）*

---

## 开发路线图（Roadmap）

- [x] **v1.7：** Windows DPAPI 与 Linux Secret Service、原生 Linux AppImage（`MPRIS`、托盘）、发现榜单、电台、同步歌词、歌单导入、6 套主题、悬浮迷你播放器、更新检查。
- [x] **v1.8：** 原生 macOS Universal `.dmg`/`.zip`（Apple Silicon + Intel）、Discord Rich Presence、Google Cast 与 DLNA 音箱、15 项性能开关与可选进度续播、关注动态（Following Feed）、YouTube 歌单导入、本地历史与曲库缓存、系统 `mmap` 字体、6 国语言零额外堆内存架构。
- [ ] **下一步：** Linux `.deb` / `.rpm` 原生安装包、可自定义全局热键、拖拽排序与置顶歌单、可选 GPU 音频可视化、自定义 `theme.conf` 配色及更多界面语言。

---

## 从源码构建

采用纯 Rust 依赖（`rustls`，无需 OpenSSL）并附带锁定的 `desktop/Cargo.lock`。

**Windows (MSVC)：**
```powershell
cd desktop
cargo test --locked
cargo build --release --locked
```

**Linux：**
```bash
sudo apt-get install -y pkg-config libasound2-dev libdbus-1-dev
cd desktop
cargo test --locked
cargo build --release --locked
```

**在 Linux 上交叉编译 Windows `.exe`：**
```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu
cd desktop
cargo build --release --locked --target x86_64-pc-windows-gnu
```

**macOS（Universal `.app` / `.dmg`）：**
```bash
# 需要 Rust 工具链 + Xcode Command Line Tools
./scripts/build-macos.sh --universal --dmg
```

---

## 贡献者

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — 作者与维护者
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Linux AppImage 移植、MPRIS D-Bus、系统托盘、Secret Service、自定义 EQ 预设与稳定性修复（[#1](https://github.com/motly-suana/MotlySCL/pull/1)）
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — 发现榜单与电台、6 套主题、变速变调 DSP、LRCLib 歌词、悬浮迷你播放器与歌单导入器（[#2](https://github.com/motly-suana/MotlySCL/pull/2)）
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — macOS Universal `.app` 移植、菜单栏托盘、媒体键、后台播放修复与本地密钥存储（[#5](https://github.com/motly-suana/MotlySCL/pull/5)、[#7](https://github.com/motly-suana/MotlySCL/pull/7)）
- **[`@ra1n08`](https://github.com/ra1n08)** — Fedora PipeWire 音频路由、Chrome 音频冲突恢复与单实例/托盘问题反馈（[#4](https://github.com/motly-suana/MotlySCL/issues/4)）
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — 阿拉伯语上下文连字、RTL 双向排版及精简 `Noto Sans Arabic` 字体子集（[#10](https://github.com/motly-suana/MotlySCL/pull/10)）

---

## 免责声明与开源协议

MotlySCL（以及 [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`）为独立的非官方开源项目，与 SoundCloud Global Limited & Co. KG 无任何隶属或授权关系。用户需自行遵守 SoundCloud 服务条款。

基于 **[GPL-3.0](../../LICENSE)** 协议发布。SoundCloud 核心接口基础改编自 [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod)。完整第三方依赖声明见 [`THIRD_PARTY_NOTICES.md`](../../THIRD_PARTY_NOTICES.md)。

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
