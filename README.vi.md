<div align="center">

<img src="desktop/assets/icon.png" alt="MotlySCL" width="84" height="84" />

# MotlySCL

**Trình nghe nhạc SoundCloud thuần Native Rust siêu nhẹ cho Windows, Linux &amp; macOS.**

[English](README.md) · [Tiếng Việt](README.vi.md) · [Chính sách Bảo mật (`SECURITY.md`)](SECURITY.md) · [Quyền riêng tư (`PRIVACY.md`)](PRIVACY.md) · [Điều khoản (`TERMS.md`)](TERMS.md) · [Lộ trình v2.0](#l%E1%BB%99-tr%C3%ACnh-ph%C3%A1t-tri%E1%BB%83n-t%E1%BB%9Bi-v20) · [Trang chủ](https://motlysuana.org) · [Tải bản phát hành mới nhất](https://github.com/motly-suana/MotlySCL/releases/latest) · [Mã nguồn Auth API](https://github.com/motly-suana/motly-auth-api)

<p>
  <a href="https://motlysuana.org"><img src="https://img.shields.io/badge/Website-motlysuana.org-FF5C1A?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Trang chủ" /></a>
  <a href="https://github.com/motly-suana/MotlySCL/releases/latest"><img src="https://img.shields.io/github/v/release/motly-suana/MotlySCL?style=for-the-badge&color=FF5C1A&label=Ph%C3%A1t%20h%C3%A0nh" alt="Bản phát hành mới nhất" /></a>
  <a href="desktop/Cargo.toml"><img src="https://img.shields.io/badge/Thu%E1%BA%A7n_Rust-OpenGL_%C2%B7_egui-18161F?style=for-the-badge&logo=rust&logoColor=FF5C1A" alt="Thuần Rust OpenGL" /></a>
  <a href="#%C4%91o-%C4%91%E1%BA%A1c-hi%E1%BB%87u-n%C4%83ng--m%E1%BB%A9c-chi%E1%BA%BFm-t%C3%A0i-nguy%C3%AAn"><img src="https://img.shields.io/badge/RAM-2.0%E2%80%938_MB_%E1%BA%A8n_%C2%B7_%3C90_MB_M%E1%BB%9F-10B981?style=for-the-badge" alt="2.0–8 MB RAM khay hệ thống · Dưới 90 MB khi mở" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/Gi%E1%BA%A5y_ph%C3%A9p-GPL--3.0-5B62E8?style=for-the-badge" alt="Giấy phép GPL-3.0" /></a>
</p>

<p>
  <a href="https://www.opensourcealternatives.to"><img src="https://www.opensourcealternatives.to/badge-osa.svg" alt="As seen on Open Source Alternatives" /></a>
</p>

<p>
  <sub>
    <a href="https://github.com/topics/rust"><code>#rust</code></a> ·
    <a href="https://github.com/topics/soundcloud"><code>#soundcloud</code></a> ·
    <a href="https://github.com/topics/soundcloud-client"><code>#soundcloud-client</code></a> ·
    <a href="https://github.com/topics/music-player"><code>#music-player</code></a> ·
    <a href="https://github.com/topics/egui"><code>#egui</code></a> ·
    <a href="https://github.com/topics/rodio"><code>#rodio</code></a> ·
    <a href="https://github.com/topics/windows"><code>#windows</code></a> ·
    <a href="https://github.com/topics/native-app"><code>#native-app</code></a> ·
    <a href="https://github.com/topics/no-electron"><code>#no-electron</code></a> ·
    <a href="https://github.com/topics/gplv3"><code>#gplv3</code></a>
  </sub>
</p>

</div>

---

<p align="center">
  <img src="docs/showcase-hero.png" alt="MotlySCL v1.7.9 Showcase — Khám phá, Nhập Playlist đa nền tảng, Lời bài hát đồng bộ LRCLib, Hồ sơ Nghệ sĩ & Thanh sóng âm AutoMix" width="100%" />
</p>

## Đo đạc hiệu năng & Mức chiếm tài nguyên

| | **MotlySCL (`v1.8.1`)** | SoundCloud Web (Tab trình duyệt) | Ứng dụng Electron / WebView2 |
| :--- | :--- | :--- | :--- |
| **RAM (Thu nhỏ xuống Khay hệ thống)** | **2.0–8 MB** (`0%` CPU) | Tiến trình trình duyệt vẫn chạy nền | Runtime Chromium / WebView2 vẫn thường trực |
| **RAM (Khi mở cửa sổ / Phát nhạc)** | **Dưới 90 MB** (thường `35–85 MB`) | Nguyên tab trình duyệt + JS VM + media stack | Tiến trình trình duyệt nhúng + âm thanh |
| **Dung lượng tải xuống** | **10.47 MiB** (`.exe`) · **9.02 MiB** (AppImage) · **11.26 MiB** (`.dmg`) | Cần có trình duyệt | Bộ cài kèm runtime đầy đủ |
| **Dung lượng trên ổ đĩa** | **10.47 MiB** (`.exe`) / **9.02 MiB** (AppImage) / **10.47 MiB** (`.zip`) | Bộ cài trình duyệt + cache | Runtime + tài nguyên web đóng gói |
| **Chạy nhân trình duyệt bên trong** | **Không** (Thuần Native Rust OpenGL) | Có | Có |

| Trạng thái | Ảnh chụp thực tế Windows Task Manager |
| :--- | :--- |
| **Ẩn xuống Khay hệ thống** (`2.0–8 MB` · ảnh chụp `5.2 MB` · `0%` CPU) | <img src="docs/ram-tray.png" alt="Mức RAM MotlySCL khi ẩn xuống khay hệ thống: 5.2 MB, 0% CPU" width="686" /> |
| **Đang phát nhạc** (ảnh chụp `35.2 MB` · `< 90 MB` khi mở cửa sổ) | <img src="docs/ram-playing.png" alt="Mức RAM MotlySCL khi đang phát nhạc: 35.2 MB (dưới 90 MB khi mở cửa sổ), 0% CPU" width="685" /> |

<sub><b>Ghi chú:</b> Ảnh đo RAM & CPU trên được chụp trực tiếp qua Windows Task Manager trên <b>Windows 11 Pro PC</b> (đo trên bản <code>v1.6.0</code>). Các bản phát hành chính thức công bố đầy đủ mã kiểm chứng cho Windows MSVC <code>motly-scl.exe</code>, Linux <code>MotlySCL-x86_64.AppImage</code> (tương thích Ubuntu 20.04+ / <code>GLIBC_2.30+</code>, tự nhận PipeWire/ALSA trên host) và macOS 11+ Universal <code>MotlySCL-macos.dmg</code> / <code>.zip</code> — xem <a href="https://github.com/motly-suana/MotlySCL/releases/latest">Bản mới nhất (<code>v1.8.1</code>)</a> và <a href="https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt">SHA256SUMS.txt</a> (và báo cáo VirusTotal bản <code>v1.8.0</code> trước đó: <a href="https://www.virustotal.com/gui/file/071b33c11633191af94687339f282f8dd8da033e9b394e6d15b08b50cc988ed3">Windows .exe</a> · <a href="https://www.virustotal.com/gui/file/7226685a73de5926992d95ea9b508f83decbd6993c968de0c79c0678d88f4944?nocache=1">Linux AppImage</a> · <a href="https://www.virustotal.com/gui/file/566ad6e38dd6b3ab62c7ee7922b6c08017be6fe632812b95b44b9159069645f4?nocache=1">macOS .dmg</a>).</sub>

---

## Tổng quan

MotlySCL là ứng dụng nghe nhạc SoundCloud độc lập viết hoàn toàn bằng Native Rust (`winit` + `glutin` + `egui_glow`/`egui` OpenGL, `rodio`/`symphonia` và `rustls`). Ứng dụng loại bỏ hoàn toàn Electron, Chromium, WebView2 cũng như vòng lặp poll của `eframe` — giữ mức tiêu thụ RAM thấp, triệt tiêu quay vòng CPU khi ẩn xuống khay hệ thống và phát trực tiếp luồng nhạc chất lượng cao từ SoundCloud. Hỗ trợ đầy đủ bản dựng sẵn cho Windows x64, Linux x86_64 AppImage và macOS 11+ Universal `.dmg` / `.app`.

- **Đăng nhập phân theo trình duyệt & Motly Auth API mã nguồn mở:** Hỗ trợ **Đăng nhập 1-click qua trình duyệt (Browser Allow)** qua máy chủ OAuth 2.1 + PKCE mã nguồn mở ([`motlysuana.org`](https://motlysuana.org) · [mã nguồn Go](https://github.com/motly-suana/motly-auth-api)), **tự động nhập cookie Firefox / Zen / LibreWolf**, dán thông minh từ Cookie header / cURL / JSON, hoặc nhập trực tiếp `oauth_token` kết nối thẳng tới `api-v2.soundcloud.com` qua TLS (`rustls`). Không telemetry, không thu thập mật khẩu.
- **Chất lượng âm thanh & Hỗ trợ một phần Go+ (Không có Widevine/PlayReady CDM):** Phát đầy đủ nhạc SoundCloud thường (MP3, Ogg Opus thuần Rust, AAC, **AES-128-CBC `encrypted-hls`**) cùng các luồng **Go+ HQ không khóa DRM (`256kbps` / `160kbps AAC`)** khi tài khoản của bạn có Go+ và SoundCloud cấp luồng không CENC. Các bài Go+ của hãng đĩa lớn bị mã hóa **Widevine / PlayReady CENC DRM** không thể giải mã bằng app Rust thuần (do không nhúng nhân Chromium/WebView2 CDM), nên MotlySCL sẽ tự phát **bản nghe thử 30s chính chủ** kèm nhãn vàng **`PREVIEW 30S`** rõ ràng thay vì báo lỗi trắng.
- **Tua không khóa âm thanh & DSP WSOLA/Pitch không rè tiếng:** Tua trước khi nạp sink (`32 KB` cache đĩa xả nhanh sau khởi động chống hụt buffer ở tốc độ cao, nhảy segment HLS `#EXTINF`, HTTP `206` Range, đồng bộ header Ogg Opus) kết hợp bộ WSOLA (`±12 ms` tìm điểm ghép pha tối ưu, chuyển tiếp unity-gain sạch và bỏ cắt ngọn giữa mạch) cùng đổi cao độ Catmull-Rom Cubic Hermite trực tiếp (kèm lọc chống gãy FIR 3-tap, hoạt động đồng đều cả trên Ogg Opus/MP3/AAC) giúp phát `0.50x–2.00x` trong trẻo và tự nối lại đầu ra âm thanh khi thiết bị gặp sự cố.
- **Hồ sơ Nghệ sĩ, Tìm kiếm Người dùng & Liquid Glass UI:** Bấm vào tên nghệ sĩ ở mọi danh sách bài hát, thanh phát, Now Playing hoặc Playlist để xem trang Profile đầy đủ (`Popular`, `Tracks`, `Playlists & Albums`, `Likes`, `Follow`), chuyển chế độ tìm kiếm `Tracks | Artists & Users` cùng các khối Liquid Glass bo góc (`20px`/`22px`) trên nền động 3 sắc độ trích xuất từ ảnh bìa và chuẩn hóa Unicode NFC tiếng Việt.
- **Zero-Spin System Tray, Tự ngắt Sink rảnh & Thu hồi RAM khi ẩn:** Chạy thuần `ControlFlow::Wait`/`WaitUntil`, bộ theo dõi âm thanh dùng `Condvar` (không quay vòng), tự tạm ngưng thiết bị âm thanh khi rảnh và bộ điều khiển nền lo chuyển bài, Sleep Timer, phím Media (SMTC) và System Tray; khi ẩn cửa sổ hoặc thu nhỏ xuống thanh tác vụ sẽ giải phóng texture GPU tạm, gỡ các bộ font CJK mở rộng khỏi RAM và gọi cắt working set Windows (`K32EmptyWorkingSet`) để CPU và RAM ở mức tối thiểu.
- **Chuyển bài AutoMix căn nhịp & Giao diện nổi không tốn VRAM:** Chuyển bài **Crossfade + AutoMix Beat-Sync**, **Tự động cân bằng âm lượng** (`-14 dBFS`), **Lặp đoạn A–B**, **Hẹn giờ tắt nhạc**, thanh sóng âm vector 72 cột, ngăn kéo **Hàng đợi & Nghe gần đây** (lưu cục bộ tối đa 50 bài), **Bảng điều khiển Âm thanh nhanh**, **Bảng phím tắt (`?`)** và animation phóng to/thu nhỏ/ẩn viền Win32 DWM mượt mà.
- **Nạp font hệ thống qua OS `mmap` chỉ-đọc & Tối ưu RAM thuần Rust (`v1.8.1`):** Tắt `epaint_default_fonts` nhúng sẵn của `egui`, ánh xạ file font UI/CJK/Emoji hệ thống chỉ-đọc bằng OS `mmap` (`CreateFileMappingW`/`MapViewOfFile` trên Windows, `mmap` trên Linux/macOS — đẩy dữ liệu font về shared page cache thay vì heap riêng), khử trùng gói `.ttc` CJK, chọn cấu hình OpenGL tối thiểu (`MSAA=0, depth=0, stencil=0`), và xả sạch `epaint::Fonts` + animation khi ẩn xuống khay.
- **Lưu Lịch sử Nghe (cả chế độ Khách), Cache Thư viện cục bộ & Tuổi bài hát (`v1.8.1`):** Tự động lưu 50 bài đã nghe gần nhất (`recent_history.json`, hoạt động đầy đủ kể cả khi không đăng nhập và hiển thị sẵn ở trang Tìm kiếm & ngăn kéo Hàng đợi), đệm cục bộ Liked Tracks & Playlists (`library_cache.json`, tự xóa ngay khi đăng xuất), hiển thị thời gian đăng tải tương đối (`2 ngày trước`, `3 tháng trước`), và tự phục hồi ảnh bìa thiếu qua fallback nhiều cỡ CDN SoundCloud + ảnh đại diện nghệ sĩ.
- **Công tắc Tối ưu Hiệu năng & Chế độ Siêu nhẹ (`Cài đặt -> Hiệu năng & Tính năng`):** Mọi tính năng và hiệu ứng mặc định đều **BẬT sẵn**, đồng thời người dùng máy yếu / cần RAM thấp có thể bấm **Bật Chế độ Siêu nhẹ** hoặc bật/tắt độc lập từng mục trong **14 công tắc chi tiết** (Hiệu ứng nền & Liquid Glass, Ảnh bìa: Toàn bộ / Chỉ bài đang phát / Tắt hết, Nạp font CJK, EQ 10 dải, Speed/Pitch, Crossfade/AutoMix, Cân bằng âm lượng, Trang Khám phá, Radio bài tương tự, Lời bài hát đồng bộ, Miniplayer nổi, Nhập Playlist, **Loa Wi-Fi: Google Cast & DLNA**, và **Discord Rich Presence**). Cấu hình tắt được lưu vào `config.json`, tương thích ngược từ bản cũ, luôn giữ tắt qua các lần mở lại, dừng ngay mọi tác vụ ngầm và giải phóng texture GPU, font, socket và bộ nhớ đệm (kèm Win32 `K32EmptyWorkingSet`).
- **Kết nối Loa Wi-Fi (Google Cast & DLNA/UPnP) 0 RAM khi rảnh:** Phát nhạc sang loa Google Cast hoặc DLNA/UPnP trong mạng Wi-Fi ngay từ thanh phát (`mDNS` + `SSDP` quét theo nhu cầu và HTTP range relay nội bộ kèm path token ngẫu nhiên 128-bit; tự tạm nghỉ sink âm thanh trên máy khi đang cast và tốn 0 RAM/socket khi đóng hoặc tắt tính năng).
- **Discord Rich Presence & Bản dựng macOS Universal (`v1.8.0`–`v1.8.1`):** Hiển thị trạng thái `"Listening to MotlySCL"` theo thời gian thực qua Discord IPC cục bộ (ảnh bìa SoundCloud hoặc `motlyscl_logo`, timestamp phát nhạc, tùy chỉnh Application ID, 2 nút bấm, 0 socket/CPU khi rảnh hoặc tắt), song song với bản dựng sẵn macOS 11+ Universal (`arm64 + x86_64`) `.dmg` / `.zip` (`NSStatusItem` trên thanh menu, phím media `MPNowPlayingInfoCenter` / `MPRemoteCommandCenter`, chống dừng nhạc nền bằng `NSProcessInfo` App Nap assertion + occluded stepping, `NSLocalNetworkUsageDescription` cho Sequoia+, và kho mã hóa `ChaCha20-Poly1305` cục bộ).

---

## Hình ảnh giao diện tổng quan

Tổng hợp 6 góc giao diện thực tế của MotlySCL `v1.7.9` — **Thư viện & Bảng Âm thanh nhanh (AutoMix, Lặp A–B, Sleep Timer)**, **Trang Khám phá & Radio**, **Nhập Playlist từ Spotify / Apple Music / Deezer / Tidal / Amazon / Resso**, **Now Playing & Lời bài hát đồng bộ (`LRCLib`)**, **Hồ sơ Nghệ sĩ xác minh**, và **Equalizer 10 dải**:

<p align="center">
  <img src="docs/showcase-features.png" alt="Tổng hợp giao diện MotlySCL v1.7.9 — Bảng Âm thanh nhanh, Khám phá, Nhập Playlist, Lời bài hát đồng bộ, Hồ sơ Nghệ sĩ và Equalizer 10 dải" width="100%" />
</p>

<details>
<summary>Xem đầy đủ 10 ảnh giao diện chi tiết ở độ phân giải gốc</summary>

- **Thư viện Liked Tracks & Thanh sóng âm:** [docs/preview-library.png](docs/preview-library.png)
- **Trang Khám phá (Charts & Playlist gợi ý):** [docs/preview-discover.png](docs/preview-discover.png)
- **Playlists & Bộ nhập Playlist đa nền tảng:** [docs/preview-import.png](docs/preview-import.png)
- **Màn hình Now Playing & Up Next:** [docs/preview-nowplaying.png](docs/preview-nowplaying.png)
- **Now Playing & Lời bài hát đồng bộ (`LRCLib`):** [docs/preview-lyrics.png](docs/preview-lyrics.png)
- **Bảng Âm thanh nhanh (AutoMix, Cân bằng âm lượng, Sleep Timer, A–B):** [docs/preview-overlays.png](docs/preview-overlays.png)
- **Ngăn kéo Hàng đợi & Lịch sử Nghe gần đây:** [docs/preview-queue.png](docs/preview-queue.png)
- **Trang Hồ sơ Nghệ sĩ xác minh:** [docs/preview-profile.png](docs/preview-profile.png)
- **Bộ cân bằng Equalizer 10 dải & Preset tự tạo:** [docs/preview-equalizer.png](docs/preview-equalizer.png)
- **Cài đặt Hiệu năng & Chế độ Siêu nhẹ:** [docs/preview-performance.png](docs/preview-performance.png)

</details>

---

## Tính năng chính

| Nhóm tính năng | Chi tiết |
| :--- | :--- |
| **Bộ phát âm thanh** | Streaming qua bộ đệm đĩa siêu nhẹ (đệm ghi `16 KB` / đệm đọc `32 KB`, giới hạn LRU linh hoạt `50 MB`–`5 GB` không cấp phát thừa khi quét), **Loa Wi-Fi (Google Cast & DLNA/UPnP)** quét theo nhu cầu 0 RAM khi rảnh & tạm nghỉ audio sink trên máy khi đang cast, **Chuyển bài Crossfade & AutoMix căn nhịp BPM** (`Tắt` / `Crossfade` / `AutoMix`), tự tạm ngưng sink khi rảnh, watcher `Condvar` 0% busy-wait, AAC 256kbps/160kbps (luồng không DRM; **hỗ trợ một phần Go+**: bài khóa Widevine/PlayReady CENC phát thử 30s kèm nhãn `PREVIEW 30S`), MP3, Ogg Opus thuần Rust, giải mã AES-128-CBC HLS & MPEG-TS PES, tua bất đồng bộ chống mất tiếng, LRU cache ảnh bìa 28 mục, tự khôi phục WASAPI |
| **DSP & Điều khiển** | **Tự động cân bằng âm lượng** (`-14 dBFS` RMS AGC + chống vỡ tiếng), Equalizer 10 dải (`31 Hz`–`16 kHz`) + Auto-Headroom, 8 preset mặc định + **preset tự tạo** (tách riêng nút chọn và nút xóa `"×"`), chọn thiết bị đầu ra `cpal`, **Tốc độ WSOLA (`0.50x`–`2.00x`) & Cao độ Cubic Hermite (`-12` đến `+12 st`)** cấp phát lười (`0` cấp phát ở chế độ chuẩn, hỗ trợ cả Opus/MP3/AAC), **Hẹn giờ tắt nhạc** (`Hết bài này` / `15–60p` kèm fade-out 2.4s & đồng bộ SMTC khi ẩn), **Lặp đoạn A–B**, lăn chuột chỉnh âm lượng (`±5%`), bấm đổi Thời gian còn lại (`-1:42`), Shuffle & Repeat |
| **Khám phá, Thư viện & Lyrics** | **Mở thẳng liên kết SoundCloud** (từ ô Tìm kiếm hoặc `Ctrl+V`, allowlist HTTPS chống SSRF), **Menu chuột phải trên bài hát** (`Phát ngay`, `Phát tiếp theo`, `Đẩy lên/xuống`, `Sao chép liên kết`, `Xem nghệ sĩ`, `Thích`), **Lịch sử Đã nghe gần đây** (`recent_history.json` tối đa 50 bài, tab `Sắp phát \| Đã nghe gần đây`), tab **Khám phá** & **Radio bài tương tự**, **Lời bài hát đồng bộ (`LRCLib`)**, **Nhập Playlist**, tìm kiếm Bài hát & Nghệ sĩ, **Hồ sơ Nghệ sĩ** |
| **Giao diện & Miniplayer** | Animation thu phóng/ẩn cửa sổ Win32 DWM không viền mượt mà, seekbar dạng sóng 72 cột + nhãn `AUTOMIX · BPM`, **Bảng Âm thanh nhanh**, **Ngăn kéo Hàng đợi trượt**, **Bảng phím tắt (`?` / `Ctrl+/`)**, song ngữ (**English** / **Tiếng Việt**), 6 chủ đề (**Liquid Glass**, **OLED Đen sâu**, Midnight Navy, Nord Arctic, Rosé Pine, Flat Minimal), **Miniplayer nổi (`Ctrl+M`)**, phóng to/thu nhỏ UI (`Ctrl +/-/0`), nạp font CJK/Emoji theo nhu cầu |
| **Hiệu năng & Chế độ Siêu nhẹ** | Toàn bộ tính năng mặc định **BẬT sẵn**; 14 công tắc độc lập lưu vào `config.json` + **Chế độ Siêu nhẹ 1-click** (Hiệu ứng nền/Liquid Glass, Ảnh bìa `Đầy đủ`/`Chỉ bài đang phát`/`Tắt`, font CJK, tách riêng EQ, Speed/Pitch, Crossfade/AutoMix, Cân bằng âm lượng, Khám phá, Radio, Lyrics, Miniplayer, Nhập Playlist, Loa Wi-Fi, Discord Rich Presence), giảm FPS khi mất focus, ngủ sâu thu hồi GPU/RAM khi thu nhỏ xuống thanh tác vụ |
| **Tích hợp Windows, Linux & macOS** | System Tray / Menu Bar không quay vòng (`ControlFlow::Wait`, Win32 `K32EmptyWorkingSet`, Linux `malloc_trim` + `ksni`, macOS `malloc_zone_pressure_relief` + `NSStatusItem`), **Discord Rich Presence** (`"Listening to MotlySCL"` kèm ảnh bìa, timestamp thực, 2 nút bấm & tự xóa khi tắt/pause), **Kiểm tra cập nhật 1 lần** (`HEAD` 0-byte lúc mở app hoặc bấm tay, không chạy ngầm, không tự tải binary, bật/tắt trong **Cài đặt → Giới thiệu**), phím Media (`SMTC` / `MPRIS D-Bus` / macOS `MPRemoteCommandCenter` & `MPNowPlayingInfoCenter`), nhúng `Noto Sans` tiếng Việt cho Linux & macOS, mã hóa `Windows DPAPI`, Linux `Secret Service` & macOS `ChaCha20-Poly1305`, sao lưu `.json.bak` |

---

## Hướng dẫn sử dụng nhanh

1. Tải tệp `motly-scl.exe` (Windows x64 MSVC), `MotlySCL-x86_64.AppImage` (Linux x86_64, hỗ trợ `GLIBC >= 2.30`, đóng gói sẵn `libasound.so.2` + `libxkbcommon*`/`libXrandr`/`libX11-xcb`/Wayland và ưu tiên nạp PipeWire/PulseAudio của host), hoặc `MotlySCL-macos.dmg` / `MotlySCL-macos.zip` (macOS 11+ Universal Apple Silicon & Intel) tại trang [Releases (`v1.8.1`)](https://github.com/motly-suana/MotlySCL/releases/latest) và kiểm tra chéo với [SHA256SUMS.txt](https://github.com/motly-suana/MotlySCL/releases/download/v1.8.1/SHA256SUMS.txt).

   Hoặc cài nhanh bằng 1 lệnh CLI (tự tải từ GitHub Releases chính thức và kiểm chứng `SHA256SUMS.txt`):
   ```bash
   # Linux / macOS
   curl -fsSL https://motlysuana.org/install.sh | sh
   ```
   ```powershell
   # Windows PowerShell
   irm https://motlysuana.org/install.ps1 | iex
   ```
2. Mở `motly-scl.exe` trên Windows, chạy `chmod +x MotlySCL-x86_64.AppImage && ./MotlySCL-x86_64.AppImage` trên Linux, hoặc kéo `MotlySCL.app` từ `MotlySCL-macos.dmg` vào thư mục **Applications** trên macOS. Cơ chế **single-instance** (`flock` + Unix socket `0o600` trên Linux & macOS, `Local\` mutex + Named Pipe trên Windows) bảo đảm mở lại app chỉ kích hoạt cửa sổ đang chạy, không tạo cửa sổ hay icon khay trùng lặp. Bạn có thể tìm kiếm và nghe ngay các bài hát công khai, hoặc đăng nhập để đồng bộ Liked Tracks, Playlists và nghe các luồng không DRM theo quyền tài khoản SoundCloud của bạn (**hỗ trợ một phần Go+**: bài Go+ không khóa CENC phát full 256kbps; bài khóa Widevine/PlayReady CENC phát thử 30s chính chủ kèm nhãn `PREVIEW 30S`).

Bản Linux AppImage hỗ trợ X11/Wayland, viền cửa sổ hệ thống thu phóng chuẩn, điều khiển media **MPRIS D-Bus**, khay **StatusNotifier (`ksni`)**, tự động mở lại âm thanh khi đổi thiết bị mặc định, và nhúng sẵn font `Noto Sans` để hiển thị tiếng Việt sắc nét. Trên phiên Wayland có XWayland, MotlySCL mặc định chạy XWayland để resize ổn định (đặt `MOTLY_FORCE_WAYLAND=1` nếu muốn ép dùng Wayland native). Token trên Linux được lưu qua **Secret Service** (GNOME Keyring / KWallet) và tự động dự phòng sang mã hóa `ChaCha20-Poly1305` (`local:v1:` kèm khóa `0o600` `secrets.key`) khi hệ thống không có Secret Service để giữ đăng nhập an toàn qua các lần khởi động lại mà không bao giờ ghi plaintext.

### Đăng nhập (Phân theo trình duyệt & Motly Auth API)

Vào **Settings -> Account & General** (hoặc bấm **Sign in with SoundCloud** ở tab Likes/Playlists) và chọn đúng tab trình duyệt của bạn:

1. **Chrome / Edge / Brave & Mọi trình duyệt (Khuyên dùng):** Bấm **Sign in with SoundCloud (Browser Allow)** để xác thực qua máy chủ chính `https://motlysuana.org` (tự động chuyển sang máy chủ dự phòng khi cần, hoặc bấm **Use Backup Auth Server** để chọn thủ công).
2. **Firefox / Zen / LibreWolf / Floorp / Waterfox:** Bấm **Auto-Import Firefox / Zen Cookie** để đọc bản sao tạm an toàn lấy `oauth_token` trực tiếp mà không khóa trình duyệt.
3. **Nhập Token thủ công (`oauth_token` / Smart Paste qua F12):** Đăng nhập [soundcloud.com](https://soundcloud.com), nhấn `F12` -> **Application** (Chrome/Edge) hoặc **Storage** (Firefox) -> **Cookies**, sao chép `oauth_token` (hoặc dán nguyên chuỗi Cookie / cURL / JSON) rồi bấm **Sign In**.

Thông tin đăng nhập được lưu cục bộ tại `%APPDATA%\MotlySCL\MotlySCL\config\config.json` (Windows), `~/.config/MotlySCL/config.json` (Linux) hoặc `~/Library/Application Support/org.motlysuana.MotlySCL/config.json` (macOS), hoặc ngay cạnh tệp thực thi nếu bạn tạo sẵn tệp `config.json` cùng thư mục để dùng chế độ Portable.

---

## Quyền riêng tư & Bảo mật

MotlySCL được thiết kế để cộng đồng có thể kiểm chứng hoàn toàn cả mã nguồn ứng dụng desktop lẫn máy chủ OAuth đi kèm — xem chi tiết đầy đủ tại **[Chính sách Quyền riêng tư (`PRIVACY.md`)](PRIVACY.md)** (và [`motlysuana.org/privacy`](https://motlysuana.org/privacy)), **[Điều khoản Sử dụng (`TERMS.md`)](TERMS.md)** ([`motlysuana.org/terms`](https://motlysuana.org/terms)) và **[Chính sách Bảo mật (`SECURITY.md`)](SECURITY.md)**:

- **Cơ chế hoạt động của `motlysuana.org` (Motly Auth API) — Mã nguồn mở 100%:**
  - Luồng SoundCloud OAuth 2.1 + PKCE yêu cầu `SC_CLIENT_SECRET` ở phía server để đổi authorization code và làm mới refresh token dùng một lần, nhằm tránh nhúng secret vào file `.exe`.
  - Toàn bộ mã nguồn gateway đã được công khai theo giấy phép GPL-3.0 tại [`motly-suana/motly-auth-api`](https://github.com/motly-suana/motly-auth-api) (viết thuần thư viện chuẩn Go `net/http`, không framework ngoài).
  - **Không ghi log token/query & chính sách header chặt:** Gateway không ghi access token, refresh token hay query string (chứa `code`/`state` OAuth) vào log; trả header `Cache-Control: no-store` và `Referrer-Policy: no-referrer`; chặn SSRF bằng allowlist tên miền SoundCloud; và `GET /tracks/{urn}/stream` trả HTTP `302` chuyển hướng thẳng về CDN của SoundCloud nên luồng âm thanh không đi qua `motlysuana.org`.
  - **Mã hóa phiên & thu hồi tức thì:** Token phục vụ làm mới phiên được mã hóa lưu trữ bằng **AES-256-GCM**, gắn với `session_id` ngẫu nhiên (khóa cứng theo host `motlysuana.org`, không gửi nhầm sang máy chủ dự phòng) và bị xóa ngay phía server qua `POST /auth/logout` khi bạn đăng xuất. Bạn cũng có thể tự host `motly-auth-api` bằng Docker hoặc Fly.io.
- **Chế độ không qua máy chủ trung gian (Kết nối thẳng SoundCloud):** Nếu bạn muốn hoàn toàn không đi qua Auth API, hãy dùng **Auto-Import Firefox / Zen** hoặc dán thẳng `oauth_token` (`F12` / Smart Paste). Lúc này MotlySCL chỉ giao tiếp trực tiếp với `soundcloud.com`, `api-v2.soundcloud.com` và CDN của SoundCloud qua TLS (`rustls`).
- **Minh bạch kết nối mạng:** MotlySCL **không chứa telemetry, không gửi báo cáo lỗi ngầm, không tự động cập nhật nền hay tự tải file thực thi ngầm, và không tải công cụ media bên ngoài**. Luồng âm thanh và `/resolve` (đã khóa allowlist HTTPS) chỉ kết nối tới hệ thống chính thức của SoundCloud (cùng cổng OAuth bạn chọn nếu dùng đăng nhập 1-click Browser Allow). Tính năng **Lời bài hát (`https://lrclib.net`)**, **Nhập Playlist** (chỉ gọi HTTPS tới danh sách host YouTube/YouTube Music/Spotify/Apple/Deezer/Tidal/Amazon/Resso cho phép, kiểm tra redirect từng chặng, timeout 15s, giới hạn 2 MiB), và **Discord Rich Presence** (chỉ qua Discord IPC cục bộ, gửi URL ảnh bìa SoundCloud cho Discord tự nạp với 0 KB RAM ảnh và 0 tác vụ khi tắt) đều tuyệt đối không gửi token SoundCloud. Tính năng **Loa Wi-Fi (Google Cast & DLNA/UPnP)** chỉ quét mạng LAN (`mDNS`/`SSDP`) khi mở popup chọn loa và chỉ phát qua máy chủ HTTP tạm trong mạng nội bộ RFC1918 được bảo vệ bằng path token ngẫu nhiên 128-bit (không gửi header xác thực SoundCloud ra loa, 0 socket nền khi đóng/tắt). Tính năng **Kiểm tra cập nhật 1 lần** gửi tối đa 1 request `HEAD` 0-byte tới `https://github.com/motly-suana/MotlySCL/releases/latest` lúc mở app (có thể tắt trong **Cài đặt → Giới thiệu**) hoặc khi bấm tay, giải phóng client ngay lập tức và mở trang GitHub Release trên trình duyệt. Lịch sử nghe (`recent_history.json`, tối đa 50 bài) chỉ lưu cục bộ trên máy. Xem chi tiết tại [`SECURITY.md`](SECURITY.md#3-complete-outbound-network-inventory).
- **Mã hóa token cục bộ (`Windows DPAPI`, `Linux Secret Service` + `ChaCha20-Poly1305`, `macOS ChaCha20-Poly1305`):** Trên Windows, cả `oauth_token` và `oauth_session_id` trong `config.json` được tự động mã hóa khi lưu trữ bằng **Windows DPAPI** (`CryptProtectData` với cờ `CRYPTPROTECT_UI_FORBIDDEN`, định dạng `dpapi:v1:`) gắn chặt với tài khoản Windows hiện tại. Trên Linux, token lưu trong **Secret Service** (`GNOME Keyring` / `KWallet`) và tự động chuyển dự phòng sang **ChaCha20-Poly1305** (`local:v1:` + `0o600` `secrets.key`) khi chưa bật Secret Service (không bao giờ rơi về plaintext trên đĩa). Trên macOS, token được mã hóa **ChaCha20-Poly1305** (`ring`, định dạng `local:v1:`) bằng khóa CSPRNG `0o600` tại `secrets.key` đặt cạnh `config.json` và tự xóa vùng nhớ khóa/plaintext sau khi dùng (tránh hộp thoại Keychain lặp lại trên bản ký ad-hoc).

---

## Lộ trình phát triển tới v2.0

Tham khảo các chuẩn tính năng từ [`ytm-rs`](https://github.com/grapedjuice/ytm-rs) và [`soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) để mở rộng hệ sinh thái thuần Rust:

### `v1.7` — Bảo mật cục bộ, Linux AppImage, Discord RPC & Mini Player
- [x] **Mã hóa Windows DPAPI & Linux Secret Service (`v1.7.0`–`v1.7.5`):** Tự động mã hóa `oauth_token` và `oauth_session_id` bằng **Windows DPAPI** (`CryptProtectData`) trên Windows và **Secret Service** (`org.motlysuana.MotlySCL`) trên Linux, kèm sao chép cookie tạm `O_EXCL`/`0o600`, khóa host chặt, build native Windows MSVC, `PREVIEW 30S` và custom EQ presets.
- [x] **Bản Linux x86_64 AppImage (`v1.7.5`):** Chạy thuần X11 / Wayland (`egui`/`winit`/`glutin`/`cpal`), điều khiển media **MPRIS D-Bus**, khay **`ksni` StatusNotifierItem**, tự chuyển đổi thiết bị âm thanh mặc định và nhúng sẵn Noto Sans.
- [x] **Discord Rich Presence (`v1.8.0`):** Hiển thị bài đang nghe (`"Listening to MotlySCL"`), ảnh bìa, timestamp thực & 2 nút bấm lên Discord qua IPC cục bộ với công tắc hiệu năng độc lập.
- [ ] **Chế độ Mini Player & Tùy biến phím tắt toàn cục:** [x] Đã có Miniplayer thu gọn nổi trên màn hình (`Ctrl+M`); [ ] phần gán lại phím tắt toàn cục trong Settings đang phát triển tiếp.

### `v1.8` — Mở rộng gói cài đặt, macOS & Trải nghiệm cập nhật
- [ ] **Gói `.deb` / `.rpm` cho Linux:** Đóng gói cài đặt distro song song với bản `x86_64.AppImage` hiện có.
- [x] **Bản macOS Universal `.dmg` / `.app` & Gia cố RAM/Ổn định (`v1.8.0`–`v1.8.1`):** Phát hành file `.dmg` & `.zip` chạy cả Apple Silicon và Intel (macOS 11+), thanh menu `NSStatusItem` kèm chống App Nap `NSProcessInfo` & occluded stepping (phát nhạc nền liên tục không tự dừng), `NSLocalNetworkUsageDescription` cho Cast/DLNA trên Sequoia+, phím media `MPNowPlayingInfoCenter` / `MPRemoteCommandCenter`, menu `Window`, kho `ChaCha20-Poly1305` (mở rộng fallback Linux + cache thư viện cục bộ `library_cache.json`), nạp font hệ thống bằng OS `mmap` chỉ-đọc, tắt `epaint_default_fonts`, chọn cấu hình OpenGL tối thiểu, hiển thị tuổi bài hát, fallback ảnh bìa đa cỡ CDN/avatar và gia cố khóa audio/crossfade + cancel-safe Cast/Discord.
- [x] **Thông báo cập nhật 1 lần (`v1.7.7`):** Hiện thẻ báo bản mới ở thanh bên & mục **Giới thiệu** bằng đúng 1 yêu cầu `HEAD` 0-byte khi mở app (tùy chọn bật/tắt) hoặc bấm kiểm tra thủ công (không chạy ngầm, không tự tải `.exe`).

### `v1.9` — Trình phát nâng cao, Sắp xếp Hàng đợi & Visualizer
- [x] **Crossfade, AutoMix căn nhịp, DSP WSOLA/Pitch, Loa Wi-Fi & 14 Công tắc Hiệu năng (`v1.7.7`–`v1.8.0`):** Chuyển bài mượt đều năng lượng + căn nhịp BPM (`AutoMix`), cân bằng âm lượng `-14 dBFS` chống vỡ tiếng, lặp đoạn A–B, hẹn giờ tắt nhạc êm ái, ghép pha WSOLA (`0.50x–2.00x`), đổi cao độ Cubic Hermite trực tiếp (hỗ trợ cả Ogg Opus), `v1.7.9` thêm **Loa Wi-Fi (Google Cast & DLNA/UPnP)**, `v1.7.10` hoàn thiện **điều khiển âm lượng tổng PipeWire/PulseAudio** trên AppImage Fedora/Arch (đóng gói sẵn `usr/lib/libasound.so.2` kèm ưu tiên `LD_PRELOAD` ALSA của host), tự nối lại luồng audio khi app khác chiếm thiết bị không rò rỉ poll khi rảnh, hiển thị đúng tên thiết bị WASAPI và cơ chế **single-instance đa nền tảng**, cùng `v1.8.0` bổ sung **Discord Rich Presence**, **14 công tắc hiệu năng độc lập**, khử trùng nạp font CJK/symbol và đóng gói đủ thư viện X11/AppImage.
- [ ] **Quản lý Hàng đợi & Playlist:** [x] Đã có Lịch sử nghe gần đây (`recent_history.json`), *Phát tiếp theo* và đẩy lên/xuống hàng đợi ở `v1.7.7`; [ ] kéo thả sắp xếp playlist và ghim playlist ra sidebar đang phát triển tiếp (chỉ phát trực tuyến, không hỗ trợ tải lưu offline).
- [ ] **Lời bài hát đồng bộ (`LRCLib`) & Visualizer âm thanh:** [x] Đã có lyric đồng bộ thời gian thực `LRCLib` ở Now Playing; [ ] thanh phổ tần số GPU nhẹ đang phát triển tiếp.

### `v2.0` — Khám phá âm nhạc, Theme Engine & Hệ sinh thái mở
- [x] **Trang Khám phá cá nhân hóa & Radio vô tận:** Bảng xếp hạng 11 thể loại (`Thịnh hành` / `Top 50`), playlist gợi ý (`/mixed-selections`) và Radio bài tương tự (`/tracks/{id}/related`).
- [ ] **Nhập thư viện từ nền tảng khác & Bộ chỉnh Theme tự do:** [x] Đã có bộ nhập playlist YouTube/YouTube Music/Spotify/Apple/Deezer/Tidal/Amazon/Resso/CSV cùng 6 bộ Theme (gồm `OLED Đen sâu`); [ ] tùy biến `theme.conf` & kính Mica/Acrylic Windows 11 đang phát triển tiếp.
- [ ] **Tự cập nhật tùy chọn & Đa ngôn ngữ cộng đồng:** Cập nhật trực tiếp trong app (Windows Portable / Linux AppImage) và mở rộng thêm các ngôn ngữ mới ngoài Tiếng Anh & Tiếng Việt.

---

## Phím tắt

| Phím tắt | Chức năng |
| :--- | :--- |
| `Space` | Phát / Tạm dừng |
| `Mũi tên trái / phải` hoặc `J` / `L` | Tua lùi / tiến 5 giây |
| `Ctrl + Mũi tên phải / trái` | Bài tiếp theo / Bài trước (hoặc phát lại từ đầu nếu quá 3 giây) |
| `M` | Tắt / Bật tiếng |
| `Lăn chuột lên thanh âm lượng` | Tăng / Giảm âm lượng `±5%` |
| `Ctrl + V` | Dán & mở thẳng liên kết SoundCloud |
| `Chuột phải vào bài hát` | Phát tiếp theo, Đẩy lên/xuống, Sao chép link, Xem nghệ sĩ, Thích |
| `Ctrl + M` | Bật / tắt Miniplayer nổi |
| `Ctrl + F` | Trỏ nhanh vào thanh tìm kiếm |
| `Ctrl + +` / `-` / `0` | Phóng to / Thu nhỏ / Đặt lại tỷ lệ giao diện |
| `?` hoặc `Ctrl + /` | Bật / tắt bảng phím tắt |
| `Esc` | Đóng cửa sổ nổi / Đóng Now Playing / Thoát Miniplayer |
| Phím Media phần cứng | Phát, Tạm dừng, Bài sau, Bài trước, Tua (hoạt động cả khi ẩn xuống khay hệ thống) |

---

## Biên dịch từ mã nguồn

MotlySCL sử dụng hoàn toàn các thư viện thuần Rust (`rustls-tls`, không phụ thuộc OpenSSL/native-tls), đính kèm `desktop/Cargo.lock` để đảm bảo tái lập bản dựng (`--locked`), hỗ trợ biên dịch trực tiếp trên Windows MSVC hoặc cross-compile từ Linux.

### Biên dịch trực tiếp trên Windows (MSVC — Bản phát hành chính thức)

Yêu cầu cài sẵn toolchain Rust MSVC và Windows SDK (`rc.exe`, đi kèm Visual Studio Build Tools C++):

```powershell
cd desktop
cargo test --locked
cargo build --release --locked
```

Tệp thực thi đầu ra: `desktop/target/release/motly-scl.exe`

### Biên dịch trực tiếp trên Linux

```bash
sudo apt-get install -y pkg-config libasound2-dev libdbus-1-dev
cd desktop
cargo test --locked
cargo build --release --locked
```

Tệp thực thi đầu ra: `desktop/target/release/motly-scl`

### Cross-compile tệp `.exe` cho Windows từ Linux

```bash
sudo apt-get install -y mingw-w64
rustup target add x86_64-pc-windows-gnu

cd desktop
cargo test --locked
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Tệp thực thi đầu ra: `desktop/target/x86_64-pc-windows-gnu/release/motly-scl.exe`

### Biên dịch trên macOS (`.app` Universal)

Cần Rust toolchain và Xcode Command Line Tools (`xcode-select --install`). Không cần Homebrew, không Electron/WebView.

```bash
# Dựng arm64 + x86_64, tạo MotlySCL.app, ký ad-hoc và đóng gói zip/dmg
./scripts/build-macos.sh --universal --dmg
```

Kết quả trong `dist/`: `MotlySCL.app`, `MotlySCL-<phiên bản>-macos.zip`, `MotlySCL-<phiên bản>-macos.dmg`, `SHA256SUMS.txt`.

Tích hợp macOS: titlebar gốc, menu **Window** (`⌘M` thu nhỏ, `⌘W` đóng), icon trên thanh menu (Hiện/Ẩn, Phát/Tạm dừng, Bài tiếp/trước, Thoát), phím media F8/F9/F10, Now Playing trong Control Center và Lock Screen. Mọi phím tắt `Ctrl` chuyển thành **⌘**; Miniplayer nổi là **⇧⌘M** vì `⌘M` dành cho *Window ▸ Minimize*.
---

## Người đóng góp (Contributors)

Cảm ơn cộng đồng đã chung tay tối ưu hiệu năng Native Rust và mở rộng hệ sinh thái đa nền tảng cho MotlySCL:

- **[Motlysuana (`@motly-suana`)](https://github.com/motly-suana)** — Tác giả & Duy trì chính (Engine OpenGL, luồng decode/tua HLS, Windows DPAPI, `motly-auth-api`)
- **[minh.sys (`@bnhminh1010`)](https://github.com/bnhminh1010)** — Cổng Linux `x86_64` AppImage, MPRIS D-Bus, khay `ksni`, Secret Service, preset EQ tự tạo & xử lý 20 lỗi audio/bảo mật ([#1](https://github.com/motly-suana/MotlySCL/pull/1))
- **[Bui Huy Hoang (`@dusk2608-cyber`)](https://github.com/dusk2608-cyber)** — Khám phá & Radio, 6 Theme (gồm OLED Đen sâu), Speed/Pitch DSP, Lời bài hát đồng bộ LRCLib, Miniplayer nổi, Nhập Playlist & resize cửa sổ Win32 ([#2](https://github.com/motly-suana/MotlySCL/pull/2))
- **[`@JVNECZKO`](https://github.com/JVNECZKO)** — Cổng macOS Universal `.app`, menu bar tray `NSStatusItem` & phát nền, điều khiển media `MPNowPlayingInfoCenter` / `MPRemoteCommandCenter`, tích hợp Dock/Window menu, mã hóa `ChaCha20-Poly1305` cục bộ & migrate key/config cũ atomic ([#5](https://github.com/motly-suana/MotlySCL/pull/5), [#7](https://github.com/motly-suana/MotlySCL/pull/7))
- **[`@ra1n08`](https://github.com/ra1n08)** — Báo cáo & mô tả chi tiết lỗi định tuyến âm lượng tổng PipeWire trên Fedora 45, xung đột audio Chrome/YouTube và mở trùng cửa sổ/khay hệ thống được xử lý trong `v1.7.10` ([#4](https://github.com/motly-suana/MotlySCL/issues/4))
- **[Taha Chelly (`@taha3313`)](https://github.com/taha3313)** — Sửa hiển thị chữ Ả Rập (nối nét ngữ cảnh & bố cục 2 chiều Unicode Bidi RTL/LTR) trên toàn bộ nhãn giao diện, giữ nguyên thứ tự gốc khi sao chép lời bài hát và nhúng font subset `Noto Sans Arabic` (~100 KB) ([#10](https://github.com/motly-suana/MotlySCL/pull/10))

---

## Miễn trừ trách nhiệm & Nhãn hiệu

**MotlySCL** (cùng cổng xác thực tùy chọn [`motly-auth-api`](https://github.com/motly-suana/motly-auth-api) / `motlysuana.org`) là **dự án mã nguồn mở độc lập, không chính thức**. Dự án **không liên kết, không trực thuộc, không được tài trợ, chứng thực hay bảo trợ bởi SoundCloud Global Limited & Co. KG** ("SoundCloud").

Mọi nhãn hiệu, logo, tên thương mại và tên sản phẩm — bao gồm **SoundCloud** và **SoundCloud Go+** — đều thuộc quyền sở hữu của các chủ sở hữu tương ứng và chỉ được dùng để chỉ định khả năng tương thích dịch vụ. MotlySCL chỉ truy cập các luồng âm thanh, bản nghe thử chính thức và tính năng tài khoản mà hệ thống SoundCloud cho phép đối với phiên hiện tại; người dùng tự chịu trách nhiệm tuân thủ Điều khoản Sử dụng của SoundCloud.

---

## Giấy phép

MotlySCL (`Copyright (C) 2026 Motlysuana`) được phát hành theo **[Giấy phép Công cộng GNU phiên bản 3 (GPLv3)](LICENSE)**.

Phần logic API SoundCloud nền tảng, xác thực và thiết kế kế thừa từ [`LazerProOk1/soundcloud_mod`](https://github.com/LazerProOk1/soundcloud_mod) cùng toàn bộ thông báo bản quyền và giấy phép của các crate Rust mã nguồn mở đóng gói kèm (`egui`, `winit`, `rodio`, `symphonia`, `rustls`, `reqwest`, `tokio`, v.v.) được tổng hợp đầy đủ tại **[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)** (tạo qua `cargo-about`). Xem thêm **[Quyền riêng tư (`PRIVACY.md`)](PRIVACY.md)**, **[Điều khoản Sử dụng (`TERMS.md`)](TERMS.md)** và **[Chính sách Bảo mật (`SECURITY.md`)](SECURITY.md)**.

---

## Star History

<a href="https://www.star-history.com/?repos=motly-suana%2Fmotlyscl&type=date&legend=bottom-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=motly-suana/motlyscl&type=date&legend=bottom-right" />
 </picture>
</a>
