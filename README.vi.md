<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Trình nghe nhạc SoundCloud nhẹ cho Windows, Linux và macOS — viết bằng Rust.**

[English](README.md) · **Tiếng Việt** · [Deutsch](docs/i18n/README.de.md) · [Русский](docs/i18n/README.ru.md) · [Español](docs/i18n/README.es.md) · [简体中文](docs/i18n/README.zh-CN.md)

[Trang chủ](https://motlysuana.org) · [Tải xuống](https://github.com/motly-suana/MotlySCL/releases/latest) · [Quyền riêng tư](PRIVACY.md) · [Bảo mật](SECURITY.md) · [Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Trang chủ" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="docs/badge-release-vi.svg" alt="Bản phát hành mới nhất v1.8.2" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Gi%E1%BA%A5y_ph%C3%A9p-GPL--3.0-5B62E8?style=for-the-badge" alt="Giấy phép GPL-3.0" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

</div>

---

<p align="center">
  <img src="docs/showcase-hero.png" alt="Giao diện ứng dụng MotlySCL" width="100%" />
</p>

MotlySCL là ứng dụng nghe nhạc SoundCloud viết thuần Rust (`winit`, `glutin`, `egui`, `rodio`, `symphonia`, `rustls`). Không có Electron, Chromium hay WebView bên trong — chỉ là một tệp thực thi ~10 MB, tốn rất ít RAM để chạy nền khi bạn làm việc hay chơi game.

---

## Đo đạc tài nguyên

| | **MotlySCL (`v1.8.2`)** | SoundCloud Web (Tab trình duyệt) | App Electron / WebView2 |
| :--- | :--- | :--- | :--- |
| **RAM (Ẩn xuống khay hệ thống)** | **2.0–8 MB** (`0%` CPU) | Trình duyệt vẫn chạy nền | Chromium / WebView2 vẫn chạy nền |
| **RAM (Mở cửa sổ / Đang phát)** | **Dưới 90 MB** (thường `35–85 MB`) | Tab trình duyệt + JS VM + media | Trình duyệt nhúng + tiến trình audio |
| **Dung lượng tải** | **10.93 MiB** (`.exe`) · **9.18 MiB** (AppImage) · **11.62 MiB** (`.dmg`) | Cần trình duyệt | Bộ cài kèm runtime |
| **Chạy trình duyệt bên trong** | **Không** (Rust + OpenGL) | Có | Có |

| Trạng thái | Ảnh chụp thực tế Windows Task Manager |
| :--- | :--- |
| **Ẩn xuống Khay hệ thống** (ảnh chụp `5.2 MB` · `0%` CPU) | <img src="docs/ram-tray.png" alt="Mức RAM MotlySCL khi ẩn xuống khay hệ thống: 5.2 MB, 0% CPU" width="686" /> |
| **Đang phát nhạc** (ảnh chụp `35.2 MB` · `0%` CPU) | <img src="docs/ram-playing.png" alt="Mức RAM MotlySCL khi đang phát nhạc: 35.2 MB, 0% CPU" width="685" /> |

<sub>Đo trên Windows 11 Pro (ảnh chụp từ `v1.6.0`). Bản phát hành chính thức `v1.8.2` gồm Windows MSVC `motly-scl.exe`, Linux `MotlySCL-x86_64.AppImage` và macOS 11+ Universal `.dmg` / `.zip` — xem [Bản mới nhất (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) và [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.2/SHA256SUMS.txt) (báo cáo VirusTotal `v1.8.0`: [Windows `.exe`](https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3) · [Linux AppImage](https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1) · [macOS `.dmg`](https://www.virustotal.com/gui/file/566ad6e38dd6b3ab62c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1)).</sub>

---

## Tính năng chính

- **Phát nhạc & Chất lượng:** Phát trực tiếp MP3, Ogg Opus, AAC và HLS từ SoundCloud. Hỗ trợ nhạc Go+ HQ không DRM (`256kbps` / `160kbps AAC`) khi tài khoản có Go+; các bài Go+ khóa DRM (Widevine/PlayReady) sẽ tự phát bản nghe thử 30s kèm nhãn `PREVIEW 30S`.
- **Điều khiển âm thanh:** Equalizer 10 dải có preset tự tạo, chỉnh tốc độ (`0.5x–2.0x`) và cao độ (`-12` đến `+12` bán cung), Crossfade & AutoMix, cân bằng âm lượng, lặp đoạn A–B, hẹn giờ tắt nhạc, đổi thiết bị loa trực tiếp và tùy chỉnh bộ nhớ đệm đĩa (`50 MB–5 GB`).
- **Khám phá, Thư viện & Lời bài hát:** Tìm bài hát và nghệ sĩ, xem trang hồ sơ nghệ sĩ, duyệt **Bảng tin Theo dõi** theo nhu cầu (bài đăng mới + repost), bảng xếp hạng Khám phá & Radio bài tương tự, dán link SoundCloud mở trực tiếp (`Ctrl+V`), lời bài hát đồng bộ từ `LRCLib`, lưu 50 bài nghe gần nhất cục bộ (dùng được cả khi chưa đăng nhập), tùy chọn bật **Nhớ mốc thời gian nghe kiểu YouTube** (opt-in trong **Cài đặt → Hiệu năng**, ~4.8 KB RAM, tua chính xác cả cache & HLS mà giữ nguyên 100% AutoMix) và nhập playlist công khai từ YouTube, YouTube Music, Spotify, Apple Music, Deezer, Tidal, Amazon, Resso hoặc CSV.
- **Loa Wi-Fi & Discord:** Phát nhạc sang loa Google Cast hoặc DLNA/UPnP trong mạng nội bộ và tùy chọn hiển thị bài đang nghe qua Discord Rich Presence.
- **Giao diện & Chế độ Siêu nhẹ:** 6 chủ đề (Liquid Glass, OLED Đen sâu, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), 6 ngôn ngữ (English, Tiếng Việt, Deutsch, Русский, Español, 简体中文 — 0 RAM heap cho ngôn ngữ không dùng), hỗ trợ chữ Ả Rập RTL / CJK, Miniplayer nổi (`Ctrl+M`), cùng **Chế độ Siêu nhẹ** với 15 công tắc độc lập + tùy chọn opt-in Nhớ mốc thời gian nghe trong **Cài đặt → Hiệu năng**.
- **Tích hợp hệ điều hành:** Khay hệ thống / thanh menu macOS phát nhạc nền liên tục, phím Media phần cứng (Windows SMTC, Linux MPRIS, macOS Now Playing), mở lại không trùng cửa sổ, và kiểm tra cập nhật tùy chọn (chỉ 1 request `HEAD`, không tự tải).

---

## Ảnh giao diện

<p align="center">
  <img src="docs/showcase-features.png" alt="Các màn hình chính của MotlySCL" width="100%" />
</p>

<details>
<summary>Xem 10 ảnh độ phân giải gốc</summary>

- **Thư viện & Thanh sóng âm:** [docs/preview-library.png](docs/preview-library.png)
- **Trang Khám phá:** [docs/preview-discover.png](docs/preview-discover.png)
- **Playlist & Bộ nhập Playlist:** [docs/preview-import.png](docs/preview-import.png)
- **Now Playing & Hàng đợi:** [docs/preview-nowplaying.png](docs/preview-nowplaying.png)
- **Lời bài hát đồng bộ (`LRCLib`):** [docs/preview-lyrics.png](docs/preview-lyrics.png)
- **Bảng Âm thanh nhanh:** [docs/preview-overlays.png](docs/preview-overlays.png)
- **Ngăn kéo Hàng đợi & Nghe gần đây:** [docs/preview-queue.png](docs/preview-queue.png)
- **Hồ sơ Nghệ sĩ:** [docs/preview-profile.png](docs/preview-profile.png)
- **Equalizer 10 dải:** [docs/preview-equalizer.png](docs/preview-equalizer.png)
- **Cài đặt Hiệu năng & Siêu nhẹ:** [docs/preview-performance.png](docs/preview-performance.png)

</details>

---

## Cài đặt & Sử dụng nhanh

Tải bản dựng sẵn cho hệ điều hành của bạn tại [Releases (`v1.8.2`)](https://github.com/motly-suana/MotlySCL/releases/latest) (Windows `.exe`, Linux `x86_64.AppImage`, macOS Universal `.dmg` / `.zip`), hoặc cài nhanh bằng 1 lệnh CLI (tự tải từ GitHub Releases và đối chiếu `SHA256SUMS.txt`):

```bash
# Linux / macOS
curl -fsSL https://motlysuana.org/install.sh | sh
```

```powershell
# Windows PowerShell
irm https://motlysuana.org/install.ps1 | iex
```

Bạn có thể tìm kiếm và nghe nhạc công khai ngay mà không cần đăng nhập.

### Đăng nhập

Mở **Cài đặt → Tài khoản** (hoặc bấm **Đăng nhập SoundCloud**):

1. **Browser Allow (Khuyên dùng):** Đăng nhập 1-click qua [`motlysuana.org`](https://motlysuana.org) (máy chủ Go mã nguồn mở tại [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api)).
2. **Nhập Cookie Firefox / Zen / LibreWolf:** Tự đọc cookie `oauth_token` đang đăng nhập mà không khóa trình duyệt.
3. **Nhập Token thủ công (`F12`):** Dán `oauth_token` (hoặc Cookie header / cURL) từ [soundcloud.com](https://soundcloud.com) để kết nối thẳng SoundCloud, không qua máy chủ trung gian.

Thư mục cấu hình:
- **Windows:** `%APPDATA%\MotlySCL\MotlySCL\config\config.json`
- **Linux:** `~/.config/MotlySCL/config.json` *(trên Wayland mặc định dùng XWayland để resize mượt; đặt `MOTLY_FORCE_WAYLAND=1` để dùng Wayland gốc)*
- **macOS:** `~/Library/Application Support/org.motlysuana.MotlySCL/config.json`
- **Chế độ Portable:** Tạo một file `config.json` rỗng đặt ngay cạnh file chạy.

---

## Quyền riêng tư & Bảo mật

Chi tiết đầy đủ: [Quyền riêng tư (`PRIVACY.md`)](PRIVACY.md) · [Điều khoản (`TERMS.md`)](TERMS.md) · [Bảo mật (`SECURITY.md`)](SECURITY.md)

- **Không telemetry / theo dõi:** Không analytics, không gửi báo cáo lỗi ngầm, không tự tải bản cập nhật.
- **Auth API mã nguồn mở:** Luồng OAuth SoundCloud cần `client_secret` ở server, do [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (Go stdlib, GPL-3.0) đảm nhận. Luồng nhạc redirect (`302`) thẳng tới CDN SoundCloud nên âm thanh không đi qua `motlysuana.org`. Khi đăng xuất phiên sẽ bị xóa ngay phía server, hoặc bạn có thể tự host.
- **Chế độ kết nối thẳng:** Dùng nhập cookie Firefox hoặc dán token thủ công sẽ chỉ gọi thẳng tới SoundCloud, không chạm tới `motlysuana.org`.
- **Mã hóa token cục bộ:** Token không bao giờ lưu dạng chữ rõ — được mã hóa bằng Windows DPAPI trên Windows, Secret Service (dự phòng `ChaCha20-Poly1305`) trên Linux, và `ChaCha20-Poly1305` trên macOS.
- **Kết nối tùy chọn:** Lời bài hát (`lrclib.net`), nhập playlist, Discord RPC (IPC nội bộ) và Cast/DLNA trong mạng LAN tuyệt đối không gửi token SoundCloud.

---

## Phím tắt

| Phím tắt | Chức năng |
| :--- | :--- |
| `Space` | Phát / Tạm dừng |
| `Trái` / `Phải` hoặc `J` / `L` | Tua `-5s` / `+5s` |
| `Ctrl + Phải` / `Ctrl + Trái` | Bài tiếp / Bài trước |
| `M` | Tắt / Bật tiếng |
| `Lăn chuột trên âm lượng` | Tăng / Giảm `±5%` |
| `Ctrl + V` | Mở link SoundCloud |
| `Chuột phải vào bài hát` | Phát tiếp, Đẩy lên/xuống, Chép link, Xem nghệ sĩ, Thích |
| `Ctrl + M` *(macOS: `⇧⌘M`)* | Bật / tắt Miniplayer nổi |
| `Ctrl + F` | Trỏ vào ô tìm kiếm |
| `Ctrl + +` / `-` / `0` | Phóng to / Thu nhỏ giao diện |
| `?` hoặc `Ctrl + /` | Bảng phím tắt |
| `Esc` | Đóng cửa sổ nổi / Now Playing / Miniplayer |
| Phím Media | Phát, Tạm dừng, Bài sau, Bài trước, Tua (chạy cả khi ẩn khay) |

*(Trên macOS, các phím `Ctrl` dùng `⌘`.)*

---

## Lộ trình

- [x] **v1.7:** Mã hóa DPAPI & Secret Service, Linux AppImage (`MPRIS`, khay hệ thống), trang Khám phá, Radio, lời bài hát đồng bộ, nhập playlist, 6 theme, Miniplayer nổi, kiểm tra cập nhật.
- [x] **v1.8:** macOS Universal `.dmg`/`.zip` (Apple Silicon + Intel), Discord Rich Presence, loa Google Cast & DLNA, 15 công tắc Hiệu năng + tùy chọn opt-in Nhớ mốc thời gian nghe kiểu YouTube, Bảng tin Theo dõi (uploads + reposts), 6 ngôn ngữ + chữ Ả Rập RTL, nhập playlist YouTube, lưu lịch sử & cache thư viện cục bộ, nạp font hệ thống bằng `mmap`.
- [ ] **Sắp tới:** Gói `.deb` / `.rpm` cho Linux, tùy biến phím tắt toàn cục, kéo thả & ghim playlist, visualizer âm thanh nhẹ, chỉnh màu `theme.conf` và thêm ngôn ngữ giao diện.

---

## Biên dịch từ mã nguồn

Chỉ dùng các crate thuần Rust (`rustls`, không cần OpenSSL) và có sẵn `desktop/Cargo.lock`.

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

**Cross-compile `.exe` cho Windows từ Linux:**
```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu
cd desktop
cargo build --release --locked --target x86_64-pc-windows-gnu
```

**macOS (Universal `.app` / `.dmg`):**
```bash
# Cần Rust toolchain + Xcode Command Line Tools
./scripts/build-macos.sh --universal --dmg
```

---

## Người đóng góp

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Tác giả & Duy trì chính
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Cổng Linux AppImage, MPRIS D-Bus, khay hệ thống, Secret Service, preset EQ tự tạo & vá lỗi ổn định ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Khám phá & Radio, 6 theme, Speed/Pitch DSP, lời bài hát LRCLib, Miniplayer nổi & Nhập Playlist ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — Cổng macOS Universal `.app`, menu bar tray, phím media, phát nền & kho khóa cục bộ ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Báo cáo & cô lập lỗi âm lượng PipeWire trên Fedora, xung đột audio Chrome & single-instance ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Sửa nối nét chữ Ả Rập, bố cục RTL/Bidi & nhúng font subset `Noto Sans Arabic` ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Miễn trừ trách nhiệm & Giấy phép

MotlySCL (và [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) là dự án mã nguồn mở độc lập, không chính thức và không liên kết với SoundCloud Global Limited & Co. KG. Người dùng tự chịu trách nhiệm tuân thủ Điều khoản Sử dụng của SoundCloud.

Phát hành theo giấy phép **[GPL-3.0](LICENSE)**. Phần nền tảng API SoundCloud tham khảo từ [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod). Danh sách đầy đủ giấy phép bên thứ ba tại [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
