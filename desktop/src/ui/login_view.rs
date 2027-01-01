// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Account & Sign-In UI card extracted for modularity:
//! - Flat inset layout inside `section_card` (zero nested `inset_sub_frame` boxes)
//! - Clean 2-way `segmented_control` between 1-Click Browser OAuth and Manual Token
//! - Responsive `render_token_input_row` sharing `framed_text_input_opts` + `settings_button`
//!   so Hide / Clear / Sign In buttons never clip off-edge in verbose locales.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, Sense, Ui};

use crate::api::MOTLY_AUTH_API_HOST;
use crate::config::AppConfig;
use crate::i18n::{tr, Language};
use crate::models::{LoginBrowserTab, User};
use crate::ui::display_text::display_text;
use crate::ui::settings_view::{
    contrasting_fg, framed_text_input_opts, measure_settings_button_width, section_card,
    segmented_control, semantic_error, semantic_green, settings_button, settings_button_enabled,
    SettingsAction, RADIUS_MICRO, SETTINGS_CTRL_H,
};
use crate::ui::theme::{
    bold, glass, lerp_color, regular, semibold, ui_text_muted, ui_text_primary, ui_text_secondary,
    with_alpha,
};
use crate::ui::widgets::{card_divider, paint_spinner};

pub struct LoginViewProps<'a> {
    pub config: &'a AppConfig,
    pub lang: Language,
    pub browser_tab: &'a mut LoginBrowserTab,
    pub show_token: &'a mut bool,
    pub user: Option<&'a User>,
    pub token_input: &'a mut String,
    pub auth_busy: bool,
    pub auth_error: Option<&'a str>,
    pub oauth_waiting_url: Option<&'a str>,
    pub oauth_waiting_host: Option<&'a str>,
    pub has_session_auth: bool,
    pub web_boost_input: &'a mut String,
    pub web_boost_busy: bool,
    pub web_boost_error: Option<&'a str>,
    pub accent: Color32,
    pub time: f64,
}

fn quiet_tag(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), semibold(10.0), fg);
    let sz = galley.size() + vec2(10.0, 5.0);
    let (rect, _) = ui.allocate_exact_size(sz, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_MICRO), bg);
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, fg);
}

pub fn render_account_login_card(
    ui: &mut Ui,
    action: &mut SettingsAction,
    mut props: LoginViewProps<'_>,
) {
    let s = tr(props.lang);

    section_card(ui, s.account_card_title, s.account_card_sub, |ui| {
        if let Some(u) = props.user {
            render_signed_in_profile(ui, action, &mut props, u);
        } else {
            render_signed_out_browser_tabs(ui, action, props);
        }
    });
}

fn render_signed_in_profile(
    ui: &mut Ui,
    action: &mut SettingsAction,
    props: &mut LoginViewProps<'_>,
    u: &User,
) {
    let s = tr(props.lang);
    let row_w = ui.available_width().max(140.0);
    let inline_profile = row_w >= 180.0;
    let info_w = if inline_profile {
        (row_w - 54.0).max(110.0)
    } else {
        row_w
    };
    let plan = u.subscription_plan.as_deref().unwrap_or(if u.is_go_plus {
        "SoundCloud Go+"
    } else {
        s.standard_account
    });
    let has_web_boost = props.has_session_auth && props.config.web_discover_token.is_some();
    let base_mode_tag = if props.config.oauth_token.is_some() {
        s.mode_direct_api
    } else if props.has_session_auth {
        if props.config.oauth_api_host.as_deref().is_none()
            || props.config.oauth_api_host.as_deref() == Some(MOTLY_AUTH_API_HOST)
        {
            s.mode_motly_oauth
        } else {
            s.mode_custom_oauth
        }
    } else {
        s.mode_signed_in
    };
    let mode_line = if has_web_boost {
        format!("{plan}  ·  {base_mode_tag}  +  {}", s.web_boost_title)
    } else {
        format!("{plan}  ·  {base_mode_tag}")
    };
    let username_str = display_text(&u.username).into_owned();
    let av_bg = lerp_color(props.accent, Color32::BLACK, 0.30);
    let init = u
        .username
        .chars()
        .next()
        .unwrap_or('S')
        .to_uppercase()
        .to_string();
    let paint_avatar = |ui: &Ui, center: egui::Pos2| {
        ui.painter().circle_filled(center, 21.0, av_bg);
        ui.painter().text(
            center,
            Align2::CENTER_CENTER,
            init.as_str(),
            bold(17.0),
            contrasting_fg(av_bg),
        );
    };

    let mode_color = if u.is_go_plus || has_web_boost {
        semantic_green()
    } else {
        ui_text_secondary()
    };
    let render_profile_text = |ui: &mut Ui| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(&username_str)
                    .font(bold(15.0))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(&mode_line)
                    .font(regular(12.0))
                    .color(mode_color),
            )
            .wrap(),
        );
    };

    if inline_profile {
        let name_h = ui
            .painter()
            .layout(username_str.clone(), bold(15.0), Color32::PLACEHOLDER, info_w)
            .size()
            .y;
        let mode_h = ui
            .painter()
            .layout(mode_line.clone(), regular(12.0), Color32::PLACEHOLDER, info_w)
            .size()
            .y;
        let top_pad = ((42.0 - (name_h + 2.0 + mode_h)) * 0.5).max(0.0);
        ui.allocate_ui_with_layout(
            vec2(row_w, 42.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_height(42.0);
                ui.spacing_mut().item_spacing.x = 12.0;
                // Reserve avatar slot, then paint centered against final text height so
                // wrapped 2-line mode tags keep the avatar dead-centered vertically.
                let (av_slot, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
                let info_resp = ui.allocate_ui_with_layout(
                    vec2(info_w, 42.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_width(info_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if top_pad > 0.5 {
                            ui.add_space(top_pad);
                        }
                        render_profile_text(ui);
                    },
                );
                paint_avatar(
                    ui,
                    pos2(av_slot.center().x, info_resp.response.rect.center().y),
                );
            },
        );
    } else {
        let (av, _) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::hover());
        paint_avatar(ui, av.center());
        ui.add_space(6.0);
        render_profile_text(ui);
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
        if settings_button(ui, s.view_profile_btn, false, props.accent).clicked() {
            action.view_my_profile = Some(u.id);
        }
        if settings_button(ui, s.sync_library_btn, true, props.accent).clicked() {
            action.refresh_library = true;
        }
        if settings_button(ui, s.sign_out_btn, false, props.accent).clicked() {
            action.logout = true;
        }
    });

    if props.has_session_auth {
        card_divider(ui);
        render_web_discover_boost_section(ui, action, props);
    }
}

fn render_web_discover_boost_section(
    ui: &mut Ui,
    action: &mut SettingsAction,
    props: &mut LoginViewProps<'_>,
) {
    let s = tr(props.lang);
    let connected = props.config.web_discover_token.is_some();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.web_boost_title)
                    .font(semibold(13.0))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        if connected {
            let green = semantic_green();
            quiet_tag(
                ui,
                &format!("● {}", s.web_boost_active_badge),
                green,
                with_alpha(green, 0.13),
            );
        }
    });
    ui.add_space(3.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(s.web_boost_sub)
                .font(regular(11.5))
                .color(ui_text_secondary()),
        )
        .wrap(),
    );
    ui.add_space(8.0);
    if connected {
        if settings_button(ui, s.web_boost_disconnect_btn, false, props.accent).clicked() {
            action.disconnect_web_discover_token = true;
        }
    } else {
        let submit_lbl = if props.web_boost_busy {
            s.verifying_btn
        } else {
            s.web_boost_connect_btn
        };
        if render_token_input_row(
            ui,
            "motly_web_boost_input",
            props.web_boost_input,
            props.show_token,
            props.web_boost_busy,
            submit_lbl,
            s,
            props.accent,
        ) {
            action.connect_web_discover_token = Some(props.web_boost_input.clone());
        }
        if props.web_boost_busy {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let (sr, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint_spinner(ui.painter(), sr.center(), 6.0, props.time, props.accent);
                ui.label(
                    egui::RichText::new(s.verifying_btn)
                        .font(regular(12.0))
                        .color(ui_text_secondary()),
                );
            });
        } else if let Some(err) = props.web_boost_error {
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(err)
                        .font(regular(12.0))
                        .color(semantic_error()),
                )
                .wrap(),
            );
        }
    }
}

fn render_signed_out_browser_tabs(
    ui: &mut Ui,
    action: &mut SettingsAction,
    mut props: LoginViewProps<'_>,
) {
    let s = tr(props.lang);

    let tab_labels = [s.browser_tab_chromium, s.browser_tab_manual];
    let cur_idx = match *props.browser_tab {
        LoginBrowserTab::ChromiumAndAll => 0,
        LoginBrowserTab::ManualToken => 1,
    };
    if let Some(next_idx) = segmented_control(
        ui,
        "motly_login_method_seg",
        &tab_labels,
        cur_idx,
        props.accent,
    ) {
        *props.browser_tab = if next_idx == 0 {
            LoginBrowserTab::ChromiumAndAll
        } else {
            LoginBrowserTab::ManualToken
        };
    }

    card_divider(ui);

    match *props.browser_tab {
        LoginBrowserTab::ChromiumAndAll => {
            render_chromium_tab(ui, action, &props);
        }
        LoginBrowserTab::ManualToken => {
            render_manual_tab(ui, action, &mut props);
        }
    }

    if let Some(err) = props.auth_error {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(err)
                    .font(regular(12.0))
                    .color(semantic_error()),
            )
            .wrap(),
        );
    }
}

fn render_chromium_tab(ui: &mut Ui, action: &mut SettingsAction, props: &LoginViewProps<'_>) {
    let s = tr(props.lang);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.chromium_heading)
                    .font(semibold(13.0))
                    .color(ui_text_primary()),
            )
            .wrap(),
        );
        let green = semantic_green();
        quiet_tag(ui, s.recommended_badge, green, with_alpha(green, 0.13));
    });

    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(s.chromium_desc)
                .font(regular(12.0))
                .color(ui_text_secondary()),
        )
        .wrap(),
    );
    ui.add_space(10.0);

    if let Some(auth_url) = props.oauth_waiting_url {
        let is_primary_host = props.oauth_waiting_host == Some(MOTLY_AUTH_API_HOST);
        let server_badge = if is_primary_host {
            s.server_motly_badge
        } else {
            s.server_custom_badge
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let (sr, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), Sense::hover());
            paint_spinner(ui.painter(), sr.center(), 8.0, props.time, props.accent);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.waiting_browser_allow)
                        .font(semibold(12.5))
                        .color(ui_text_primary()),
                )
                .wrap(),
            );
            let green = semantic_green();
            quiet_tag(
                ui,
                server_badge,
                if is_primary_host {
                    green
                } else {
                    ui_text_secondary()
                },
                if is_primary_host {
                    with_alpha(green, 0.13)
                } else {
                    glass(0.08)
                },
            );
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if settings_button(ui, s.open_link_btn, true, props.accent).clicked() {
                action.open_external_url = Some(auth_url.to_string());
            }
            if settings_button(ui, s.copy_link_btn, false, props.accent).clicked() {
                action.copy_text = Some(auth_url.to_string());
            }
            if settings_button(ui, s.cancel_btn, false, props.accent).clicked() {
                action.cancel_browser_oauth = true;
            }
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let primary_lbl = if props.auth_busy {
                s.connecting_btn
            } else {
                s.signin_browser_allow_btn
            };
            if settings_button_enabled(ui, primary_lbl, true, props.accent, !props.auth_busy)
                .clicked()
            {
                action.start_browser_oauth = true;
            }
        });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(s.gateway_hint)
                    .font(regular(11.5))
                    .color(ui_text_muted()),
            )
            .wrap(),
        );
    }
}

fn render_manual_tab(ui: &mut Ui, action: &mut SettingsAction, props: &mut LoginViewProps<'_>) {
    let s = tr(props.lang);

    ui.add(
        egui::Label::new(
            egui::RichText::new(s.manual_heading)
                .font(semibold(13.0))
                .color(ui_text_primary()),
        )
        .wrap(),
    );
    ui.add_space(5.0);
    for step in [s.manual_step1, s.manual_step2, s.manual_step3] {
        ui.add(
            egui::Label::new(
                egui::RichText::new(step)
                    .font(regular(11.5))
                    .color(ui_text_secondary()),
            )
            .wrap(),
        );
        ui.add_space(2.0);
    }

    ui.add_space(8.0);
    let submit_lbl = if props.auth_busy {
        s.verifying_btn
    } else {
        s.signin_btn
    };
    if render_token_input_row(
        ui,
        "motly_oauth_input",
        props.token_input,
        props.show_token,
        props.auth_busy,
        submit_lbl,
        s,
        props.accent,
    ) {
        action.sign_in_token = Some(props.token_input.clone());
    }
}

/// Responsive token entry using shared `framed_text_input_opts` (`30px`) + wrapping
/// `settings_button` controls so verbose localized labels (VI/DE/RU/ES) never clip off-card.
#[allow(clippy::too_many_arguments)]
fn render_token_input_row(
    ui: &mut Ui,
    id_key: &str,
    input: &mut String,
    show_token: &mut bool,
    busy: bool,
    submit_label: &str,
    s: &crate::i18n::Strings,
    accent: Color32,
) -> bool {
    let mut submitted = false;
    let has_text = !input.is_empty();
    let avail = ui.available_width().max(140.0);
    let vis_lbl = if *show_token {
        s.hide_token_btn
    } else {
        s.show_token_btn
    };

    // Measure exact localized button widths so we switch cleanly between 1-row (wide) and
    // 2-row (narrow / verbose locale) layouts with zero horizontal overflow or orphaned buttons.
    let btns_w = measure_settings_button_width(ui, vis_lbl, false)
        + if has_text {
            measure_settings_button_width(ui, s.clear_input_btn, false) + 8.0
        } else {
            0.0
        }
        + measure_settings_button_width(ui, submit_label, true)
        + 18.0;
    let can_fit_inline = avail - btns_w >= 180.0;
    let box_w = if can_fit_inline {
        (avail - btns_w).max(180.0)
    } else {
        avail
    };

    let render_action_buttons =
        |ui: &mut Ui, input: &mut String, show_token: &mut bool, enter_pressed: bool| -> bool {
        if settings_button(ui, vis_lbl, false, accent).clicked() {
            *show_token = !*show_token;
        }
        if has_text && settings_button(ui, s.clear_input_btn, false, accent).clicked() {
            input.clear();
        }
        let can_submit = !busy && !input.trim().is_empty();
        let clicked = settings_button_enabled(ui, submit_label, true, accent, can_submit).clicked();
        (clicked || enter_pressed) && can_submit
    };

    if can_fit_inline {
        ui.allocate_ui_with_layout(
            vec2(avail, SETTINGS_CTRL_H),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                let edit = framed_text_input_opts(
                    ui,
                    id_key,
                    input,
                    "oauth_token=...",
                    box_w,
                    !*show_token,
                    accent,
                );
                let enter_pressed =
                    edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if render_action_buttons(ui, input, show_token, enter_pressed) {
                    submitted = true;
                }
            },
        );
    } else {
        let edit = framed_text_input_opts(
            ui,
            id_key,
            input,
            "oauth_token=...",
            box_w,
            !*show_token,
            accent,
        );
        let enter_pressed = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if render_action_buttons(ui, input, show_token, enter_pressed) {
                submitted = true;
            }
        });
    }
    submitted
}
