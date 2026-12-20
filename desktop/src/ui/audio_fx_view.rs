// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Clean, modular UI cards for **Punchy Bass Boost** and **Space Reverb** inside
//! Settings -> Equalizer / Audio Effects.
//!
//! Keeps default controls uncluttered (presets + essential sliders) while tucking deep
//! DSP controls behind a collapsed-by-default `Advanced` disclosure row.

use std::ops::RangeInclusive;

use egui::{vec2, Color32, Id, Ui};

use crate::audio::bass_boost::{BassBoostPreset, BASS_FREQ_MAX_HZ, BASS_FREQ_MIN_HZ};
use crate::audio::space_reverb::SpaceReverbPreset;
use crate::config::AppConfig;
use crate::i18n::{bass_preset_label, reverb_preset_label, Language};
use crate::ui::settings_view::{section_card, setting_toggle_row, SettingsAction};
use crate::ui::theme::{regular, semibold, ui_text_muted, ui_text_primary, ui_text_secondary};
use crate::ui::widgets::{card_divider, chip_toggle};

struct AudioFxLabels {
    bass_title: &'static str,
    bass_sub: &'static str,
    bass_enable: &'static str,
    bass_intensity: &'static str,
    bass_punch: &'static str,
    bass_freq: &'static str,
    bass_warmth: &'static str,
    bass_mono: &'static str,
    reverb_title: &'static str,
    reverb_sub: &'static str,
    reverb_enable: &'static str,
    reverb_mix: &'static str,
    reverb_decay: &'static str,
    reverb_size: &'static str,
    reverb_duck: &'static str,
    reverb_freeze: &'static str,
    reverb_predelay: &'static str,
    reverb_er: &'static str,
    reverb_diffusion: &'static str,
    reverb_bass_decay: &'static str,
    reverb_treble_decay: &'static str,
    reverb_low_cut: &'static str,
    reverb_high_cut: &'static str,
    reverb_mod_rate: &'static str,
    reverb_mod_depth: &'static str,
    reverb_width: &'static str,
    advanced_open: &'static str,
    advanced_closed: &'static str,
}

fn fx_labels(lang: Language) -> AudioFxLabels {
    match lang {
        Language::Vietnamese => AudioFxLabels {
            bass_title: "Punchy Bass Boost",
            bass_sub: "Đẩy sâu sub-bass & lực trống kick qua bộ lọc tách băng LR4 — vocal vẫn trong, kèm Soft Limiter chống rè.",
            bass_enable: "Bật Punchy Bass Boost",
            bass_intensity: "Độ mạnh Sub-Bass",
            bass_punch: "Lực trống Kick (Punch)",
            bass_freq: "Tần số cắt trầm",
            bass_warmth: "Độ ấm hài âm (Warmth)",
            bass_mono: "Gom trầm trung tâm (Mono Bass)",
            reverb_title: "Space Reverb",
            reverb_sub: "Vang không gian FDN 8 nhánh với Early Reflections, 3-band decay, Sidechain Duck và Freeze.",
            reverb_enable: "Bật Space Reverb",
            reverb_mix: "Mix (Độ vang)",
            reverb_decay: "Decay (Độ dài đuôi)",
            reverb_size: "Size (Kích thước phòng)",
            reverb_duck: "Duck (Hạ vang khi có giọng/kick)",
            reverb_freeze: "❄ Freeze",
            reverb_predelay: "Pre-delay",
            reverb_er: "Early Reflections",
            reverb_diffusion: "Diffusion (Độ mịn)",
            reverb_bass_decay: "Bass Decay",
            reverb_treble_decay: "Treble Decay",
            reverb_low_cut: "Low Cut (Giữ sub-bass khô)",
            reverb_high_cut: "High Cut (Dịu dải cao)",
            reverb_mod_rate: "Tốc độ LFO Drift",
            reverb_mod_depth: "Độ sâu LFO Drift",
            reverb_width: "Stereo Width",
            advanced_open: "Nâng cao ▾",
            advanced_closed: "Nâng cao ▸",
        },
        Language::German => AudioFxLabels {
            bass_title: "Punchy Bass Boost",
            bass_sub: "Tiefer Sub-Bass & Kick-Punch über LR4-Weiche — klarer Gesang, geschützt durch Soft-Limiter.",
            bass_enable: "Punchy Bass Boost aktivieren",
            bass_intensity: "Sub-Bass-Stärke",
            bass_punch: "Kick-Punch",
            bass_freq: "Trennfrequenz",
            bass_warmth: "Wärme (Sättigung)",
            bass_mono: "Mono-Bass",
            reverb_title: "Space Reverb",
            reverb_sub: "8-Kanal-FDN-Hall mit Erstreflexionen, 3-Band-Ausklang, Sidechain-Ducking und Freeze.",
            reverb_enable: "Space Reverb aktivieren",
            reverb_mix: "Mix",
            reverb_decay: "Decay",
            reverb_size: "Raumgröße",
            reverb_duck: "Ducking",
            reverb_freeze: "❄ Freeze",
            reverb_predelay: "Pre-Delay",
            reverb_er: "Erstreflexionen",
            reverb_diffusion: "Diffusion",
            reverb_bass_decay: "Bass-Ausklang",
            reverb_treble_decay: "Höhen-Ausklang",
            reverb_low_cut: "Low Cut",
            reverb_high_cut: "High Cut",
            reverb_mod_rate: "Mod-Rate",
            reverb_mod_depth: "Mod-Tiefe",
            reverb_width: "Stereobreite",
            advanced_open: "Erweitert ▾",
            advanced_closed: "Erweitert ▸",
        },
        Language::Russian => AudioFxLabels {
            bass_title: "Punchy Bass Boost",
            bass_sub: "Плотный саб-бас и ударный кик через кроссовер LR4 — чистый вокал и мягкий лимитер.",
            bass_enable: "Включить Punchy Bass Boost",
            bass_intensity: "Сила саб-баса",
            bass_punch: "Панч кика (Punch)",
            bass_freq: "Частота среза",
            bass_warmth: "Тёплая сатурация",
            bass_mono: "Моно-бас",
            reverb_title: "Space Reverb",
            reverb_sub: "8-канальный FDN-ревербератор с ранними отражениями, 3-полосным затуханием, Duck и Freeze.",
            reverb_enable: "Включить Space Reverb",
            reverb_mix: "Mix",
            reverb_decay: "Затухание (Decay)",
            reverb_size: "Размер (Size)",
            reverb_duck: "Сайдчейн Duck",
            reverb_freeze: "❄ Freeze",
            reverb_predelay: "Pre-delay",
            reverb_er: "Ранние отражения",
            reverb_diffusion: "Диффузия",
            reverb_bass_decay: "Затухание баса",
            reverb_treble_decay: "Затухание высоких",
            reverb_low_cut: "Обрез низа (Low Cut)",
            reverb_high_cut: "Обрез верха (High Cut)",
            reverb_mod_rate: "Скорость LFO",
            reverb_mod_depth: "Глубина LFO",
            reverb_width: "Ширина стерео",
            advanced_open: "Расширенные ▾",
            advanced_closed: "Расширенные ▸",
        },
        Language::Spanish => AudioFxLabels {
            bass_title: "Punchy Bass Boost",
            bass_sub: "Sub-graves potentes y golpe de bombo vía crossover LR4 — voces limpias con limitador suave.",
            bass_enable: "Activar Punchy Bass Boost",
            bass_intensity: "Intensidad Sub-Bass",
            bass_punch: "Golpe (Punch)",
            bass_freq: "Frecuencia de corte",
            bass_warmth: "Calidez armónica",
            bass_mono: "Mono Bass",
            reverb_title: "Space Reverb",
            reverb_sub: "Reverb FDN de 8 líneas con reflexiones tempranas, decay de 3 bandas, Duck y Freeze.",
            reverb_enable: "Activar Space Reverb",
            reverb_mix: "Mix",
            reverb_decay: "Decay",
            reverb_size: "Tamaño (Size)",
            reverb_duck: "Ducking",
            reverb_freeze: "❄ Freeze",
            reverb_predelay: "Pre-delay",
            reverb_er: "Reflexiones tempranas",
            reverb_diffusion: "Difusión",
            reverb_bass_decay: "Decay de graves",
            reverb_treble_decay: "Decay de agudos",
            reverb_low_cut: "Corte graves (Low Cut)",
            reverb_high_cut: "Corte agudos (High Cut)",
            reverb_mod_rate: "Velocidad LFO",
            reverb_mod_depth: "Profundidad LFO",
            reverb_width: "Amplitud estéreo",
            advanced_open: "Avanzado ▾",
            advanced_closed: "Avanzado ▸",
        },
        Language::ChineseSimplified => AudioFxLabels {
            bass_title: "澎湃低音增强 (Punchy Bass)",
            bass_sub: "LR4 分频独立增强下潜与鼓点冲击力，人声保持通透，末端软限幅杜绝破音。",
            bass_enable: "开启 Punchy Bass Boost",
            bass_intensity: "低音强度",
            bass_punch: "鼓点冲击 (Punch)",
            bass_freq: "分频频率",
            bass_warmth: "暖声谐波 (Warmth)",
            bass_mono: "低频单声道 (Mono Bass)",
            reverb_title: "空间混响 (Space Reverb)",
            reverb_sub: "8 路 Hadamard FDN 混响，支持早期反射、3 段独立衰减、侧链闪避 Duck 与冻结 Freeze。",
            reverb_enable: "开启 Space Reverb",
            reverb_mix: "干湿比 (Mix)",
            reverb_decay: "混响时长 (Decay)",
            reverb_size: "空间大小 (Size)",
            reverb_duck: "人声闪避 (Duck)",
            reverb_freeze: "❄ 冻结 (Freeze)",
            reverb_predelay: "预延迟 (Pre-delay)",
            reverb_er: "早期反射",
            reverb_diffusion: "扩散度 (Diffusion)",
            reverb_bass_decay: "低频衰减倍率",
            reverb_treble_decay: "高频衰减倍率",
            reverb_low_cut: "低切 (保持低音干爽)",
            reverb_high_cut: "高切 (柔化齿音)",
            reverb_mod_rate: "调制速度 (LFO)",
            reverb_mod_depth: "调制深度 (LFO)",
            reverb_width: "立体声宽度",
            advanced_open: "高级参数 ▾",
            advanced_closed: "高级参数 ▸",
        },
        Language::English => AudioFxLabels {
            bass_title: "Punchy Bass Boost",
            bass_sub: "LR4 crossover sub-bass & tight kick punch — vocals stay crisp with built-in Soft Limiter protection.",
            bass_enable: "Enable Punchy Bass Boost",
            bass_intensity: "Sub-Bass Intensity",
            bass_punch: "Kick Punch",
            bass_freq: "Crossover Frequency",
            bass_warmth: "Harmonic Warmth",
            bass_mono: "Mono Bass",
            reverb_title: "Space Reverb",
            reverb_sub: "8-line Hadamard FDN studio reverb with Early Reflections, 3-band decay, Sidechain Duck & Freeze.",
            reverb_enable: "Enable Space Reverb",
            reverb_mix: "Mix",
            reverb_decay: "Decay",
            reverb_size: "Size",
            reverb_duck: "Duck",
            reverb_freeze: "❄ Freeze",
            reverb_predelay: "Pre-delay",
            reverb_er: "Early Reflections",
            reverb_diffusion: "Diffusion",
            reverb_bass_decay: "Bass Decay",
            reverb_treble_decay: "Treble Decay",
            reverb_low_cut: "Low Cut (Dry Sub-Bass)",
            reverb_high_cut: "High Cut",
            reverb_mod_rate: "LFO Drift Rate",
            reverb_mod_depth: "LFO Drift Depth",
            reverb_width: "Stereo Width",
            advanced_open: "Advanced ▾",
            advanced_closed: "Advanced ▸",
        },
    }
}

/// Shared slider row keeping settings UI concise and visually uniform across all DSP controls.
/// Returns `(changed_live, commit_to_disk)`.
#[allow(clippy::too_many_arguments)]
fn fx_slider_row(
    ui: &mut Ui,
    label: &str,
    value_text: String,
    value: &mut f32,
    range: RangeInclusive<f32>,
    step: f64,
    active_tint: bool,
    accent: Color32,
) -> (bool, bool) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .font(regular(12.5))
                .color(ui_text_primary()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(value_text)
                    .font(semibold(12.0))
                    .color(if active_tint {
                        accent
                    } else {
                        ui_text_secondary()
                    }),
            );
        });
    });
    ui.style_mut().spacing.slider_width = (ui.available_width() - 8.0).max(160.0);
    let resp = ui.add(
        egui::Slider::new(value, range)
            .step_by(step)
            .show_value(false),
    );
    let changed = resp.changed();
    let commit = resp.drag_stopped() || (changed && !resp.dragged());
    ui.add_space(4.0);
    (changed, commit)
}

fn collapsible_advanced_toggle(
    ui: &mut Ui,
    id_salt: &str,
    labels: &AudioFxLabels,
    accent: Color32,
) -> bool {
    let id = Id::new(id_salt);
    let mut open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(id))
        .unwrap_or(false);
    let lbl = if open {
        labels.advanced_open
    } else {
        labels.advanced_closed
    };
    if chip_toggle(ui, lbl, open, accent).clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_temp(id, open));
    }
    open
}

pub fn render_bass_boost_card(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let l = fx_labels(lang);
    section_card(ui, l.bass_title, l.bass_sub, |ui| {
        if setting_toggle_row(
            ui,
            "fx_bass_enabled",
            l.bass_enable,
            "",
            &mut config.bass_boost.enabled,
            accent,
        ) {
            if config.bass_boost.enabled && !config.bass_boost.is_effectively_active() {
                config.bass_boost = BassBoostPreset::Punchy.default_config();
            }
            action.bass_boost_changed = true;
            action.config_changed = true;
        }

        ui.add_space(10.0);
        let cur_preset = config.bass_boost.matching_preset();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for preset in BassBoostPreset::ALL {
                let selected = cur_preset == Some(preset);
                if chip_toggle(ui, bass_preset_label(lang, preset), selected, accent).clicked() {
                    config.bass_boost = preset.default_config();
                    action.bass_boost_changed = true;
                    action.config_changed = true;
                }
            }
        });

        ui.add_space(10.0);
        let active = config.bass_boost.enabled;
        let mut live = false;
        let mut commit = false;

        let (c, k) = fx_slider_row(
            ui,
            l.bass_intensity,
            format!("{:.0}%", config.bass_boost.intensity * 100.0),
            &mut config.bass_boost.intensity,
            0.0..=1.0,
            0.01,
            active && config.bass_boost.intensity > 0.005,
            accent,
        );
        live |= c;
        commit |= k;

        let (c, k) = fx_slider_row(
            ui,
            l.bass_punch,
            format!("{:.0}%", config.bass_boost.punch * 100.0),
            &mut config.bass_boost.punch,
            0.0..=1.0,
            0.01,
            active && config.bass_boost.punch > 0.005,
            accent,
        );
        live |= c;
        commit |= k;

        ui.add_space(4.0);
        if collapsible_advanced_toggle(ui, "motly_fx_bass_adv", &l, accent) {
            ui.add_space(8.0);
            let (c, k) = fx_slider_row(
                ui,
                l.bass_freq,
                format!("{:.0} Hz", config.bass_boost.freq_hz),
                &mut config.bass_boost.freq_hz,
                BASS_FREQ_MIN_HZ..=BASS_FREQ_MAX_HZ,
                1.0,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.bass_warmth,
                format!("{:.0}%", config.bass_boost.warmth * 100.0),
                &mut config.bass_boost.warmth,
                0.0..=1.0,
                0.01,
                active && config.bass_boost.warmth > 0.005,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.bass_mono,
                format!("{:.0}%", config.bass_boost.mono_bass * 100.0),
                &mut config.bass_boost.mono_bass,
                0.0..=1.0,
                0.01,
                active && config.bass_boost.mono_bass > 0.005,
                accent,
            );
            live |= c;
            commit |= k;
        }

        if live {
            if !config.bass_boost.enabled && config.bass_boost.intensity > 0.01 {
                config.bass_boost.enabled = true;
            }
            action.bass_boost_changed = true;
        }
        if commit {
            action.config_changed = true;
        }
    });
}

pub fn render_space_reverb_card(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    accent: Color32,
) {
    let lang = config.language;
    let l = fx_labels(lang);
    section_card(ui, l.reverb_title, l.reverb_sub, |ui| {
        if setting_toggle_row(
            ui,
            "fx_reverb_enabled",
            l.reverb_enable,
            "",
            &mut config.space_reverb.enabled,
            accent,
        ) {
            if config.space_reverb.enabled && !config.space_reverb.is_effectively_active() {
                config.space_reverb = SpaceReverbPreset::Room.default_config();
            } else if !config.space_reverb.enabled {
                config.space_reverb.freeze = false;
            }
            action.space_reverb_changed = true;
            action.config_changed = true;
        }

        ui.add_space(10.0);
        let cur_preset = config.space_reverb.matching_preset();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for preset in SpaceReverbPreset::ALL {
                let selected = cur_preset == Some(preset);
                if chip_toggle(ui, reverb_preset_label(lang, preset), selected, accent).clicked() {
                    let keep_freeze = preset != SpaceReverbPreset::Off && config.space_reverb.freeze;
                    config.space_reverb = preset.default_config();
                    config.space_reverb.freeze = keep_freeze;
                    action.space_reverb_changed = true;
                    action.config_changed = true;
                }
            }
            if chip_toggle(ui, l.reverb_freeze, config.space_reverb.freeze, accent).clicked() {
                if !config.space_reverb.enabled {
                    config.space_reverb = SpaceReverbPreset::Dreamy.default_config();
                    config.space_reverb.freeze = true;
                    action.config_changed = true;
                } else {
                    config.space_reverb.freeze = !config.space_reverb.freeze;
                }
                action.space_reverb_changed = true;
            }
        });

        ui.add_space(10.0);
        let active = config.space_reverb.enabled;
        let mut live = false;
        let mut commit = false;

        let (c, k) = fx_slider_row(
            ui,
            l.reverb_mix,
            format!("{:.0}%", config.space_reverb.mix * 100.0),
            &mut config.space_reverb.mix,
            0.0..=1.0,
            0.01,
            active && config.space_reverb.mix > 0.005,
            accent,
        );
        live |= c;
        commit |= k;

        let (c, k) = fx_slider_row(
            ui,
            l.reverb_decay,
            format!("{:.1} s", config.space_reverb.decay_secs),
            &mut config.space_reverb.decay_secs,
            0.2..=20.0,
            0.1,
            active,
            accent,
        );
        live |= c;
        commit |= k;

        let (c, k) = fx_slider_row(
            ui,
            l.reverb_size,
            format!("{:.0}%", config.space_reverb.size * 100.0),
            &mut config.space_reverb.size,
            0.4..=2.0,
            0.02,
            active,
            accent,
        );
        live |= c;
        commit |= k;

        let (c, k) = fx_slider_row(
            ui,
            l.reverb_duck,
            format!("{:.0}%", config.space_reverb.duck * 100.0),
            &mut config.space_reverb.duck,
            0.0..=1.0,
            0.01,
            active && config.space_reverb.duck > 0.005,
            accent,
        );
        live |= c;
        commit |= k;

        ui.add_space(4.0);
        if collapsible_advanced_toggle(ui, "motly_fx_reverb_adv", &l, accent) {
            card_divider(ui);
            let (c, k) = fx_slider_row(
                ui,
                l.reverb_predelay,
                format!("{:.0} ms", config.space_reverb.pre_delay_ms),
                &mut config.space_reverb.pre_delay_ms,
                0.0..=250.0,
                1.0,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_er,
                format!("{:.0}%", config.space_reverb.er_level * 100.0),
                &mut config.space_reverb.er_level,
                0.0..=1.0,
                0.01,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_diffusion,
                format!("{:.0}%", config.space_reverb.diffusion * 100.0),
                &mut config.space_reverb.diffusion,
                0.0..=1.0,
                0.01,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_bass_decay,
                format!("{:.2}×", config.space_reverb.bass_decay),
                &mut config.space_reverb.bass_decay,
                0.2..=2.0,
                0.05,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_treble_decay,
                format!("{:.2}×", config.space_reverb.treble_decay),
                &mut config.space_reverb.treble_decay,
                0.2..=2.0,
                0.05,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_low_cut,
                format!("{:.0} Hz", config.space_reverb.low_cut_hz),
                &mut config.space_reverb.low_cut_hz,
                20.0..=500.0,
                5.0,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_high_cut,
                format!("{:.1} kHz", config.space_reverb.high_cut_hz / 1000.0),
                &mut config.space_reverb.high_cut_hz,
                1_500.0..=18_000.0,
                100.0,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_mod_rate,
                format!("{:.2} Hz", config.space_reverb.mod_rate_hz),
                &mut config.space_reverb.mod_rate_hz,
                0.05..=2.0,
                0.05,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_mod_depth,
                format!("{:.0}%", config.space_reverb.mod_depth * 100.0),
                &mut config.space_reverb.mod_depth,
                0.0..=1.0,
                0.01,
                active,
                accent,
            );
            live |= c;
            commit |= k;

            let (c, k) = fx_slider_row(
                ui,
                l.reverb_width,
                format!("{:.0}%", config.space_reverb.stereo_width * 100.0),
                &mut config.space_reverb.stereo_width,
                0.0..=1.5,
                0.02,
                active,
                accent,
            );
            live |= c;
            commit |= k;
        }

        if live {
            if !config.space_reverb.enabled && config.space_reverb.mix > 0.01 {
                config.space_reverb.enabled = true;
            }
            action.space_reverb_changed = true;
        }
        if commit {
            action.config_changed = true;
        }

        if !config.space_reverb.enabled {
            ui.add_space(2.0);
            let hint = match lang {
                Language::Vietnamese => "Khi tắt: 0 B RAM buffer · 0% CPU.",
                Language::ChineseSimplified => "关闭时：0 B 缓冲内存 · 0% CPU。",
                _ => "When Off: 0 B buffer RAM · 0% DSP CPU.",
            };
            ui.label(
                egui::RichText::new(hint)
                    .font(regular(11.0))
                    .color(ui_text_muted()),
            );
        }
    });
}
