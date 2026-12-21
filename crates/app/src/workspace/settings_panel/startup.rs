//! The rows about how Arke starts and runs: starting with Windows, the tray and staying in the
//! background (General), where a new window opens and the single window (Tabs and windows), and
//! opening folders in place of File Explorer, Win+E and the Start menu (Integration). A portable
//! copy writes nothing outside its folder, so what would is dimmed there (#345).

use std::borrow::Cow;

use gpui::{AnyElement, App, Context, SharedString, div, prelude::*, svg};
use rust_i18n::t;

use super::rows::{card, needs, set, sub_row, sub_row_with, switch, text_button};
use super::{Browse, Page, SettingsEvent, SettingsPanel};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::settings::StartLocation;
use crate::theme;

/// The locale keys of the start at login row and the application menu row: each system's own
/// words ("Windows sign-in" and "Start menu" are not what Linux calls them).
pub(in crate::workspace) const AUTOSTART_TITLE: &str = if cfg!(windows) {
    "settings.autostart"
} else {
    "settings.autostart_linux"
};
pub(in crate::workspace) const START_MENU_TITLE: &str = if cfg!(windows) {
    "settings.start_menu"
} else {
    "settings.start_menu_linux"
};

/// `row`, dimmed in a portable copy.
fn unless_portable(row: AnyElement) -> AnyElement {
    needs(!crate::paths::is_portable(), row)
}

pub(super) fn quick_jump(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::External,
        t!("settings.quick_switch"),
        Some(t!("settings.quick_switch_desc")),
        switch("quick-switch", p.s.dialog_quick_switch, |st| {
            st.dialog_quick_switch = !st.dialog_quick_switch;
        }),
    )
}

pub(super) fn replace_dialogs(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    let desc = if cfg!(windows)
        && p.s.replace_file_dialogs
        && !crate::platform::sys::dialog_proxy_available()
    {
        t!("settings.replace_dialogs_missing")
    } else {
        t!("settings.replace_dialogs_desc")
    };
    card(
        Icon::Explorer,
        t!("settings.replace_dialogs"),
        Some(desc),
        switch("replace-dialogs", p.s.replace_file_dialogs, |st| {
            st.replace_file_dialogs = !st.replace_file_dialogs;
        }),
    )
}

pub(super) fn autostart(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    unless_portable(card(
        Icon::Bolt,
        t!(AUTOSTART_TITLE),
        Some(t!("settings.autostart_desc")),
        switch("autostart", p.s.autostart, |st| {
            st.autostart = !st.autostart;
        }),
    ))
}

pub(super) fn tray_icon(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Tray,
        t!("settings.tray"),
        // A desktop with no place for the icon says so, instead of a switch that shows nothing.
        (p.s.tray_icon && !crate::platform::tray::available()).then(|| t!("settings.tray_missing")),
        switch("tray-icon", p.s.tray_icon, |st| {
            st.tray_icon = !st.tray_icon;
        }),
    )
}

pub(super) fn keep_running(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    // Run as administrator or another account alone, this copy never stays in the background
    // (#1118): said, so the switch doesn't seem to do nothing.
    let alone = cx.has_global::<crate::explorer::AdminAlone>();
    card(
        Icon::Power,
        t!("settings.keep_running"),
        // Said before it happens, while it would (#34).
        Some(if alone {
            t!("settings.keep_running_alone")
        } else if p.s.open_folders_in_arke {
            t!("settings.keep_running_takeover")
        } else {
            t!("settings.keep_running_desc")
        }),
        switch("keep-running", p.s.keep_running, |st| {
            st.keep_running = !st.keep_running;
            // Taking over Explorer only works while Arke stays in the background.
            if !st.keep_running {
                st.open_folders_in_arke = false;
            }
        }),
    )
}

/// Core startup modes shown in Settings (Home, Continue last tabs, Open fixed tabs).
pub(super) fn start_mode_label(mode: StartLocation) -> Cow<'static, str> {
    match mode {
        StartLocation::HomePage | StartLocation::Home => t!("home.title"),
        StartLocation::LastSession | StartLocation::LastFolder => t!("settings.start_session"),
        StartLocation::FixedTabs => t!("settings.start_fixed"),
    }
}

pub(super) fn start_location(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let modes: [(StartLocation, Cow<'static, str>, Cow<'static, str>); 3] = [
        (
            StartLocation::HomePage,
            t!("home.title"),
            t!("settings.start_home_page_desc"),
        ),
        (
            StartLocation::LastSession,
            t!("settings.start_session"),
            t!("settings.start_session_desc"),
        ),
        (
            StartLocation::FixedTabs,
            t!("settings.start_fixed"),
            t!("settings.start_fixed_desc"),
        ),
    ];
    let current = match p.s.start_location {
        StartLocation::HomePage | StartLocation::Home => StartLocation::HomePage,
        StartLocation::LastSession | StartLocation::LastFolder => StartLocation::LastSession,
        StartLocation::FixedTabs => StartLocation::FixedTabs,
    };
    let cards = modes
        .into_iter()
        .enumerate()
        .map(|(ix, (mode, title, desc))| start_mode_option(ix, mode, title, desc, current == mode));
    let header = card(
        Icon::WindowStart,
        t!("settings.start"),
        None,
        div().into_any_element(),
    );
    let radios = div()
        .id("start-mode-group")
        .a11y(gpui::Role::RadioGroup, t!("settings.start").into_owned())
        .px(theme::s_16())
        .pb(theme::s_12())
        .flex()
        .flex_col()
        .gap(theme::s_8())
        .children(cards);
    let mut col = div().flex().flex_col().child(header).child(radios);
    if current == StartLocation::FixedTabs {
        col = col.child(fixed_tabs_section(p, cx));
    }
    col.into_any_element()
}

fn start_mode_option(
    ix: usize,
    mode: StartLocation,
    title: Cow<'static, str>,
    desc: Cow<'static, str>,
    selected: bool,
) -> AnyElement {
    div()
        .id(("start-mode-card", ix))
        .debug_selector(move || format!("start-mode-{ix}"))
        .a11y(gpui::Role::RadioButton, title.to_string())
        .aria_toggled(crate::a11y::toggled(selected))
        .w_full()
        .px(theme::s_12())
        .py(theme::s_12())
        .rounded(theme::r_8())
        .border_1()
        .border_color(if selected {
            theme::signal()
        } else {
            theme::line()
        })
        .bg(if selected {
            theme::signal_tint()
        } else {
            theme::card()
        })
        .cursor_pointer()
        .flex()
        .items_start()
        .gap(theme::s_12())
        .on_click(move |_, _, cx| {
            set(cx, move |st| st.start_location = mode);
        })
        .child(
            div()
                .mt(theme::s_2())
                .size(theme::s_16())
                .rounded(theme::R_FULL)
                .border_2()
                .border_color(if selected {
                    theme::signal()
                } else {
                    theme::line_strong()
                })
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |d| {
                    d.child(
                        div()
                            .size(theme::s_8())
                            .rounded(theme::R_FULL)
                            .bg(theme::signal()),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .child(
                    div()
                        .text_size(theme::fs_13())
                        .font_weight(if selected {
                            theme::FW_STRONG
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(theme::text())
                        .child(title.into_owned()),
                )
                .child(
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(desc.into_owned()),
                ),
        )
        .into_any_element()
}

fn fixed_tabs_section(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let actions = div()
        .px(theme::s_16())
        .pb(theme::s_12())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme::s_8())
        .child(text_button(
            "startup-tabs-choose",
            t!("settings.startup_tabs_choose"),
            cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Browse(Browse::StartupTabFolder))),
        ))
        .child(text_button(
            "startup-tabs-use-open",
            t!("settings.startup_tabs_use_open"),
            cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::AddOpenStartupTabs)),
        ));
    let list = if p.s.startup_tabs.is_empty() {
        div()
            .px(theme::s_16())
            .pb(theme::s_12())
            .text_size(theme::fs_12())
            .text_color(theme::text_subtle())
            .child(t!("settings.startup_tabs_empty").into_owned())
            .into_any_element()
    } else {
        let rows = p.s.startup_tabs.iter().enumerate().map(|(ix, path)| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| path.display().to_string());
            let full = SharedString::from(path.display().to_string());
            let remove = crate::components::Button::new(
                ("startup-tab-remove", ix),
                t!("settings.startup_tabs_remove").to_string(),
            )
            .in_row()
            .key_stop()
            .on_click(move |_, _, cx| {
                set(cx, move |st| {
                    if ix < st.startup_tabs.len() {
                        st.startup_tabs.remove(ix);
                    }
                });
            })
            .into_any_element();
            div()
                .px(theme::s_16())
                .pb(theme::s_8())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(
                    svg()
                        .path(Icon::Folder.path())
                        .size(theme::icon())
                        .text_color(theme::text_subtle()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(theme::fs_13())
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child(name),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(theme::fs_11())
                                .text_color(theme::text_subtle())
                                .child(full),
                        ),
                )
                .child(remove)
                .into_any_element()
        });
        div().flex().flex_col().children(rows).into_any_element()
    };
    div()
        .id("startup-fixed-tabs")
        .debug_selector(|| "startup-fixed-tabs".to_owned())
        .pt(theme::s_4())
        .flex()
        .flex_col()
        .child(actions)
        .child(list)
        .into_any_element()
}

pub(super) fn single_window(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Window,
        t!("settings.single_window"),
        Some(t!("settings.single_window_desc")),
        switch("single-window", p.s.single_window, |st| {
            st.single_window = !st.single_window;
        }),
    )
}

/// "Open folders in Arke". While it is on but programs running as administrator still open File
/// Explorer (the approval to register Arke for them was declined, or the setting was on before
/// Arke asked), a line under it says so, with "Fix" to ask again (#451, #629).
pub(super) fn takeover(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let on = p.s.open_folders_in_arke;
    let row = card(
        Icon::Folder,
        t!("settings.takeover"),
        Some(t!("settings.takeover_desc")),
        switch("takeover", on, |st| {
            st.open_folders_in_arke = !st.open_folders_in_arke;
            if st.open_folders_in_arke {
                st.keep_running = true;
            }
        }),
    );
    unless_portable(icon_line(
        admin_line(row, on, cx),
        on && p.panel.direct_launch,
    ))
}

/// `row` with the line about the taskbar's File Explorer icon under it, where Windows sends that
/// icon straight to File Explorer so the setting can't take it over (#1281). Text only: Windows
/// lets a program pin itself to the taskbar only by the user's own hand.
fn icon_line(row: AnyElement, shown: bool) -> AnyElement {
    if !shown {
        return row;
    }
    div()
        .flex()
        .flex_col()
        .child(row)
        .child(
            div()
                .debug_selector(|| "takeover-icon-note".to_owned())
                .child(sub_row(
                    t!("settings.takeover_icon"),
                    div().into_any_element(),
                )),
        )
        .into_any_element()
}

/// `row` with the line about programs running as administrator under it, while it applies.
fn admin_line(row: AnyElement, on: bool, cx: &App) -> AnyElement {
    let status = crate::platform::takeover::admin_programs_status(cx);
    if !status.shows_line(on) {
        return row;
    }
    let fix = crate::components::Button::new(
        "takeover-admin-fix",
        t!("settings.takeover_admin_fix").to_string(),
    )
    .uac_shield()
    .in_row()
    .key_stop()
    .disabled(status.busy)
    .on_click(|_, _, cx| crate::platform::takeover::fix_admin_programs(cx))
    .into_any_element();
    div()
        .flex()
        .flex_col()
        .child(row)
        .child(sub_row(t!("settings.takeover_admin"), fix))
        .into_any_element()
}

/// Win+E too: a line of "Open folders in Arke", which it turns on.
pub(super) fn win_e(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    unless_portable(sub_row_with(
        t!("settings.win_e"),
        Some(t!("settings.win_e_desc")),
        // Off while Arke doesn't open folders, whatever was chosen before: it does nothing then
        // (#34). The choice is kept for when folders open in Arke again.
        switch(
            "win-e",
            p.s.win_e_opens_arke && p.s.open_folders_in_arke,
            |st| {
                st.win_e_opens_arke = !(st.win_e_opens_arke && st.open_folders_in_arke);
                // Only means something while Arke opens folders.
                if st.win_e_opens_arke {
                    st.open_folders_in_arke = true;
                    st.keep_running = true;
                }
            },
        ),
    ))
}

/// The Start menu shortcut; not shown for an installed copy, whose installer made one.
pub(super) fn start_menu(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    unless_portable(card(
        Icon::WindowStart,
        t!(START_MENU_TITLE),
        None,
        switch("start-menu", p.s.start_menu, |st| {
            st.start_menu = !st.start_menu;
            st.start_menu_offered = true;
        }),
    ))
}
