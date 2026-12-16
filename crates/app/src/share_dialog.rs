//! The Share dialog: quick actions for sharing the selected files/folders (Windows Share
//! sheet, Copy files, Copy paths, or compress to a `.zip` first).

use std::path::PathBuf;

use gpui::{
    App, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, Window, actions,
    div, prelude::*,
};
use rust_i18n::t;

use crate::components::{Button, ButtonVariant, Dialog, DialogButtons};
use crate::theme;

actions!(share_dialog, [ShareDialogCancel]);

const CONTEXT: &str = "ShareDialog";

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", ShareDialogCancel, Some(CONTEXT))]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShareEvent {
    /// Open Windows' native share sheet (`Shell::share`).
    WindowsShare,
    /// Put the selected files/folders on the clipboard (`put_paths_on_clipboard`).
    CopyFiles,
    /// Copy formatted path(s) to the clipboard (`copy_paths`).
    CopyPaths,
    /// Compress the selection to a `.zip` and open Windows Share / copy it.
    ZipAndShare,
    /// Cancelled or closed.
    Closed,
}

pub(crate) struct ShareDialog {
    targets: Vec<(PathBuf, bool)>,
    leaving: bool,
    focus: FocusHandle,
}

impl EventEmitter<ShareEvent> for ShareDialog {}

impl Focusable for ShareDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ShareDialog {
    pub(crate) fn new(
        targets: Vec<(PathBuf, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            targets,
            leaving: false,
            focus,
        }
    }

    fn summary_text(&self) -> String {
        match self.targets.as_slice() {
            [(path, _)] => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                t!("share_dialog.summary_one", name = name).into_owned()
            }
            many => t!("share_dialog.summary_many", count = many.len()).into_owned(),
        }
    }

    fn emit_action(&mut self, event: ShareEvent, cx: &mut Context<Self>) {
        if self.leaving {
            return;
        }
        self.leaving = true;
        cx.emit(event);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.emit_action(ShareEvent::Closed, cx);
    }
}

impl Render for ShareDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Dialog::new("share-dialog", t!("share_dialog.title").into_owned())
            .appear(true)
            .leaving(self.leaving.then(|| "share-dialog-leave".into()))
            .key_context(CONTEXT)
            .focus_scope(&self.focus)
            .on_action(cx.listener(|this, _: &ShareDialogCancel, _, cx| this.cancel(cx)))
            .on_dismiss(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| this.cancel(cx)))
            .child(
                div()
                    .text_color(theme::text_muted())
                    .child(self.summary_text()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme::s_8())
                    .child(
                        Button::new(
                            "share-copy-files",
                            t!("share_dialog.copy_files").into_owned(),
                        )
                        .variant(ButtonVariant::Standard)
                        .icon(crate::assets::Icon::Copy)
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.emit_action(ShareEvent::CopyFiles, cx);
                            },
                        )),
                    )
                    .child(
                        Button::new(
                            "share-copy-paths",
                            t!("share_dialog.copy_paths").into_owned(),
                        )
                        .variant(ButtonVariant::Standard)
                        .icon(crate::assets::Icon::CopyPath)
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.emit_action(ShareEvent::CopyPaths, cx);
                            },
                        )),
                    )
                    .child(
                        Button::new("share-zip", t!("share_dialog.zip_and_share").into_owned())
                            .variant(ButtonVariant::Standard)
                            .icon(crate::assets::Icon::Zip)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.emit_action(ShareEvent::ZipAndShare, cx);
                            })),
                    ),
            )
            .buttons(DialogButtons::new(
                Button::new("share-dialog-cancel", t!("confirm.cancel").into_owned())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                Button::new(
                    "share-dialog-windows",
                    t!("share_dialog.windows_share").into_owned(),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.emit_action(ShareEvent::WindowsShare, cx);
                })),
            ))
    }
}
