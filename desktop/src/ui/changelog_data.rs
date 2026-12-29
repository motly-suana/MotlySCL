// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-RAM static release notes, version-stamp resolution, and diff aggregation for the
//! in-app Changelog modal (`changelog_modal.rs`).
//!
//! All strings and tables live in compile-time `.rodata` slices (`&'static`), allocating
//! zero heap memory when closed or open.

use egui::Color32;

use crate::i18n::Language;
use crate::ui::theme::GREEN_GO;

/// Release identifier paired with `CARGO_PKG_VERSION` for the top changelog entry.
pub const CHANGELOG_HEAD_ID: &str = "1.9.1";

/// Compile-time unique version stamp persisted in `config.json` (`last_seen_version`).
pub const EFFECTIVE_RELEASE_STAMP: &str = env!("CARGO_PKG_VERSION");

pub const GITHUB_RELEASES_URL: &str = "https://github.com/motly-suana/MotlySCL/releases";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeTag {
    New,
    Improved,
    Fixed,
    Security,
}

impl ChangeTag {
    pub const ALL: [Self; 4] = [Self::New, Self::Improved, Self::Fixed, Self::Security];

    pub fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::Vietnamese, Self::New) => "Mới",
            (Language::Vietnamese, Self::Improved) => "Nâng cấp",
            (Language::Vietnamese, Self::Fixed) => "Sửa lỗi",
            (Language::Vietnamese, Self::Security) => "Bảo mật",
            (Language::German, Self::New) => "Neu",
            (Language::German, Self::Improved) => "Verbessert",
            (Language::German, Self::Fixed) => "Behoben",
            (Language::German, Self::Security) => "Sicherheit",
            (Language::Russian, Self::New) => "Новое",
            (Language::Russian, Self::Improved) => "Улучшено",
            (Language::Russian, Self::Fixed) => "Исправлено",
            (Language::Russian, Self::Security) => "Безопасность",
            (Language::Spanish, Self::New) => "Nuevo",
            (Language::Spanish, Self::Improved) => "Mejora",
            (Language::Spanish, Self::Fixed) => "Corregido",
            (Language::Spanish, Self::Security) => "Seguridad",
            (Language::ChineseSimplified, Self::New) => "新增",
            (Language::ChineseSimplified, Self::Improved) => "优化",
            (Language::ChineseSimplified, Self::Fixed) => "修复",
            (Language::ChineseSimplified, Self::Security) => "安全",
            (_, Self::New) => "New",
            (_, Self::Improved) => "Improved",
            (_, Self::Fixed) => "Fixed",
            (_, Self::Security) => "Security",
        }
    }

    pub fn dot_color(self, accent: Color32) -> Color32 {
        match self {
            Self::New => accent,
            Self::Improved => Color32::from_rgb(96, 165, 250),
            Self::Fixed => GREEN_GO,
            Self::Security => Color32::from_rgb(167, 139, 250),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ChangeItem {
    pub tag: ChangeTag,
    pub en: &'static str,
    pub vi: &'static str,
    /// GitHub pull request numbers shown as blue `#123` links after the item text.
    pub prs: &'static [u16],
}

impl ChangeItem {
    const fn new(en: &'static str, vi: &'static str) -> Self {
        Self {
            tag: ChangeTag::New,
            en,
            vi,
            prs: &[],
        }
    }

    const fn improved(en: &'static str, vi: &'static str) -> Self {
        Self {
            tag: ChangeTag::Improved,
            en,
            vi,
            prs: &[],
        }
    }

    const fn fixed(en: &'static str, vi: &'static str) -> Self {
        Self {
            tag: ChangeTag::Fixed,
            en,
            vi,
            prs: &[],
        }
    }

    const fn security(en: &'static str, vi: &'static str) -> Self {
        Self {
            tag: ChangeTag::Security,
            en,
            vi,
            prs: &[],
        }
    }

    const fn prs(mut self, prs: &'static [u16]) -> Self {
        self.prs = prs;
        self
    }

    pub fn text(self, lang: Language) -> &'static str {
        match lang {
            Language::Vietnamese => self.vi,
            _ => self.en,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ReleaseNote {
    pub version: &'static str,
    pub short_label_en: &'static str,
    pub short_label_vi: &'static str,
    pub date: &'static str,
    pub title_en: &'static str,
    pub title_vi: &'static str,
    pub summary_en: &'static str,
    pub summary_vi: &'static str,
    pub items: &'static [ChangeItem],
}

impl ReleaseNote {
    pub fn short_label(self, lang: Language) -> &'static str {
        match lang {
            Language::Vietnamese => self.short_label_vi,
            _ => self.short_label_en,
        }
    }

    pub fn title(self, lang: Language) -> &'static str {
        match lang {
            Language::Vietnamese => self.title_vi,
            _ => self.title_en,
        }
    }

    pub fn summary(self, lang: Language) -> &'static str {
        match lang {
            Language::Vietnamese => self.summary_vi,
            _ => self.summary_en,
        }
    }
}

const V1_9_1_ITEMS: &[ChangeItem] = &[
    ChangeItem::new(
        "Opt-in Linux CPU software renderer (--software / Settings) with low-CPU pacing and OpenGL fallback",
        "Trình kết xuất phần mềm CPU tùy chọn trên Linux (--software / Cài đặt) tiết kiệm RAM, tự dự phòng OpenGL",
    )
    .prs(&[123]),
    ChangeItem::new(
        "Opt-in native track-change notifications on Linux, Windows and macOS",
        "Thông báo đổi bài gốc của hệ điều hành (tùy chọn) trên Linux, Windows và macOS",
    )
    .prs(&[118]),
    ChangeItem::new(
        "Track play counts in List, Grid and Wave views, plus close-action dialog",
        "Hiển thị lượt nghe bài hát ở List/Grid/Wave và hộp thoại chọn hành động khi đóng cửa sổ",
    )
    .prs(&[122]),
    ChangeItem::improved(
        "1 fps static playback wakeups, faster bounded DLNA discovery and zero-clone backdrop upload",
        "Giảm nhịp phát tĩnh xuống 1 fps, quét loa DLNA song song nhanh hơn và bỏ clone đệm nền",
    )
    .prs(&[125]),
    ChangeItem::improved(
        "Lower Queue and Likes memory usage with artwork, progress, history and lyrics fixes",
        "Giảm RAM cho Hàng đợi và Yêu thích cùng các bản sửa ảnh bìa, tiến độ, lịch sử và lời bài hát",
    )
    .prs(&[108]),
    ChangeItem::improved(
        "Upgraded Linux tray (ksni 0.4), Secret Service (zbus 6.9) and tokio 1.55 with fewer dependencies",
        "Nâng cấp tray Linux (ksni 0.4), Secret Service (zbus 6.9) và tokio 1.55, giảm gói phụ thuộc",
    )
    .prs(&[117]),
    ChangeItem::fixed(
        "Removed stuttering equalizer bars in track rows and fixed bookmark limits and dedup",
        "Bỏ thanh nhảy giật ở hàng bài hát, sửa giới hạn dung lượng và trùng lặp dấu trang",
    )
    .prs(&[115, 122]),
    ChangeItem::fixed(
        "Cast stale .part cleanup, 0-byte stall timeout, async prefetch offload and Windows taskbar COM lifecycle",
        "Dọn tệp .part Cast mồ côi, ngắt treo 0-byte, tách I/O prefetch bất đồng bộ và ổn định COM Taskbar Windows",
    )
    .prs(&[124]),
    ChangeItem::security(
        "Wipe token input undo history, revoke prior session on account switch, strip error URLs and cap streams at 512 MiB",
        "Xóa lịch sử hoàn tác ô token, thu hồi phiên cũ khi đổi tài khoản, ẩn URL lỗi mạng và giới hạn stream 512 MiB",
    )
    .prs(&[124]),
    ChangeItem::security(
        "Isolate Portable secrets.key, verify Discord Unix IPC peer UID and tighten audio cache permissions",
        "Cô lập secrets.key bản Portable, xác thực UID tiến trình Discord IPC và siết quyền 0600/0700 bộ đệm âm thanh",
    )
    .prs(&[124]),
];

const V1_9_0_ITEMS: &[ChangeItem] = &[
    ChangeItem::new(
        "Smart lyrics engine (LRCLIB v2, NetEase, optional LyricsPlus)",
        "Công cụ lấy lời thông minh (LRCLIB v2, NetEase, LyricsPlus tùy chọn)",
    )
    .prs(&[62, 67, 85]),
    ChangeItem::new(
        "Duet lyrics on left and right, with backing vocals",
        "Lời song ca trái/phải, có giọng bè",
    )
    .prs(&[87, 88, 97]),
    ChangeItem::new(
        "Lyrics style presets in Settings",
        "Kiểu hiển thị lời trong Cài đặt",
    )
    .prs(&[89, 94, 96]),
    ChangeItem::new("Bass Boost and Space Reverb", "Bass Boost và Space Reverb").prs(&[55, 56]),
    ChangeItem::new(
        "Polyphase resampler and limiter polish",
        "Bộ lấy mẫu lại polyphase và limiter mượt hơn",
    )
    .prs(&[58]),
    ChangeItem::new(
        "Same storage for Setup and Portable, one-click reset",
        "Lưu trữ chung cho Setup và Portable, đặt lại một chạm",
    )
    .prs(&[60]),
    ChangeItem::new(
        "Opt-out switches for crash log and play history sync",
        "Công tắc tắt ghi crash log và đồng bộ lịch sử nghe",
    )
    .prs(&[91]),
    ChangeItem::new(
        "Living Mesh backdrop and on.soundcloud.com links",
        "Nền Living Mesh và link on.soundcloud.com",
    )
    .prs(&[53]),
    ChangeItem::new(
        "Seek bar hover time and 256-bar waveform",
        "Hiện thời gian khi rê thanh tua và waveform 256 cột",
    )
    .prs(&[51, 66]),
    ChangeItem::new(
        "Shuffle restore, MPRIS Raise and Ctrl+L",
        "Khôi phục shuffle, MPRIS Raise và Ctrl+L",
    )
    .prs(&[70]),
    ChangeItem::new(
        "Smart manual queue and Miniplayer lyrics",
        "Hàng đợi thủ công thông minh và lời trong Miniplayer",
    )
    .prs(&[69]),
    ChangeItem::new("Per-artist clickable links", "Bấm riêng từng nghệ sĩ").prs(&[79]),
    ChangeItem::improved(
        "Redesigned Settings and Changelog",
        "Làm lại Cài đặt và Changelog",
    )
    .prs(&[92]),
    ChangeItem::improved(
        "Lower RAM in Tray and when idle",
        "Giảm RAM khi ở Tray và lúc rảnh",
    )
    .prs(&[81, 83, 84, 86]),
    ChangeItem::improved(
        "Smoother Sidebar and GPU pacing",
        "Sidebar và nhịp GPU mượt hơn",
    )
    .prs(&[63, 64, 71, 73, 74]),
    ChangeItem::improved(
        "Lower audio CPU and safer seeking",
        "Giảm CPU âm thanh và tua an toàn hơn",
    )
    .prs(&[72, 76, 77, 78]),
    ChangeItem::improved(
        "Smaller build, dead code removed",
        "Bản build nhỏ hơn, bỏ code thừa",
    )
    .prs(&[95]),
    ChangeItem::fixed(
        "Wayland tray freeze on KDE Plasma",
        "Treo tray Wayland trên KDE Plasma",
    )
    .prs(&[82]),
    ChangeItem::fixed(
        "DSP clipping and Bass Boost overshoot",
        "Vỡ tiếng DSP và Bass Boost quá đà",
    )
    .prs(&[75]),
    ChangeItem::fixed(
        "Windows 7.1 output, touchpad scroll and multi-monitor DPI",
        "Âm thanh 7.1 trên Windows, cuộn touchpad và DPI nhiều màn hình",
    )
    .prs(&[68]),
    ChangeItem::fixed(
        "Per-user installer on OneDrive paths",
        "Bộ cài per-user trên đường dẫn OneDrive",
    )
    .prs(&[59]),
    ChangeItem::fixed(
        "Lyrics sync, duet scale and credit lines",
        "Lời lệch nhịp, co giãn song ca và dòng credit",
    )
    .prs(&[96, 97]),
    ChangeItem::security(
        "Fewer dependencies (urlencoding, reqwest json removed)",
        "Ít thư viện hơn (bỏ urlencoding, reqwest json)",
    )
    .prs(&[95]),
    ChangeItem::security(
        "Crash log and play history reporting can be turned off",
        "Có thể tắt ghi crash log và báo lịch sử nghe",
    )
    .prs(&[91]),
];

const RC3_ITEMS: &[ChangeItem] = &[
    ChangeItem::new(
        "Real OpenGL Liquid Glass GLSL shader (Dual Kawase blur, lens refraction, Fresnel rim highlights) exclusively on floating chrome (Player Capsule, Sidebar, Queue Drawer, Popovers, Miniplayer) with automatic 2D fallback.",
        "Shader kính lỏng OpenGL thật (làm mờ Dual Kawase, khúc xạ thấu kính, viền sáng Fresnel) cho các lớp nổi (Thanh nhạc, Sidebar, Hàng đợi, Popover, Miniplayer) kèm tự động dự phòng 2D.",
    ),
    ChangeItem::new(
        "Apple Music Living Light 32x32 fluid cover shader in Now Playing (Cover Focus, Lyrics & Queue) using 4 KB VRAM and zero extra FBOs.",
        "Nền ánh sáng động kiểu Apple Music (32x32 từ ảnh bìa) trong Now Playing (Cover Focus, Lời bài hát, Hàng đợi), chỉ tốn 4 KB VRAM và 0 FBO phụ.",
    ),
    ChangeItem::new(
        "Giant Apple Music-style Synced & Word-by-Word Karaoke Lyrics across 4 sources (LRCLib, NetEase, Lyrist, Lyrics.ovh) with 60fps pacing, 12s bounded lookup timeout, instant abort on skip/hide, and per-track sync offset.",
        "Lời bài hát phóng lớn kiểu Apple Music kèm chế độ Karaoke chạy từng chữ từ 4 nguồn (LRCLib, NetEase, Lyrist, Lyrics.ovh), cuộn mượt 60fps, giới hạn timeout 12 giây, hủy tìm ngay khi chuyển bài/ẩn cửa sổ và chỉnh độ lệch giây theo bài.",
    ),
    ChangeItem::new(
        "3 new themes (9 total): Apple Pearl Light, Apple Music Velvet, and Deezer Dark, plus macOS-inspired Settings with clear RAM impact guidance.",
        "Thêm 3 chủ đề mới (tổng 9 theme): Apple Pearl Sáng, Apple Music Nhung tối và Deezer Đậm sắc nét, cùng trang Cài đặt mới gọn gàng kèm ghi chú mức RAM.",
    ),
    ChangeItem::new(
        "In-app What's New, complete release history, and Old-vs-New version comparison modal (zero runtime heap RAM).",
        "Mục Có gì mới, lịch sử đầy đủ các bản cũ và công cụ so sánh Bản cũ vs Bản mới ngay trong app (0 KB RAM heap khi đóng).",
    ),
    ChangeItem::improved(
        "Critically-damped spring physics across Sidebar collapse, shared-element Now Playing cover zoom docking cleanly into the Player Bar avatar, segmented tabs, and overlays.",
        "Chuyển động lò xo mượt khi đóng mở Sidebar, thu phóng ảnh bìa Now Playing khớp đúng avatar trên thanh nhạc, thanh chuyển tab và các cửa sổ nổi.",
    ),
    ChangeItem::improved(
        "Standard Material 2D on content & Wave cards (-33% to 50% GPU load), full GPU/VRAM and idle cache release in Tray and Now Playing, plus safer OpenGL context restore guards.",
        "Chuyển thẻ nội dung và Wave sang Standard Material 2D (giảm 33-50% tải GPU), xả sạch VRAM/cache nhàn rỗi khi ẩn Tray và vào Now Playing, cùng lớp bảo vệ khôi phục ngữ cảnh OpenGL an toàn hơn.",
    ),
    ChangeItem::fixed(
        "Lower System Tray and minimized Taskbar background playback RAM by sleeping GPU/font atlases cleanly, keeping Tray updates headless, and dropping stale caches without starving audio (#48).",
        "Giảm đáng kể RAM khi phát nhạc nền ở System Tray và lúc thu nhỏ Taskbar bằng cách giải phóng font atlas/GPU khi ngủ, giữ cập nhật Tray nhẹ nhàng và dọn cache cũ mà không làm gián đoạn âm thanh (#48).",
    ),
];

/// Complete compile-time release history ordered newest (`0`) to oldest (`len - 1`).
pub const RELEASES: &[ReleaseNote] = &[
    ReleaseNote {
        version: CHANGELOG_HEAD_ID,
        short_label_en: "v1.9.1 (Latest)",
        short_label_vi: "v1.9.1 (Mới nhất)",
        date: "2026-12-29",
        title_en: "v1.9.1 — Linux Software Renderer, Notifications & Hardening",
        title_vi: "v1.9.1 — Kết xuất phần mềm Linux, Thông báo & Gia cố bảo mật",
        summary_en: "Optional Linux CPU software renderer for lower RAM, native track notifications, play counts, close-action dialog, faster DLNA discovery and security hardening.",
        summary_vi: "Trình kết xuất phần mềm CPU tùy chọn trên Linux giúp giảm RAM, thông báo đổi bài gốc, lượt nghe bài hát, hộp thoại đóng cửa sổ, quét DLNA nhanh hơn và gia cố bảo mật.",
        items: V1_9_1_ITEMS,
    },
    ReleaseNote {
        version: "1.9.0",
        short_label_en: "v1.9.0",
        short_label_vi: "v1.9.0",
        date: "2026-12-27",
        title_en: "v1.9.0 Stable",
        title_vi: "Bản chính thức v1.9.0",
        summary_en: "Duet lyrics, new audio effects, redesigned Settings, lower idle RAM and new privacy switches.",
        summary_vi: "Lời song ca, hiệu ứng âm thanh mới, Cài đặt làm lại, ít RAM hơn khi rảnh và thêm công tắc riêng tư.",
        items: V1_9_0_ITEMS,
    },
    ReleaseNote {
        version: "1.9.0-rc.3",
        short_label_en: "v1.9.0-rc.3",
        short_label_vi: "v1.9.0-rc.3",
        date: "2026-12-18",
        title_en: "Liquid Glass, Living Light, Karaoke Lyrics & Lower Background RAM",
        title_vi: "Liquid Glass, Nền Ánh Sáng, Karaoke & Tối ưu RAM nền",
        summary_en: "Real OpenGL Liquid Glass refraction on floating controls, vivid 32x32 cover-fluid Living Light in Now Playing, giant word-by-word Karaoke lyrics across 4 sources with responsive cancellation, and even lower open and background playback RAM.",
        summary_vi: "Kính lỏng OpenGL thật trên các thanh nổi, nền ánh sáng động 32x32 từ ảnh bìa trong Now Playing, lời Karaoke từng chữ từ 4 nguồn kèm hủy tác vụ mượt mà, và mức ăn RAM khi mở lẫn phát nhạc nền thấp hơn trước.",
        items: RC3_ITEMS,
    },
    ReleaseNote {
        version: "1.9.0-rc.2",
        short_label_en: "v1.9.0-rc.2",
        short_label_vi: "v1.9.0-rc.2",
        date: "2026-12-16",
        title_en: "Infinite Likes, Go+ Auto-Skip & Windows Taskbar Controls",
        title_vi: "Cuộn vô hạn Yêu thích, Tự bỏ qua Go+ & Nút Taskbar Windows",
        summary_en: "Seamless Liked Tracks browsing, resilient Shuffle playback, native Windows Taskbar hover controls, smart Miniplayer docking, and bulletproof System Tray restore.",
        summary_vi: "Cuộn vô hạn danh sách Yêu thích, tự bỏ qua bài Go+ lỗi khi phát ngẫu nhiên, nút điều khiển trên Taskbar Windows, nhớ vị trí Miniplayer và sửa triệt để lỗi khôi phục từ Tray.",
        items: &[
            ChangeItem::new(
                "Automatic Infinite Scroll for Liked Tracks across List, Grid, and Wave layouts with single-flight deduplication and fallback Load More button.",
                "Tự động tải tiếp (Infinite Scroll) cho mục Yêu thích ở cả 3 chế độ List, Grid và Wave, chống gửi trùng request và giữ nút tải thêm dự phòng.",
            ),
            ChangeItem::new(
                "Automatic Go+ / unplayable track skipping during Shuffle and Auto-advance with a bounded loop guard.",
                "Tự động nhảy qua bài Go+ không phát được khi Shuffle / chuyển bài tự động (kèm bộ đếm chặn vòng lặp vô hạn).",
            ),
            ChangeItem::new(
                "Native Windows Taskbar Thumbnail media buttons (Previous / Play-Pause / Next) with live Play/Pause icon updates.",
                "Thêm 3 nút điều khiển nhạc (Trước / Phát-Dừng / Tiếp) trực tiếp trên khung xem trước Taskbar Windows, tự đổi icon Phát/Tạm dừng.",
            ),
            ChangeItem::improved(
                "Miniplayer auto-docks to bottom-right work area on first open, remembers custom drag position, and restores full main window geometry and Maximized state.",
                "Miniplayer tự đặt gọn góc dưới bên phải lần đầu, ghi nhớ vị trí bạn kéo và khôi phục nguyên vẹn kích thước/vị trí/phóng to của cửa sổ chính khi thoát.",
            ),
            ChangeItem::fixed(
                "Reliable System Tray window restore without double-click bounce or frameless window style loss.",
                "Sửa triệt để lỗi ẩn xuống khay hệ thống (System Tray) không mở lại được giao diện và loại bỏ hiện tượng giật nháy khi bấm đúp.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.9.0-rc.1",
        short_label_en: "v1.9.0-rc.1",
        short_label_vi: "v1.9.0-rc.1",
        date: "2026-12-15",
        title_en: "Personalized Discover, Wave Layout & Track Bookmarks",
        title_vi: "Khám phá cá nhân hóa, Giao diện Sóng âm & Mốc đánh dấu",
        summary_en: "Multi-shelf Made For You mixes, Dual-Auth Web Boost, real SoundCloud audio waveforms, Track Bookmarks with A-B Loop, virtualized scrolling, and major security hardening.",
        summary_vi: "Khám phá Made For You nhiều kệ, chế độ tăng cường Web Boost, sóng âm thật từ SoundCloud, đánh dấu mốc nhạc + lặp A-B, cuộn ảo hóa và siết chặt bảo mật.",
        items: &[
            ChangeItem::new(
                "Personalized SoundCloud Discover shelves (Made For You / Mixed for You), modern Web JWT auth support, and optional Dual-Auth Web Boost.",
                "Trang Khám phá cá nhân hóa (Made For You / Mixed for You), hỗ trợ token JWT SoundCloud mới và tùy chọn ghép Dual-Auth Web Boost.",
            ),
            ChangeItem::new(
                "Global List / Grid / Wave layouts with lazy real SoundCloud waveforms (wave.sndcdn.com, ~3 KB LRU) and Artist Profile Reposts tab.",
                "Chuyển đổi toàn cục 3 kiểu hiển thị List / Grid / Wave với sóng âm thật (~3 KB LRU) và tab Reposts trong trang Nghệ sĩ.",
            ),
            ChangeItem::new(
                "Local Track Timestamp Bookmarks (bookmarks.json), right-drag seekbar A-B Loop, remove-from-any-list controls, and cross-device Play History sync.",
                "Đánh dấu mốc thời gian bài hát (bookmarks.json), kéo chuột phải trên thanh tua để lặp A-B, xóa bài khỏi mọi danh sách và đồng bộ lịch sử nghe.",
            ),
            ChangeItem::improved(
                "Virtualized track list rendering, unified neutral reqwest::Client + shared rustls config, and trimmed audio decoders.",
                "Ảo hóa danh sách dài (show_rows), hợp nhất HTTP client trung lập dùng chung rustls và tinh gọn bộ giải mã âm thanh.",
            ),
            ChangeItem::security(
                "Removed legacy browser cookie scanner completely (zero browser profile/DB access), added Build Provenance Attestations, VirusTotal scanning, CodeQL, Semgrep, and SPDX GPL-3.0-only.",
                "Gỡ bỏ hoàn toàn bộ quét cookie trình duyệt cũ, bổ sung chứng thực Build Provenance, quét VirusTotal, CodeQL, Semgrep và chuẩn giấy phép SPDX GPL-3.0-only.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.8.3",
        short_label_en: "v1.8.3",
        short_label_vi: "v1.8.3",
        date: "2026-12-10",
        title_en: "Motly Wrapped, Native Installers & Zero Fallback Hosts",
        title_vi: "Thẻ Motly Wrapped, Bộ cài chuẩn & Xóa mọi máy chủ phụ",
        summary_en: "Exportable local Motly Wrapped cards, per-user Windows installer, Linux .deb/.rpm packages, full playlist hydration, and strict OAuth host pinning.",
        summary_vi: "Xuất thẻ thống kê Motly Wrapped cục bộ, bộ cài Windows không cần quyền Admin, gói .deb/.rpm Linux, tải đủ toàn bộ playlist và khóa chặt host OAuth.",
        items: &[
            ChangeItem::new(
                "Local Motly Wrapped (1080x1350 PNG recap card), Windows per-user Inno Setup installer (no UAC), native Linux .deb/.rpm packages, and --verify-sha256 CLI.",
                "Thẻ tổng kết Motly Wrapped cục bộ (ảnh PNG 1080x1350), bộ cài Windows không cần UAC, gói .deb/.rpm Linux và lệnh --verify-sha256.",
            ),
            ChangeItem::improved(
                "Full playlist/album track hydration beyond SoundCloud's 5-track inline preview and lower open-window RAM spikes.",
                "Tải đầy đủ toàn bộ bài trong album/playlist (vượt giới hạn 5 bài mặc định của SoundCloud) và giảm đỉnh RAM khi mở cửa sổ.",
            ),
            ChangeItem::security(
                "Eliminated all third-party OAuth fallback hosts — browser OAuth connects strictly to motlysuana.org or your own self-hosted gateway.",
                "Loại bỏ hoàn toàn máy chủ OAuth dự phòng bên thứ ba — chỉ kết nối motlysuana.org hoặc gateway tự host do bạn chỉ định.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.8.2",
        short_label_en: "v1.8.2",
        short_label_vi: "v1.8.2",
        date: "2026-12-08",
        title_en: "Playback Resume, Following Feed & 6 Languages",
        title_vi: "Nhớ giây nghe dở, Dòng thời gian & 6 ngôn ngữ",
        summary_en: "YouTube-style per-track resume timestamps, on-demand Following Feed, 6 native UI languages with Arabic RTL support, and expired-session cleanup.",
        summary_vi: "Nhớ chính xác giây đang nghe cho từng bài, tab Đang theo dõi tải theo yêu cầu, 6 ngôn ngữ giao diện kèm chữ phải-sang-trái (RTL).",
        items: &[
            ChangeItem::new(
                "Playback Progress Resume (playback_progress.json, ~4.8 KB RAM cap) and on-demand Following Feed (uploads + reposts).",
                "Tự nhớ mốc giây nghe dở (playback_progress.json, ~4.8 KB RAM) và tab Đang theo dõi tải theo nhu cầu.",
            ),
            ChangeItem::new(
                "6 native UI languages (EN, VI, DE, RU, ES, zh-CN) plus Arabic RTL text shaping.",
                "Hỗ trợ 6 ngôn ngữ giao diện (Anh, Việt, Đức, Nga, Tây Ban Nha, Trung giản thể) và hiển thị chữ Ả Rập RTL.",
            ),
            ChangeItem::fixed(
                "Automatic cleanup of expired HTTP 401 OAuth credentials instead of repeating failed sign-in loops.",
                "Tự động dọn phiên OAuth hết hạn (HTTP 401) thay vì lặp lỗi đăng nhập mỗi lần mở app.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.8.1",
        short_label_en: "v1.8.1",
        short_label_vi: "v1.8.1",
        date: "2026-12-07",
        title_en: "Pure-Rust RAM Architecture & Playlist Importer",
        title_vi: "Tối ưu RAM thuần Rust & Nhập Playlist đa nền tảng",
        summary_en: "Major pure-Rust memory cuts via OS font mmap, YouTube/Spotify/Deezer/Apple playlist import, persistent local library cache, and Linux ChaCha20 fallback keystore.",
        summary_vi: "Cắt giảm RAM lớn bằng nạp font hệ thống mmap, nhập playlist từ YouTube/Spotify/Deezer/Apple Music, cache thư viện cục bộ và kho khóa dự phòng ChaCha20 trên Linux.",
        items: &[
            ChangeItem::new(
                "Public Playlist Importer (YouTube, YouTube Music, Spotify, Deezer, Apple Music, Tidal, Amazon, Resso) and persistent local history/library cache.",
                "Trình nhập Playlist công khai (YouTube, Spotify, Deezer, Apple Music, Tidal, Amazon, Resso) và lưu bộ đệm lịch sử/thư viện cục bộ.",
            ),
            ChangeItem::improved(
                "Read-only OS font mmap, disabled bundled default fonts, CJK font deduplication, leaner streaming disk cache, and macOS App Nap playback assertion.",
                "Nạp font hệ thống chỉ-đọc qua mmap, tắt font mặc định thừa, chống trùng font CJK, tinh gọn cache đĩa và giữ phát ổn định trước macOS App Nap.",
            ),
            ChangeItem::security(
                "Automatic ChaCha20-Poly1305 encrypted fallback keystore on Linux when no desktop Secret Service daemon is running.",
                "Tự động mã hóa token bằng ChaCha20-Poly1305 dự phòng trên Linux khi không có Secret Service.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.8.0",
        short_label_en: "v1.8.0",
        short_label_vi: "v1.8.0",
        date: "2026-12-06",
        title_en: "macOS Universal, Discord RPC & Performance Toggles",
        title_vi: "macOS Universal, Discord RPC & Công tắc Hiệu năng",
        summary_en: "Prebuilt Apple Silicon + Intel macOS builds, local IPC Discord Rich Presence, and modular feature toggles for low-spec PCs.",
        summary_vi: "Hỗ trợ macOS Universal (Apple Silicon + Intel), Discord Rich Presence qua IPC cục bộ và bộ công tắc hiệu năng tắt/bật từng tính năng.",
        items: &[
            ChangeItem::new(
                "Prebuilt macOS 11+ Universal (arm64 + x86_64) .dmg/.zip releases, Discord Rich Presence over local IPC, and modular Performance toggles.",
                "Bản phát hành macOS 11+ Universal (.dmg/.zip), Discord Rich Presence qua IPC cục bộ và mục Cài đặt Hiệu năng bật/tắt độc lập.",
            ),
            ChangeItem::improved(
                "PipeWire idle poll suppression on Linux and expanded AppImage runtime library bundling.",
                "Giảm thức CPU khi rảnh trên Linux PipeWire và hoàn thiện thư viện đóng gói trong AppImage.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.7.0-1.7.10",
        short_label_en: "v1.7.x",
        short_label_vi: "v1.7.x",
        date: "2026-12-04",
        title_en: "AutoMix, Wi-Fi Speakers, DPAPI & Linux AppImage",
        title_vi: "AutoMix BPM, Loa Wi-Fi, Mã hóa DPAPI & AppImage",
        summary_en: "Encrypted OS credential storage, Linux AppImage port, BPM AutoMix & Loudness Normalization, LAN Google Cast/DLNA streaming, and one-shot update checking.",
        summary_vi: "Mã hóa thông tin đăng nhập chuẩn hệ điều hành, bản Linux AppImage, hòa âm AutoMix & cân bằng âm lượng, phát loa Wi-Fi LAN và kiểm tra cập nhật 1 lần.",
        items: &[
            ChangeItem::new(
                "Linux x86_64 AppImage port, AutoMix / Crossfade / -14 dBFS Loudness Normalization, Google Cast & DLNA/UPnP LAN speakers, and one-shot GitHub update check.",
                "Bản Linux x86_64 AppImage, AutoMix / Crossfade / Cân bằng âm lượng -14 dBFS, phát loa Wi-Fi Google Cast / DLNA nội bộ và kiểm tra cập nhật 1 lần.",
            ),
            ChangeItem::security(
                "Windows DPAPI & Linux Secret Service token encryption plus hardened single-instance IPC lock.",
                "Mã hóa token bằng Windows DPAPI & Linux Secret Service cùng khóa chạy đơn tiến trình an toàn.",
            ),
        ],
    },
    ReleaseNote {
        version: "1.0.0-1.6.0",
        short_label_en: "v1.0-v1.6",
        short_label_vi: "v1.0-v1.6",
        date: "2026-12-02",
        title_en: "Pure-Rust Foundation, 10-Band EQ & 1-Click OAuth",
        title_vi: "Nền tảng thuần Rust, Equalizer 10 dải & OAuth 1 chạm",
        summary_en: "Initial pure-Rust SoundCloud desktop client with native audio DSP, zero-spin rendering, HLS AES-128 streaming, and 1-click browser OAuth.",
        summary_vi: "Phiên bản đầu tiên của ứng dụng SoundCloud thuần Rust với bộ xử lý EQ/Speed/Pitch, vẽ không lãng phí CPU, phát HLS AES-128 và đăng nhập OAuth 1 chạm.",
        items: &[ChangeItem::new(
            "Pure-Rust native desktop client (winit + glutin + egui_glow + rodio + rustls), 10-band Graphic EQ, WSOLA Speed/Pitch DSP, 1-click browser OAuth (motlysuana.org), and HLS AES-128 playback.",
            "Ứng dụng desktop thuần Rust (winit + glutin + egui_glow + rodio + rustls), Equalizer 10 dải, chỉnh Speed/Pitch WSOLA, OAuth 1 chạm và phát HLS AES-128.",
        )],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangelogTab {
    WhatsNew,
    Compare,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparePickerOpen {
    None,
    From,
    To,
}

/// Compact `Copy` state for the in-app Changelog modal (zero heap allocations).
#[derive(Debug, Clone, Copy)]
pub struct ChangelogModalState {
    pub tab: ChangelogTab,
    /// Older version index in [`RELEASES`] (higher index = older release).
    pub compare_from_idx: usize,
    /// Newer version index in [`RELEASES`] (lower index = newer release, `0` = Latest).
    pub compare_to_idx: usize,
    /// Inline expandable selector state inside the Compare tab (avoids egui Foreground z-order bugs).
    pub picker_open: ComparePickerOpen,
    /// Previously seen release index detected on startup after an update, if known.
    pub upgraded_from_idx: Option<usize>,
    /// True when opened automatically right after an upgrade.
    pub auto_opened_after_update: bool,
}

impl Default for ChangelogModalState {
    fn default() -> Self {
        Self {
            tab: ChangelogTab::WhatsNew,
            compare_from_idx: 1.min(RELEASES.len().saturating_sub(1)),
            compare_to_idx: 0,
            picker_open: ComparePickerOpen::None,
            upgraded_from_idx: None,
            auto_opened_after_update: false,
        }
    }
}

impl ChangelogModalState {
    /// Initializes modal state when opening automatically after an upgrade from `last_seen`.
    pub fn for_post_update(last_seen: Option<&str>) -> Self {
        let max_old = RELEASES.len().saturating_sub(1);
        let detected = last_seen.and_then(find_release_index_from_stamp);
        let compare_from_idx = match detected {
            Some(idx) if idx > 0 => idx.min(max_old),
            _ => 1.min(max_old),
        };
        Self {
            tab: ChangelogTab::WhatsNew,
            compare_from_idx,
            compare_to_idx: 0,
            picker_open: ComparePickerOpen::None,
            upgraded_from_idx: detected.filter(|&i| i > 0),
            auto_opened_after_update: true,
        }
    }

    /// Initializes modal state when opened manually from Settings -> About.
    pub fn for_manual_open(last_seen: Option<&str>) -> Self {
        let mut s = Self::for_post_update(last_seen);
        s.auto_opened_after_update = false;
        s
    }
}

/// Returns `true` when the What's New dialog should auto-open on startup.
pub fn should_auto_open_changelog(
    show_on_update: bool,
    last_seen_version: Option<&str>,
    is_demo: bool,
) -> bool {
    show_on_update && !is_demo && last_seen_version != Some(EFFECTIVE_RELEASE_STAMP)
}

/// Maps a persisted version string (raw like `"1.8.3"` / `"v1.9.0-rc.2"` or stamped like
/// `"1.9.0-rc.2@1.9.0-rc.3"`) to its index in [`RELEASES`].
pub fn find_release_index_from_stamp(raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (pkg_part, head_part) = match trimmed.split_once('@') {
        Some((pkg, head)) => (pkg.trim(), Some(head.trim())),
        None => (trimmed, None),
    };
    if let Some(head) = head_part {
        if let Some(idx) = RELEASES.iter().position(|r| r.version == head) {
            return Some(idx);
        }
    }
    let norm = pkg_part
        .strip_prefix('v')
        .or_else(|| pkg_part.strip_prefix('V'))
        .unwrap_or(pkg_part);
    if let Some(idx) = RELEASES.iter().position(|r| r.version == norm) {
        return Some(idx);
    }
    if norm.starts_with("1.7.") {
        return RELEASES.iter().position(|r| r.version == "1.7.0-1.7.10");
    }
    if norm.starts_with("1.0.")
        || norm.starts_with("1.1.")
        || norm.starts_with("1.2.")
        || norm.starts_with("1.3.")
        || norm.starts_with("1.4.")
        || norm.starts_with("1.5.")
        || norm.starts_with("1.6.")
    {
        return RELEASES.iter().position(|r| r.version == "1.0.0-1.6.0");
    }
    None
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DiffSummaryCounts {
    pub releases: usize,
    pub new_count: usize,
    pub improved_count: usize,
    pub fixed_count: usize,
    pub security_count: usize,
}

impl DiffSummaryCounts {
    pub fn count_for(self, tag: ChangeTag) -> usize {
        match tag {
            ChangeTag::New => self.new_count,
            ChangeTag::Improved => self.improved_count,
            ChangeTag::Fixed => self.fixed_count,
            ChangeTag::Security => self.security_count,
        }
    }
}

/// Computes aggregate diff counts across all releases strictly newer than `from_idx` up to and
/// including `to_idx` (where `to_idx < from_idx`).
pub fn summarize_changes_between(from_idx: usize, to_idx: usize) -> DiffSummaryCounts {
    let mut counts = DiffSummaryCounts::default();
    if to_idx >= from_idx || from_idx >= RELEASES.len() {
        return counts;
    }
    counts.releases = from_idx - to_idx;
    for rel in &RELEASES[to_idx..from_idx] {
        for item in rel.items {
            match item.tag {
                ChangeTag::New => counts.new_count += 1,
                ChangeTag::Improved => counts.improved_count += 1,
                ChangeTag::Fixed => counts.fixed_count += 1,
                ChangeTag::Security => counts.security_count += 1,
            }
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn releases_are_non_empty_unique_and_bilingual() {
        assert!(RELEASES.len() >= 8);
        let mut seen = HashSet::new();
        for rel in RELEASES {
            assert!(
                seen.insert(rel.version),
                "duplicate version entry: {}",
                rel.version
            );
            assert!(!rel.title_en.trim().is_empty());
            assert!(!rel.title_vi.trim().is_empty());
            assert!(!rel.summary_en.trim().is_empty());
            assert!(!rel.summary_vi.trim().is_empty());
            assert!(!rel.items.is_empty());
            for item in rel.items {
                assert!(!item.en.trim().is_empty());
                assert!(!item.vi.trim().is_empty());
            }
        }
    }

    #[test]
    fn stamp_resolution_matches_raw_prefixed_and_series_versions() {
        assert_eq!(
            find_release_index_from_stamp(EFFECTIVE_RELEASE_STAMP),
            Some(0)
        );
        assert_eq!(find_release_index_from_stamp("1.9.0"), Some(1));
        assert_eq!(find_release_index_from_stamp("1.9.0-rc.2"), Some(3));
        assert_eq!(find_release_index_from_stamp("v1.9.0-rc.2"), Some(3));
        assert_eq!(find_release_index_from_stamp("1.8.3"), Some(5));
        assert_eq!(find_release_index_from_stamp("1.7.9"), Some(9));
        assert_eq!(find_release_index_from_stamp("1.4.2"), Some(10));
        assert_eq!(find_release_index_from_stamp(""), None);
    }

    #[test]
    fn compare_summary_aggregates_versions_accurately() {
        let diff_one = summarize_changes_between(1, 0);
        assert_eq!(diff_one.releases, 1);
        assert_eq!(
            diff_one.new_count
                + diff_one.improved_count
                + diff_one.fixed_count
                + diff_one.security_count,
            RELEASES[0].items.len()
        );

        let diff_multi = summarize_changes_between(3, 0);
        assert_eq!(diff_multi.releases, 3);
        assert!(diff_multi.new_count > diff_one.new_count);
        assert!(diff_multi.security_count >= 1);

        assert_eq!(
            summarize_changes_between(2, 2),
            DiffSummaryCounts::default()
        );
        assert_eq!(
            summarize_changes_between(0, 2),
            DiffSummaryCounts::default()
        );
    }

    #[test]
    fn auto_open_respects_dont_show_again_and_demo_mode() {
        assert!(should_auto_open_changelog(true, None, false));
        assert!(should_auto_open_changelog(true, Some("1.9.0-rc.3"), false));
        assert!(!should_auto_open_changelog(
            true,
            Some(EFFECTIVE_RELEASE_STAMP),
            false
        ));
        assert!(!should_auto_open_changelog(false, None, false));
        assert!(!should_auto_open_changelog(true, None, true));
    }
}
