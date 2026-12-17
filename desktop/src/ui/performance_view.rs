// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Apple System Settings-style Performance & Resource Manager:
//! - 3 1-click Profiles (Ultra-Lite, Balanced, Full Liquid Glass) with realistic RAM targets.
//! - Clear color-coded RAM/CPU impact badges on EVERY single toggle so users know at a glance
//!   which switches genuinely reduce memory (-10~40 MB) vs. CPU-only DSP vs. minimal (<0.5 MB).
//! - Every toggle takes effect immediately, releases buffers, and persists cleanly.

use egui::{pos2, vec2, Color32, CornerRadius, CursorIcon, Sense, Stroke, StrokeKind, Ui};

use crate::config::{AppConfig, ArtworkMode};
use crate::i18n::{perf_custom_status_label, tr, Language};
use crate::ui::icons::{paint_lucide, LUCIDE_CHECK};
use crate::ui::settings_view::{
    render_gpu_fallback_hint, section_card, setting_toggle_row_badged, SettingsAction,
};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, is_light_theme, regular, semibold, ui_text_muted,
    ui_text_primary, ui_text_secondary, with_alpha, AMBER_PREVIEW, GREEN_GO,
};
use crate::ui::widgets::{card_divider, chip_toggle};

const SKY_CPU: Color32 = Color32::from_rgb(56, 189, 248);

#[derive(Clone, Copy)]
enum ImpactTier {
    HighRam,
    MediumGpuRam,
    CpuOnly,
    Minimal,
}

impl ImpactTier {
    fn color(self) -> Color32 {
        match self {
            Self::HighRam => GREEN_GO,
            Self::MediumGpuRam => AMBER_PREVIEW,
            Self::CpuOnly => SKY_CPU,
            Self::Minimal => ui_text_muted(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn badged_feature_switch_row(
    ui: &mut Ui,
    action: &mut SettingsAction,
    id_salt: &str,
    title: &str,
    subtitle: &str,
    impact_label: &str,
    tier: ImpactTier,
    value: &mut bool,
    accent: Color32,
) {
    if setting_toggle_row_badged(
        ui,
        id_salt,
        title,
        subtitle,
        Some((impact_label, tier.color())),
        value,
        accent,
    ) {
        action.features_changed = true;
        action.trim_ram_now = !*value;
        action.config_changed = true;
    }
}

fn apply_balanced_profile(config: &mut AppConfig) {
    config.restore_all_features();
    config.artwork_mode = ArtworkMode::NowPlayingOnly;
    config.enable_backdrop_effects = false;
    config.enable_liquid_glass_shader = false;
    config.enable_cjk_fonts = false;
    config.enable_following_feed = false;
    config.enable_wifi_cast = false;
    config.enable_discord_rpc = false;
}

fn is_balanced_profile(config: &AppConfig) -> bool {
    config.artwork_mode == ArtworkMode::NowPlayingOnly
        && !config.enable_backdrop_effects
        && !config.enable_liquid_glass_shader
        && !config.enable_cjk_fonts
        && !config.enable_following_feed
        && !config.enable_wifi_cast
        && !config.enable_discord_rpc
        && config.enable_eq
        && config.enable_transitions
        && config.enable_lyrics
        && config.enable_discover
}

pub fn render_performance_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let s = tr(lang);

    // ── Card 1: 3 Quick Profiles + Honest RAM Overview ───────────────────────
    section_card(ui, s.perf_mode_title, s.perf_mode_sub, |ui| {
        let disabled_cnt = config.disabled_feature_count();
        let (status_text, status_col) = if config.is_ultra_lite() {
            (s.perf_status_lite.to_string(), GREEN_GO)
        } else if is_balanced_profile(config) {
            (
                match lang {
                    Language::Vietnamese => "Cân bằng (~25–38 MB RAM)",
                    Language::German => "Ausgewogen (~25–38 MB RAM)",
                    Language::Russian => "Сбалансированный (~25–38 МБ ОЗУ)",
                    Language::Spanish => "Equilibrado (~25–38 MB RAM)",
                    Language::ChineseSimplified => "均衡模式（约 25–38 MB 内存）",
                    Language::English => "Balanced (~25–38 MB RAM)",
                }
                .to_string(),
                SKY_CPU,
            )
        } else if disabled_cnt == 0 {
            (s.perf_status_full.to_string(), accent)
        } else {
            (perf_custom_status_label(lang, disabled_cnt), accent)
        };

        let tray_note = match lang {
            Language::Vietnamese => {
                "Thu nhỏ xuống khay hệ thống (Tray) luôn tự xả tài nguyên đồ họa về ~2–8 MB RAM ở mọi chế độ."
            }
            Language::German => {
                "Im System-Tray werden Grafikressourcen in jedem Modus automatisch auf ~2–8 MB RAM freigegeben."
            }
            Language::Russian => {
                "При сворачивании в трей графические ресурсы автоматически освобождаются до ~2–8 МБ ОЗУ в любом режиме."
            }
            Language::Spanish => {
                "En la bandeja del sistema los recursos gráficos se liberan automáticamente a ~2–8 MB RAM en cualquier modo."
            }
            Language::ChineseSimplified => {
                "无论哪种模式，最小化到托盘都会自动释放图形资源至约 2–8 MB 内存。"
            }
            Language::English => {
                "Minimizing to System Tray automatically frees graphics resources down to ~2–8 MB RAM in every mode."
            }
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
            let g = ui
                .painter()
                .layout_no_wrap(status_text, semibold(11.5), status_col);
            let (badge_rect, _) =
                ui.allocate_exact_size(vec2(g.size().x + 20.0, 24.0), Sense::hover());
            ui.painter().rect_filled(
                badge_rect,
                CornerRadius::same(12),
                with_alpha(status_col, 0.16),
            );
            ui.painter().galley(
                pos2(badge_rect.left() + 10.0, badge_rect.center().y - g.size().y * 0.5),
                g,
                status_col,
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tray_note)
                        .font(regular(11.5))
                        .color(ui_text_muted()),
                )
                .wrap(),
            );
        });

        ui.add_space(12.0);

        let gap = 10.0;
        let avail = ui.available_width().max(260.0);
        let cols: usize = if avail >= 580.0 { 3 } else { 1 };
        let card_w = ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(170.0);

        let profiles = [
            (
                "prof_lite",
                match lang {
                    Language::Vietnamese => "Siêu nhẹ (Ultra-Lite)",
                    Language::ChineseSimplified => "超轻量模式",
                    _ => "Ultra-Lite",
                },
                "~15–25 MB RAM",
                match lang {
                    Language::Vietnamese => "Tắt ảnh bìa, kính lỏng, nền động & module phụ.",
                    Language::ChineseSimplified => "关闭封面、液态玻璃、动态背景与附加模块。",
                    _ => "Disables artwork, glass shader, backdrop & add-ons.",
                },
                s.perf_enable_ultra_lite,
                GREEN_GO,
                config.is_ultra_lite(),
                0u8,
            ),
            (
                "prof_balanced",
                match lang {
                    Language::Vietnamese => "Cân bằng (Khuyên dùng)",
                    Language::German => "Ausgewogen",
                    Language::Russian => "Сбалансированный",
                    Language::Spanish => "Equilibrado",
                    Language::ChineseSimplified => "均衡模式",
                    Language::English => "Balanced",
                },
                "~25–38 MB RAM",
                match lang {
                    Language::Vietnamese => "Giữ ảnh bìa bài đang phát, EQ, Lyrics; tắt GPU nặng.",
                    Language::ChineseSimplified => "保留当前封面、EQ 和歌词，关闭高开销特效。",
                    _ => "Now Playing cover, EQ & Lyrics; drops heavy GPU/feeds.",
                },
                "",
                SKY_CPU,
                is_balanced_profile(config),
                1u8,
            ),
            (
                "prof_full",
                match lang {
                    Language::Vietnamese => "Đầy đủ Liquid Glass",
                    Language::ChineseSimplified => "完整 Liquid Glass",
                    _ => "Full Liquid Glass",
                },
                "~45–65 MB RAM",
                match lang {
                    Language::Vietnamese => "Bật toàn bộ kính lỏng GLSL, nền động & đủ 18 tính năng.",
                    Language::ChineseSimplified => "启用完整 GLSL 液态玻璃、动态背景与全部功能。",
                    _ => "All 18 features, full artwork & Real Liquid Glass GLSL.",
                },
                s.perf_restore_defaults,
                accent,
                disabled_cnt == 0,
                2u8,
            ),
        ];

        let mut picked = None;
        if cols == 3 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (id_s, title, ram_lbl, desc, tip, col, active, idx) in profiles {
                    if profile_preset_card(ui, id_s, title, ram_lbl, desc, tip, col, active, card_w) {
                        picked = Some(idx);
                    }
                }
            });
        } else {
            for (id_s, title, ram_lbl, desc, tip, col, active, idx) in profiles {
                if profile_preset_card(ui, id_s, title, ram_lbl, desc, tip, col, active, card_w) {
                    picked = Some(idx);
                }
                ui.add_space(8.0);
            }
        }

        if let Some(idx) = picked {
            match idx {
                0 => {
                    config.apply_ultra_lite();
                    action.features_changed = true;
                    action.trim_ram_now = true;
                    action.ultra_lite_toast = true;
                    action.config_changed = true;
                }
                1 => {
                    apply_balanced_profile(config);
                    action.features_changed = true;
                    action.trim_ram_now = true;
                    action.config_changed = true;
                }
                _ => {
                    config.restore_all_features();
                    action.features_changed = true;
                    action.features_restored_toast = true;
                    action.config_changed = true;
                }
            }
        }

        ui.add_space(10.0);
        // Compact color-coded legend explaining impact tiers honestly
        let legend = match lang {
            Language::Vietnamese => [
                ("● Giảm RAM mạnh (-10~40 MB)", GREEN_GO),
                ("● Giảm vừa RAM / GPU", AMBER_PREVIEW),
                ("● Chỉ CPU DSP (~0 MB RAM)", SKY_CPU),
                ("● Ít tác dụng RAM (<0.5 MB · chủ yếu gọn UI)", ui_text_muted()),
            ],
            Language::ChineseSimplified => [
                ("● 显著省内存 (-10~40 MB)", GREEN_GO),
                ("● 中等 RAM/GPU 优化", AMBER_PREVIEW),
                ("● 仅音频 CPU (~0 MB 内存)", SKY_CPU),
                ("● 几乎不省内存 (<0.5 MB · 主要精简界面)", ui_text_muted()),
            ],
            _ => [
                ("● High RAM savings (-10~40 MB)", GREEN_GO),
                ("● Medium RAM / GPU", AMBER_PREVIEW),
                ("● Audio CPU only (~0 MB RAM)", SKY_CPU),
                ("● Minimal RAM effect (<0.5 MB · mostly UI cleanup)", ui_text_muted()),
            ],
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 4.0);
            for (txt, col) in legend {
                ui.label(egui::RichText::new(txt).font(semibold(11.0)).color(col));
            }
        });
    });

    // ── Card 2: Graphics, Artwork & Fonts (Highest Real RAM/VRAM Impact) ─────
    section_card(ui, s.perf_visual_card_title, s.perf_visual_card_sub, |ui| {
        let art_badge = match lang {
            Language::Vietnamese => "Giảm RAM mạnh: -8 ~ -35 MB",
            Language::ChineseSimplified => "显著省内存：-8 ~ -35 MB",
            _ => "High RAM impact: -8 ~ -35 MB",
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            ui.label(
                egui::RichText::new(s.perf_artwork_title)
                    .font(semibold(13.5))
                    .color(ui_text_primary()),
            );
            let g = ui
                .painter()
                .layout_no_wrap(art_badge.to_string(), semibold(10.5), GREEN_GO);
            let (br, _) = ui.allocate_exact_size(vec2(g.size().x + 14.0, 19.0), Sense::hover());
            ui.painter()
                .rect_filled(br, CornerRadius::same(10), with_alpha(GREEN_GO, 0.14));
            ui.painter().rect_stroke(
                br,
                CornerRadius::same(10),
                Stroke::new(1.0_f32, with_alpha(GREEN_GO, 0.30)),
                StrokeKind::Inside,
            );
            ui.painter().galley(br.center() - g.size() * 0.5, g, GREEN_GO);
        });
        ui.add_space(2.0);
        let art_extra = match lang {
            Language::Vietnamese => {
                "Chỉ bài đang phát giảm ~8–25 MB RAM/VRAM; Tắt hẳn ảnh bìa giảm ~15–35 MB (hiệu quả nhất)."
            }
            Language::ChineseSimplified => {
                "仅保留当前封面约省 8–25 MB；完全关闭约省 15–35 MB（最明显）。"
            }
            _ => {
                "Now Playing Only saves ~8–25 MB RAM/VRAM; Off saves ~15–35 MB (biggest impact)."
            }
        };
        let art_detail = format!("{} {}", s.perf_artwork_sub, art_extra);
        ui.add(
            egui::Label::new(
                egui::RichText::new(art_detail)
                    .font(regular(12.0))
                    .color(ui_text_secondary()),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            for mode in ArtworkMode::ALL {
                if chip_toggle(ui, mode.label(lang), config.artwork_mode == mode, accent).clicked()
                    && config.artwork_mode != mode
                {
                    config.artwork_mode = mode;
                    action.features_changed = true;
                    action.trim_ram_now = mode != ArtworkMode::Full;
                    action.config_changed = true;
                }
            }
        });

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_cjk_fonts",
            s.perf_cjk_title,
            s.perf_cjk_sub,
            match lang {
                Language::Vietnamese => "Giảm mạnh: -15 ~ -40 MB khi có CJK",
                Language::ChineseSimplified => "显著省内存：加载 CJK 时省 15–40 MB",
                _ => "High: -15 ~ -40 MB when CJK loaded",
            },
            ImpactTier::HighRam,
            &mut config.enable_cjk_fonts,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_liquid_glass_shader",
            s.perf_liquid_glass_title,
            s.perf_liquid_glass_sub,
            match lang {
                Language::Vietnamese => "Giảm vừa: ~2.6 MB VRAM + nhẹ GPU",
                Language::ChineseSimplified => "中等：约省 2.6 MB 显存 + 降 GPU 负载",
                _ => "Medium: ~2.6 MB VRAM + lighter GPU",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_liquid_glass_shader,
            accent,
        );
        render_gpu_fallback_hint(ui, s.perf_liquid_glass_unsupported);

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_backdrop_effects",
            s.perf_backdrop_title,
            s.perf_backdrop_sub,
            match lang {
                Language::Vietnamese => "Giảm vừa: ~1–3 MB + giảm CPU nền động",
                Language::ChineseSimplified => "中等：约省 1–3 MB + 降动态背景 CPU",
                _ => "Medium: ~1–3 MB + lower redraw CPU",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_backdrop_effects,
            accent,
        );
    });

    // ── Card 3: Audio Processing Modules (Primarily Audio CPU, ~0 MB RAM) ────
    section_card(ui, s.perf_audio_card_title, s.perf_audio_card_sub, |ui| {
        badged_feature_switch_row(
            ui,
            action,
            "perf_transitions",
            s.perf_transitions_title,
            s.perf_transitions_sub,
            match lang {
                Language::Vietnamese => "Giảm vừa: ~2–6 MB lúc chuyển bài",
                Language::ChineseSimplified => "中等：切歌缓冲省 2–6 MB",
                _ => "Medium: ~2–6 MB during track transition",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_transitions,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_eq",
            s.perf_eq_title,
            s.perf_eq_sub,
            match lang {
                Language::Vietnamese => "Chỉ giảm CPU DSP · ~0 MB RAM",
                Language::ChineseSimplified => "仅省音频 CPU · ~0 MB 内存",
                _ => "CPU DSP only · ~0 MB RAM",
            },
            ImpactTier::CpuOnly,
            &mut config.enable_eq,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_speed_pitch",
            s.perf_speed_pitch_title,
            s.perf_speed_pitch_sub,
            match lang {
                Language::Vietnamese => "Chỉ giảm CPU DSP · ~0 MB RAM",
                Language::ChineseSimplified => "仅省音频 CPU · ~0 MB 内存",
                _ => "CPU DSP only · ~0 MB RAM",
            },
            ImpactTier::CpuOnly,
            &mut config.enable_speed_pitch,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_normalization",
            s.perf_norm_title,
            s.perf_norm_sub,
            match lang {
                Language::Vietnamese => "Ít tác dụng · ~0 MB RAM",
                Language::ChineseSimplified => "影响极微 · ~0 MB 内存",
                _ => "Minimal effect · ~0 MB RAM",
            },
            ImpactTier::Minimal,
            &mut config.enable_normalization,
            accent,
        );
    });

    // ── Card 4: Optional App Modules (Honest RAM vs UI-Cleanup Breakdown) ────
    section_card(ui, s.perf_modules_card_title, s.perf_modules_card_sub, |ui| {
        badged_feature_switch_row(
            ui,
            action,
            "perf_discover",
            s.perf_discover_title,
            s.perf_discover_sub,
            match lang {
                Language::Vietnamese => "Giảm vừa: ~3–10 MB khi mở tab (tự xả khi rời tab)",
                Language::ChineseSimplified => "中等：打开页面时省 3–10 MB（离开自动释放）",
                _ => "Medium: ~3–10 MB while open (auto-freed on leave)",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_discover,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_following_feed",
            s.perf_following_title,
            s.perf_following_sub,
            match lang {
                Language::Vietnamese => "Giảm vừa: ~3–8 MB khi mở tab (tự xả khi rời tab)",
                Language::ChineseSimplified => "中等：打开动态时省 3–8 MB（离开自动释放）",
                _ => "Medium: ~3–8 MB while open (auto-freed on leave)",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_following_feed,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_wifi_cast",
            s.perf_wifi_cast_title,
            s.perf_wifi_cast_sub,
            match lang {
                Language::Vietnamese => "Nhẹ: ~1–2 MB + tắt quét mạng LAN",
                Language::ChineseSimplified => "轻度：约省 1–2 MB + 停用局域网扫描",
                _ => "Light: ~1–2 MB + no LAN sockets",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_wifi_cast,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_discord_rpc",
            s.perf_discord_title,
            s.perf_discord_sub,
            match lang {
                Language::Vietnamese => "Nhẹ: ~1–2 MB + tắt luồng nền IPC",
                Language::ChineseSimplified => "轻度：约省 1–2 MB + 停用后台 IPC",
                _ => "Light: ~1–2 MB + no background IPC",
            },
            ImpactTier::MediumGpuRam,
            &mut config.enable_discord_rpc,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_lyrics",
            s.perf_lyrics_title,
            s.perf_lyrics_sub,
            match lang {
                Language::Vietnamese => "Ít tác dụng RAM (< 0.5 MB · chỉ tải chữ khi mở)",
                Language::ChineseSimplified => "几乎不省内存（< 0.5 MB · 仅打开时加载文本）",
                _ => "Minimal RAM (< 0.5 MB · text-only on demand)",
            },
            ImpactTier::Minimal,
            &mut config.enable_lyrics,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_radio",
            s.perf_radio_title,
            s.perf_radio_sub,
            match lang {
                Language::Vietnamese => "Ít tác dụng RAM (< 0.5 MB · chỉ chạy khi bấm)",
                Language::ChineseSimplified => "几乎不省内存（< 0.5 MB · 仅点击时调用）",
                _ => "Minimal RAM (< 0.5 MB · on demand only)",
            },
            ImpactTier::Minimal,
            &mut config.enable_radio,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_playlist_import",
            s.perf_import_title,
            s.perf_import_sub,
            match lang {
                Language::Vietnamese => "Không giảm RAM lúc rảnh (~0 MB · chủ yếu gọn UI)",
                Language::ChineseSimplified => "空闲不占内存（~0 MB · 主要精简按钮）",
                _ => "No idle RAM cost (~0 MB · UI cleanup)",
            },
            ImpactTier::Minimal,
            &mut config.enable_playlist_import,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_playback_progress",
            s.perf_progress_title,
            s.perf_progress_sub,
            match lang {
                Language::Vietnamese => "Không đáng kể (< 0.2 MB · chủ yếu bỏ lưu vị trí)",
                Language::ChineseSimplified => "影响极微（< 0.2 MB · 仅停用进度保存）",
                _ => "Negligible (< 0.2 MB · disables resume save)",
            },
            ImpactTier::Minimal,
            &mut config.enable_playback_progress,
            accent,
        );

        card_divider(ui);

        badged_feature_switch_row(
            ui,
            action,
            "perf_bookmarks",
            s.perf_bookmarks_title,
            s.perf_bookmarks_sub,
            match lang {
                Language::Vietnamese => "Không đáng kể (< 0.1 MB · chỉ ẩn nút cho gọn)",
                Language::ChineseSimplified => "影响极微（< 0.1 MB · 仅隐藏按钮）",
                _ => "Negligible (< 0.1 MB · UI cleanup only)",
            },
            ImpactTier::Minimal,
            &mut config.enable_bookmarks,
            accent,
        );

        card_divider(ui);

        let perf_mini_title = crate::i18n::keys(s.perf_miniplayer_title);
        let perf_mini_sub = crate::i18n::keys(s.perf_miniplayer_sub);
        badged_feature_switch_row(
            ui,
            action,
            "perf_miniplayer",
            &perf_mini_title,
            &perf_mini_sub,
            match lang {
                Language::Vietnamese => "Không đáng kể (< 0.1 MB · chỉ ẩn nút Miniplayer)",
                Language::ChineseSimplified => "影响极微（< 0.1 MB · 仅隐藏迷你按钮）",
                _ => "Negligible (< 0.1 MB · hides button only)",
            },
            ImpactTier::Minimal,
            &mut config.enable_miniplayer,
            accent,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn profile_preset_card(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    ram_badge: &str,
    desc: &str,
    tooltip: &str,
    tint: Color32,
    active: bool,
    width: f32,
) -> bool {
    let card_h = 92.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, card_h), Sense::click());
    let mut resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if !tooltip.is_empty() {
        resp = resp.on_hover_text(tooltip);
    }
    let h = ease_out_cubic(anim_bool(
        ui.ctx(),
        egui::Id::new(("motly_perf_prof", id_salt)),
        resp.hovered(),
        0.12,
    ));

    let light_ui = is_light_theme();
    let fill = if active {
        with_alpha(tint, if light_ui { 0.13 } else { 0.18 })
    } else if light_ui {
        Color32::from_rgba_unmultiplied(255, 255, 255, (150.0 + 55.0 * h) as u8)
    } else {
        glass(0.05 + 0.05 * h)
    };
    let border = if active {
        with_alpha(tint, 0.78)
    } else if light_ui {
        Color32::from_rgba_unmultiplied(18, 22, 34, (22.0 + 20.0 * h) as u8)
    } else {
        glass(0.11 + 0.08 * h)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(14), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(if active { 1.5_f32 } else { 1.0_f32 }, border),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(vec2(12.0, 10.0));
    let mut inner_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    inner_ui.horizontal(|ui| {
        let g = ui
            .painter()
            .layout_no_wrap(ram_badge.to_string(), bold(10.5), tint);
        let (br, _) = ui.allocate_exact_size(vec2(g.size().x + 12.0, 18.0), Sense::hover());
        ui.painter()
            .rect_filled(br, CornerRadius::same(9), with_alpha(tint, 0.15));
        ui.painter().galley(br.center() - g.size() * 0.5, g, tint);
        if active {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (cr, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                ui.painter().circle_filled(cr.center(), 8.5, tint);
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_CHECK,
                    cr.center(),
                    10.0,
                    Color32::WHITE,
                );
            });
        }
    });
    inner_ui.add_space(5.0);
    inner_ui.label(
        egui::RichText::new(title)
            .font(semibold(13.5))
            .color(ui_text_primary()),
    );
    inner_ui.add_space(2.0);
    inner_ui.add(
        egui::Label::new(
            egui::RichText::new(desc)
                .font(regular(11.0))
                .color(ui_text_secondary()),
        )
        .wrap(),
    );

    resp.clicked()
}
