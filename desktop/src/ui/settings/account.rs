// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Settings -> Account tab: SoundCloud OAuth / Token login card, Discord Rich Presence,
//! and System Tray close behavior.

use egui::{vec2, Color32, Ui};

use crate::config::AppConfig;
use crate::i18n::tr;
use crate::models::{LoginBrowserTab, User};
use crate::presence::discord::DEFAULT_DISCORD_APP_ID;
use crate::ui::login_view::{render_account_login_card, LoginViewProps};
use crate::ui::settings::primitives::{
    framed_text_input, section_card, setting_toggle_row, settings_button,
};
use crate::ui::settings::SettingsAction;
use crate::ui::theme::{regular, ui_text_muted};
use crate::ui::widgets::card_divider;

fn render_discord_card(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    discord_id_input: &mut String,
    accent: Color32,
) {
    let s = tr(config.language);
    section_card(ui, s.discord_card_title, s.discord_card_sub, |ui| {
        if setting_toggle_row(
            ui,
            "settings_discord_rpc",
            s.discord_enable_title,
            s.discord_enable_sub,
            &mut config.enable_discord_rpc,
            accent,
        ) {
            action.features_changed = true;
            action.config_changed = true;
        }
        card_divider(ui);
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.discord_appid_label)
                    .font(regular(12.0))
                    .color(ui_text_muted()),
            )
            .wrap(),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let max_box_w = ui.available_width().max(140.0);
            let box_w = if max_box_w >= 360.0 {
                (max_box_w - 180.0).clamp(150.0, 360.0)
            } else {
                max_box_w
            };
            let edit = framed_text_input(
                ui,
                "discord_client_id_input",
                discord_id_input,
                DEFAULT_DISCORD_APP_ID,
                box_w,
                accent,
            );
            let submitted = settings_button(ui, s.discord_save_id_btn, true, accent).clicked()
                || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if submitted {
                action.save_discord_id = true;
            }
            if settings_button(ui, s.discord_reset_id_btn, false, accent).clicked() {
                action.reset_discord_id = true;
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
pub fn render_account_tab(
    ui: &mut Ui,
    action: &mut SettingsAction,
    config: &mut AppConfig,
    browser_tab: &mut LoginBrowserTab,
    show_token: &mut bool,
    user: Option<&User>,
    token_input: &mut String,
    auth_busy: bool,
    auth_error: Option<&str>,
    oauth_waiting_url: Option<&str>,
    oauth_waiting_host: Option<&str>,
    has_session_auth: bool,
    web_boost_input: &mut String,
    web_boost_busy: bool,
    web_boost_error: Option<&str>,
    discord_id_input: &mut String,
    accent: Color32,
    time: f64,
) {
    let lang = config.language;
    let s = tr(lang);

    render_account_login_card(
        ui,
        action,
        LoginViewProps {
            config,
            lang,
            browser_tab,
            show_token,
            user,
            token_input,
            auth_busy,
            auth_error,
            oauth_waiting_url,
            oauth_waiting_host,
            has_session_auth,
            web_boost_input,
            web_boost_busy,
            web_boost_error,
            accent,
            time,
        },
    );

    render_discord_card(ui, action, config, discord_id_input, accent);

    section_card(ui, s.tray_card_title, s.tray_card_sub, |ui| {
        if setting_toggle_row(
            ui,
            "close_to_tray",
            s.close_to_tray_title,
            s.close_to_tray_sub,
            &mut config.close_to_tray,
            accent,
        ) {
            action.config_changed = true;
        }
    });
}
