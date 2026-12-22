//! GPUI File Browser / Save Dialog (`--browse-dialog` and QuickSwitch in-process picker).
//!
//! Reuses `Workspace` (Sidebar with Bookmark Groups, This PC, Search this PC, Preview, and
//! Explorer list) with a bottom bar for File name, Save as type filter, and Open / Save / Cancel.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription, Window,
    div, prelude::*,
};
use rust_i18n::t;
use serde::{Deserialize, Serialize};

use crate::components::{Button, ButtonVariant};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

/// CLI flag starting ArchasFileManager as a standalone file browser / save dialog.
pub(crate) const BROWSE_DIALOG_ARG: &str = "--browse-dialog";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BrowseMode {
    #[default]
    Open,
    OpenMulti,
    Save,
    PickFolder,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileFilter {
    pub(crate) name: String,
    pub(crate) extensions: Vec<String>,
}

impl FileFilter {
    pub(crate) fn label(&self) -> String {
        let name = self.name.trim();
        let name_lower = name.to_lowercase();
        if self.extensions.is_empty() || self.extensions.iter().any(|e| e == "*") {
            if name_lower.contains("(*.*)") || name_lower.contains("*.*") {
                name.to_owned()
            } else {
                format!("{name} (*.*)")
            }
        } else {
            let exts: Vec<String> = self
                .extensions
                .iter()
                .map(|e| format!("*.{}", e.trim_start_matches('.')))
                .collect();
            let pattern = exts.join("; ");
            let already_has_ext = exts.iter().all(|e| {
                let el = e.to_lowercase();
                let bare = el.trim_start_matches("*.").to_owned();
                name_lower.contains(&el) || name_lower.contains(&format!("({bare})"))
            });
            if already_has_ext {
                name.to_owned()
            } else {
                format!("{name} ({pattern})")
            }
        }
    }

    pub(crate) fn default_extension(&self) -> Option<&str> {
        self.extensions
            .iter()
            .map(|e| e.trim_start_matches('.'))
            .find(|e| !e.is_empty() && *e != "*")
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by tests and upcoming list filtering")
    )]
    pub(crate) fn matches(&self, path: &Path, is_dir: bool) -> bool {
        if is_dir || self.extensions.is_empty() || self.extensions.iter().any(|e| e == "*") {
            return true;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        self.extensions
            .iter()
            .any(|f| f.trim_start_matches('.').eq_ignore_ascii_case(ext))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct BrowseDialogRequest {
    #[serde(default)]
    pub(crate) mode: BrowseMode,
    pub(crate) title: Option<String>,
    pub(crate) initial_dir: Option<PathBuf>,
    pub(crate) default_name: Option<String>,
    #[serde(default)]
    pub(crate) filters: Vec<FileFilter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BrowseDialogReply {
    pub(crate) paths: Option<Vec<PathBuf>>,
    pub(crate) filter_index: usize,
}

pub(crate) fn read_stdin_request() -> BrowseDialogRequest {
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_ok()
        && let Ok(req) = serde_json::from_str::<BrowseDialogRequest>(line.trim())
    {
        return req;
    }
    BrowseDialogRequest::default()
}

pub(crate) fn write_stdout_reply(reply: &BrowseDialogReply) {
    if let Ok(json) = serde_json::to_string(reply) {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{json}").and_then(|()| out.flush());
    }
}

/// Resolves the final path(s) from `current_dir`, typed `file_name`, `selected` items, and active
/// `filter` for `mode`.
pub(crate) fn resolve_paths(
    mode: BrowseMode,
    current_dir: &Path,
    file_name: &str,
    selected: &[PathBuf],
    filter: Option<&FileFilter>,
) -> Option<Vec<PathBuf>> {
    let trimmed = file_name.trim();
    match mode {
        BrowseMode::PickFolder => {
            if let Some(dir) = selected.first().filter(|p| p.is_dir()) {
                Some(vec![dir.clone()])
            } else if !trimmed.is_empty() {
                let candidate = Path::new(trimmed);
                Some(vec![if candidate.is_absolute() {
                    candidate.to_path_buf()
                } else {
                    current_dir.join(candidate)
                }])
            } else {
                Some(vec![current_dir.to_path_buf()])
            }
        }
        BrowseMode::OpenMulti if selected.len() > 1 => Some(selected.to_vec()),
        BrowseMode::Open | BrowseMode::OpenMulti => {
            if trimmed.is_empty() {
                (!selected.is_empty()).then(|| selected.to_vec())
            } else {
                let candidate = Path::new(trimmed);
                Some(vec![if candidate.is_absolute() {
                    candidate.to_path_buf()
                } else {
                    current_dir.join(candidate)
                }])
            }
        }
        BrowseMode::Save => {
            if trimmed.is_empty() {
                return None;
            }
            let candidate = Path::new(trimmed);
            let mut target = if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                current_dir.join(candidate)
            };
            if target.extension().is_none()
                && let Some(ext) = filter.and_then(FileFilter::default_extension)
            {
                target.set_extension(ext);
            }
            Some(vec![target])
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum BrowseDialogEvent {
    Done,
}

pub(crate) type BrowseDone = Rc<dyn Fn(BrowseDialogReply, &mut App)>;

pub(crate) struct BrowseDialogFooter {
    request: BrowseDialogRequest,
    filter_index: usize,
    name_input: Entity<TextInput>,
    confirm_overwrite: Option<PathBuf>,
    current_dir: PathBuf,
    selected: Vec<PathBuf>,
    done: bool,
    on_done: BrowseDone,
    focus: FocusHandle,
    _input_sub: Subscription,
}

impl EventEmitter<BrowseDialogEvent> for BrowseDialogFooter {}

impl Focusable for BrowseDialogFooter {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BrowseDialogFooter {
    pub(crate) fn new(
        request: BrowseDialogRequest,
        initial_dir: PathBuf,
        on_done: BrowseDone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_name = request.default_name.clone().unwrap_or_default();
        let name_input = cx.new(|cx| {
            let mut input = TextInput::new(t!("browse_dialog.file_name").into_owned(), cx);
            if !initial_name.is_empty() {
                input.set_text(&initial_name, cx);
                input.select_all_text(cx);
            }
            input
        });
        let input_sub = cx.subscribe_in(&name_input, window, Self::on_input);
        let focus = name_input.focus_handle(cx);
        if matches!(request.mode, BrowseMode::Save) {
            window.focus(&focus, cx);
        }
        Self {
            request,
            filter_index: 0,
            name_input,
            confirm_overwrite: None,
            current_dir: initial_dir,
            selected: Vec::new(),
            done: false,
            on_done,
            focus,
            _input_sub: input_sub,
        }
    }

    pub(crate) fn sync_location(
        &mut self,
        dir: PathBuf,
        selected: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.current_dir = dir;
        if selected != self.selected {
            self.selected = selected;
            self.confirm_overwrite = None;
            if let [single] = self.selected.as_slice()
                && let Some(name) = single.file_name().and_then(|n| n.to_str())
                && !matches!(self.request.mode, BrowseMode::PickFolder)
            {
                self.name_input
                    .update(cx, |input, cx| input.set_text(name, cx));
            }
            cx.notify();
        }
    }

    fn active_filter(&self) -> Option<&FileFilter> {
        self.request.filters.get(self.filter_index)
    }

    fn cycle_filter(&mut self, cx: &mut Context<Self>) {
        if self.request.filters.len() > 1 {
            self.filter_index = (self.filter_index + 1) % self.request.filters.len();
            cx.notify();
        }
    }

    fn on_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Confirm => self.submit(window, cx),
            InputEvent::Cancel => self.cancel(window, cx),
            InputEvent::Changed => {
                if self.confirm_overwrite.take().is_some() {
                    cx.notify();
                }
            }
        }
    }

    fn finish(&mut self, paths: Option<Vec<PathBuf>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.done {
            return;
        }
        self.done = true;
        let reply = BrowseDialogReply {
            paths,
            filter_index: self.filter_index,
        };
        (self.on_done)(reply, cx);
        cx.emit(BrowseDialogEvent::Done);
        window.remove_window();
    }

    /// Selects `path` (e.g. from double-clicking a file in the list) and submits the dialog.
    pub(crate) fn pick_and_submit(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(parent) = path.parent() {
            self.current_dir = parent.to_path_buf();
        }
        self.selected = vec![path.clone()];
        self.confirm_overwrite = None;
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && !matches!(self.request.mode, BrowseMode::PickFolder)
        {
            self.name_input
                .update(cx, |input, cx| input.set_text(name, cx));
        }
        self.submit(window, cx);
    }

    pub(crate) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(None, window, cx);
    }

    pub(crate) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).text().to_owned();
        let Some(paths) = resolve_paths(
            self.request.mode,
            &self.current_dir,
            &name,
            &self.selected,
            self.active_filter(),
        ) else {
            window.focus(&self.name_input.focus_handle(cx), cx);
            return;
        };
        if matches!(self.request.mode, BrowseMode::Save)
            && let Some(target) = paths.first()
            && target.exists()
            && self.confirm_overwrite.as_ref() != Some(target)
        {
            self.confirm_overwrite = Some(target.clone());
            cx.notify();
            return;
        }
        self.finish(Some(paths), window, cx);
    }

    fn primary_label(&self) -> String {
        match self.request.mode {
            BrowseMode::Save => t!("browse_dialog.save").into_owned(),
            BrowseMode::PickFolder => t!("browse_dialog.select_folder").into_owned(),
            BrowseMode::Open | BrowseMode::OpenMulti => t!("browse_dialog.open").into_owned(),
        }
    }

    fn filter_and_actions(&self, cx: &mut Context<Self>) -> gpui::Div {
        let filter_label = self
            .active_filter()
            .map_or_else(|| "All Files (*.*)".to_owned(), FileFilter::label);
        let filter_short = compact_filter_label(&filter_label);
        let type_title = if matches!(self.request.mode, BrowseMode::Save) {
            t!("browse_dialog.save_as_type").into_owned()
        } else {
            t!("browse_dialog.files_of_type").into_owned()
        };
        div()
            .flex()
            .items_center()
            .gap(theme::s_8())
            .child(
                div()
                    .w(theme::scaled_px(108.))
                    .flex_none()
                    .text_size(theme::fs_13())
                    .text_color(theme::text_muted())
                    .child(type_title),
            )
            .child(
                div()
                    .id("browse-filter-wrap")
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .tooltip(crate::workspace::tooltip(filter_label))
                    .child(
                        Button::new("browse-filter", filter_short)
                            .variant(ButtonVariant::Standard)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.cycle_filter(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        Button::new("browse-submit", self.primary_label())
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.submit(window, cx);
                            })),
                    )
                    .child(
                        Button::new("browse-cancel", t!("confirm.cancel").into_owned())
                            .variant(ButtonVariant::Standard)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.cancel(window, cx);
                            })),
                    ),
            )
    }
}

impl Render for BrowseDialogFooter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("browse-dialog-footer")
            .flex_none()
            .w_full()
            .bg(theme::surface())
            .border_t_1()
            .border_color(theme::line())
            .px(theme::s_16())
            .py(theme::s_12())
            .flex()
            .flex_col()
            .gap(theme::s_8())
            .when_some(self.confirm_overwrite.as_ref(), |d, path| {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                d.child(
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::danger())
                        .child(t!("browse_dialog.confirm_replace", name = name).into_owned()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        div()
                            .w(theme::scaled_px(108.))
                            .flex_none()
                            .text_size(theme::fs_13())
                            .text_color(theme::text_muted())
                            .child(t!("browse_dialog.file_name").into_owned()),
                    )
                    .child(div().flex_1().min_w_0().child(crate::net_dialog::field(
                        &self.name_input,
                        window,
                        cx,
                    ))),
            )
            .child(self.filter_and_actions(cx))
    }
}

/// Shortens overly long file filter labels (e.g. apps passing 30+ extensions) so the
/// Open/Save and Cancel buttons never overflow off the right edge of the dialog.
fn compact_filter_label(label: &str) -> String {
    const MAX_CHARS: usize = 48;
    if label.chars().count() <= MAX_CHARS {
        return label.to_owned();
    }
    let prefix: String = label.chars().take(MAX_CHARS - 1).collect();
    format!("{prefix}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_paths_handles_save_extension_and_open_modes() {
        let dir = Path::new("/tmp/test");
        let flac = FileFilter {
            name: "FLAC Audio".into(),
            extensions: vec!["flac".into()],
        };
        assert_eq!(
            resolve_paths(BrowseMode::Save, dir, "Song", &[], Some(&flac)),
            Some(vec![dir.join("Song.flac")])
        );
        assert_eq!(
            resolve_paths(BrowseMode::Save, dir, "Song.wav", &[], Some(&flac)),
            Some(vec![dir.join("Song.wav")])
        );
        assert_eq!(
            resolve_paths(
                BrowseMode::OpenMulti,
                dir,
                "",
                &[dir.join("a.flac"), dir.join("b.flac")],
                Some(&flac),
            ),
            Some(vec![dir.join("a.flac"), dir.join("b.flac")])
        );
        assert_eq!(
            resolve_paths(BrowseMode::PickFolder, dir, "", &[], None),
            Some(vec![dir.to_path_buf()])
        );
    }

    #[test]
    fn file_filter_matches_extensions_case_insensitively() {
        let flac = FileFilter {
            name: "FLAC".into(),
            extensions: vec!["flac".into()],
        };
        assert!(flac.matches(Path::new("song.FLAC"), false));
        assert!(!flac.matches(Path::new("song.mp3"), false));
        assert!(flac.matches(Path::new("Subfolder"), true));
    }

    #[test]
    fn file_filter_label_avoids_duplicate_extension() {
        let pdf = FileFilter {
            name: "PDF (*.pdf)".into(),
            extensions: vec!["pdf".into()],
        };
        assert_eq!(pdf.label(), "PDF (*.pdf)");
        let docx = FileFilter {
            name: "CHITUP Văn bản (DOCX)".into(),
            extensions: vec!["docx".into()],
        };
        assert_eq!(docx.label(), "CHITUP Văn bản (DOCX)");
        let flac = FileFilter {
            name: "FLAC Audio".into(),
            extensions: vec!["flac".into()],
        };
        assert_eq!(flac.label(), "FLAC Audio (*.flac)");
        let all = FileFilter {
            name: "All Files (*.*)".into(),
            extensions: vec!["*".into()],
        };
        assert_eq!(all.label(), "All Files (*.*)");
    }

    #[test]
    fn compact_filter_label_truncates_long_lists() {
        assert_eq!(compact_filter_label("PDF (*.pdf)"), "PDF (*.pdf)");
        let long = "All readable files (*.vectorcraft; *.drawcraft; *.svg; *.svgz; *.pdf; *.ai; *.png; *.jpg)";
        let short = compact_filter_label(long);
        assert!(short.ends_with('…'));
        assert_eq!(short.chars().count(), 48);
    }
}
