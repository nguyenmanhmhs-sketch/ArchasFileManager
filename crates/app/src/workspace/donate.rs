//! Top-right animated heart donate button and QR code popover.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, ClickEvent, Context, Image, ImageFormat,
    SharedString, Styled, div, img, prelude::*, svg,
};
use rust_i18n::t;

use crate::assets::Icon;
use crate::components::{Button, ButtonVariant, IconButton, IconButtonSize};
use crate::settings::SettingsStore;
use crate::theme;

use super::Workspace;

const BANK_NAME: &str = "Techcombank";
const ACCOUNT_DISPLAY: &str = "8971 4978 95";
const ACCOUNT_RAW: &str = "8971497895";
const ACCOUNT_OWNER: &str = "NGUYEN TIEN MANH";
const MOMO_SUBTITLE: &str = "MoMo · VietQR / Napas 247";

static QR_IMAGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/brand/donate-qr.png").to_vec(),
    ))
});

static MOMO_QR_IMAGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/brand/donate-momo-qr.png").to_vec(),
    ))
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DonateMethod {
    #[default]
    Bank,
    Momo,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DonateState {
    #[default]
    Closed,
    Open {
        method: DonateMethod,
        copied: bool,
    },
}

/// Animated heart button at the top-right corner of the window, hidden once the user chooses
/// "Already donated" or "Don't show again".
pub(super) fn heart_button(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if SettingsStore::global(cx).read(cx).settings.donate_hidden {
        return None;
    }
    let open = matches!(ws.donate, DonateState::Open { .. });
    let btn = IconButton::new("donate-heart", Icon::Heart, t!("donate.title").into_owned())
        .size(IconButtonSize::Compact)
        .quiet()
        .selected(open)
        .icon_color(theme::danger())
        .tooltip(super::tooltip(t!("donate.title").into_owned()))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.donate = match this.donate {
                DonateState::Closed => DonateState::Open {
                    method: DonateMethod::Bank,
                    copied: false,
                },
                DonateState::Open { .. } => DonateState::Closed,
            };
            cx.notify();
        }));
    let wrapped = div().flex_none().child(btn);
    if crate::motion::enabled() && !open {
        Some(
            wrapped
                .with_animation(
                    "donate-heart-pulse",
                    Animation::new(Duration::from_millis(1600)).repeat(),
                    |el, t| {
                        let wave = 0.5 - 0.5 * (t * std::f32::consts::TAU).cos();
                        el.opacity(0.62 + 0.38 * wave)
                    },
                )
                .into_any_element(),
        )
    } else {
        Some(wrapped.into_any_element())
    }
}

/// Floating QR donate popover shown under the top-right corner when [`Workspace::donate`] is open.
pub(super) fn popover(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let DonateState::Open { method, copied } = ws.donate else {
        return None;
    };
    if SettingsStore::global(cx).read(cx).settings.donate_hidden {
        return None;
    }
    let card = popover_card(method, copied, cx);
    Some(
        div()
            .id("donate-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.donate = DonateState::Closed;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(theme::s_32() + theme::s_12())
                    .right(theme::s_12())
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(card),
            )
            .into_any_element(),
    )
}

fn popover_header(cx: &mut Context<Workspace>) -> AnyElement {
    let close_btn = IconButton::new(
        "donate-close",
        Icon::Close,
        t!("palette.hint_close").into_owned(),
    )
    .size(IconButtonSize::Compact)
    .quiet()
    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
        this.donate = DonateState::Closed;
        cx.notify();
    }));
    div()
        .flex()
        .items_center()
        .gap(theme::s_8())
        .child(
            svg()
                .path(Icon::Heart.path())
                .size(theme::icon())
                .text_color(theme::danger()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(theme::fs_14())
                .font_weight(theme::FW_STRONG)
                .text_color(theme::text())
                .child(t!("donate.title").into_owned()),
        )
        .child(close_btn)
        .into_any_element()
}

fn method_switcher(method: DonateMethod, cx: &mut Context<Workspace>) -> AnyElement {
    let bank_btn = Button::new("donate-method-bank", t!("donate.bank").into_owned())
        .variant(if method == DonateMethod::Bank {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Standard
        })
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if let DonateState::Open { copied, .. } = this.donate {
                this.donate = DonateState::Open {
                    method: DonateMethod::Bank,
                    copied,
                };
                cx.notify();
            }
        }));
    let momo_btn = Button::new("donate-method-momo", t!("donate.momo").into_owned())
        .variant(if method == DonateMethod::Momo {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Standard
        })
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if let DonateState::Open { copied, .. } = this.donate {
                this.donate = DonateState::Open {
                    method: DonateMethod::Momo,
                    copied,
                };
                cx.notify();
            }
        }));
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(theme::s_8())
        .child(bank_btn)
        .child(momo_btn)
        .into_any_element()
}

fn method_qr_and_info(method: DonateMethod) -> AnyElement {
    let (qr_image, qr_w, qr_h, title_line) = match method {
        DonateMethod::Bank => (
            QR_IMAGE.clone(),
            theme::scaled_px(184.),
            theme::scaled_px(217.),
            format!("{BANK_NAME} · {ACCOUNT_DISPLAY}"),
        ),
        DonateMethod::Momo => (
            MOMO_QR_IMAGE.clone(),
            theme::scaled_px(198.),
            theme::scaled_px(217.),
            MOMO_SUBTITLE.to_owned(),
        ),
    };
    div()
        .flex()
        .flex_col()
        .gap(theme::s_12())
        .child(
            div().w_full().flex().justify_center().child(
                div()
                    .p(theme::s_6())
                    .rounded(theme::r_8())
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::line())
                    .child(img(qr_image).w(qr_w).h(qr_h)),
            ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(theme::s_2())
                .child(
                    div()
                        .text_size(theme::fs_12())
                        .font_weight(theme::FW_STRONG)
                        .text_color(theme::text())
                        .child(SharedString::from(title_line)),
                )
                .child(
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(SharedString::from(ACCOUNT_OWNER)),
                ),
        )
        .into_any_element()
}

fn popover_card(method: DonateMethod, copied: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let header = popover_header(cx);
    let switcher = method_switcher(method, cx);
    let copy_btn = (method == DonateMethod::Bank).then(|| {
        Button::new(
            "donate-copy-account",
            if copied {
                t!("donate.copied").into_owned()
            } else {
                t!("donate.copy_account").into_owned()
            },
        )
        .variant(ButtonVariant::Standard)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.copy_donate_account(cx);
        }))
    });
    let donated_btn = Button::new("donate-donated", t!("donate.donated").into_owned())
        .variant(ButtonVariant::Primary)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            hide_donate(this, cx);
        }));
    let hide_btn = Button::new("donate-hide", t!("donate.hide").into_owned())
        .variant(ButtonVariant::Subtle)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            hide_donate(this, cx);
        }));
    div()
        .id("donate-popover")
        .occlude()
        .w(theme::scaled_px(292.))
        .p(theme::s_16())
        .rounded(theme::r_12())
        .bg(theme::overlay())
        .border_1()
        .border_color(theme::line())
        .shadow(theme::elev_float())
        .flex()
        .flex_col()
        .gap(theme::s_12())
        .child(header)
        .child(
            div()
                .text_size(theme::fs_12())
                .text_color(theme::text_muted())
                .child(t!("donate.message").into_owned()),
        )
        .child(switcher)
        .child(method_qr_and_info(method))
        .when_some(copy_btn, |d, btn| {
            d.child(div().flex().justify_center().child(btn))
        })
        .child(
            div()
                .pt(theme::s_4())
                .border_t_1()
                .border_color(theme::line())
                .flex()
                .items_center()
                .justify_between()
                .gap(theme::s_8())
                .child(hide_btn)
                .child(donated_btn),
        )
        .into_any_element()
}

fn hide_donate(ws: &mut Workspace, cx: &mut Context<Workspace>) {
    ws.donate = DonateState::Closed;
    SettingsStore::global(cx).update(cx, |store, cx| {
        store.update(|s| s.donate_hidden = true, cx);
    });
    cx.notify();
}

impl Workspace {
    fn copy_donate_account(&mut self, cx: &mut Context<Self>) {
        let shell = Arc::clone(&self.active_view().read(cx).services.shell);
        let (tx, rx) = flume::bounded::<bool>(1);
        crate::explorer::spawn_thread("donate-copy", move || {
            let ok = shell.set_clipboard_text(ACCOUNT_RAW).is_ok();
            let _ = tx.send(ok);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(true) = rx.recv_async().await {
                let _ = this.update(cx, |ws, cx| {
                    if let DonateState::Open { method, .. } = ws.donate {
                        ws.donate = DonateState::Open {
                            method,
                            copied: true,
                        };
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
