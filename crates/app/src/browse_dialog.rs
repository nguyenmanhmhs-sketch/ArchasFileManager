//! GPUI File Browser / Save Dialog (`--browse-dialog` and QuickSwitch in-process picker).
//!
//! Reuses `Workspace` (Sidebar with Bookmark Groups, This PC, Search this PC, Preview, and
//! Explorer list) with a bottom bar for File name, Save as type filter, and Open / Save / Cancel.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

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
    pub(crate) default_extension: Option<String>,
    #[serde(default)]
    pub(crate) filters: Vec<FileFilter>,
    #[serde(default)]
    pub(crate) filter_index: usize,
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

/// Trims surrounding whitespace and matching double quotes (e.g. from Windows "Copy as path").
pub(crate) fn clean_input_path(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].trim()
    } else {
        trimmed
    }
}

/// Treats a trailing segment as a real file extension only when it is 1..=10 ASCII alphanumeric
/// characters containing at least one ASCII letter, so dotted filenames like `Bao_cao_28.12` or
/// `167.20261217_KH_ngay_23.12.2026_-_final-signed` keep their full name and get `.ext` appended.
fn has_real_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    !ext.is_empty()
        && ext.len() <= 10
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        && ext.bytes().any(|b| b.is_ascii_alphabetic())
}

/// Appends the active filter's extension (or `default_ext`) to `target` without clobbering dotted
/// stems when `target` does not already have a real file extension.
pub(crate) fn apply_save_extension(
    target: &mut PathBuf,
    filter: Option<&FileFilter>,
    default_ext: Option<&str>,
) {
    if has_real_extension(target) {
        return;
    }
    let ext = filter
        .and_then(FileFilter::default_extension)
        .or(default_ext)
        .map(|e| e.trim().trim_start_matches('.'))
        .filter(|e| !e.is_empty() && *e != "*");
    if let Some(ext) = ext {
        target.as_mut_os_string().push(".");
        target.as_mut_os_string().push(ext);
    }
}

/// Replaces a trailing extension on `name` with `new_ext` only when the current extension matches
/// `default_ext` or a concrete (non-wildcard) entry in `filters`. Preserves directory prefixes and
/// dotted stems (e.g. `Bao_cao_28.12` stays untouched).
fn replace_known_filter_extension(
    name: &str,
    filters: &[FileFilter],
    default_ext: Option<&str>,
    new_ext: &str,
) -> String {
    let new_ext = new_ext.trim().trim_start_matches('.');
    if new_ext.is_empty() || new_ext == "*" {
        return name.to_owned();
    }
    let Some(cur_ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return name.to_owned();
    };
    if cur_ext.eq_ignore_ascii_case(new_ext) {
        return name.to_owned();
    }
    let matches_default = default_ext
        .map(|e| e.trim().trim_start_matches('.'))
        .filter(|e| !e.is_empty() && *e != "*")
        .is_some_and(|e| e.eq_ignore_ascii_case(cur_ext));
    let matches_filter = filters.iter().any(|f| {
        f.extensions.iter().any(|e| {
            let bare = e.trim().trim_start_matches('.');
            !bare.is_empty() && bare != "*" && bare.eq_ignore_ascii_case(cur_ext)
        })
    });
    if !(matches_default || matches_filter) {
        return name.to_owned();
    }
    let prefix_len = name.len().saturating_sub(cur_ext.len());
    if prefix_len == 0 || name.as_bytes()[prefix_len - 1] != b'.' {
        return name.to_owned();
    }
    format!("{}{new_ext}", &name[..prefix_len])
}

/// When a Save path explicitly carries an extension that does not match the active filter (e.g.
/// user typed `.docx` while `Save as type` is `*.doc`), returns the first concrete filter index
/// matching that extension so the host exports the matching binary format.
pub(crate) fn match_filter_by_extension(
    path: &Path,
    filters: &[FileFilter],
    current_index: usize,
) -> Option<usize> {
    if filters
        .get(current_index)
        .is_some_and(|f| f.matches(path, false))
    {
        return None;
    }
    let ext = path.extension().and_then(|e| e.to_str())?;
    filters
        .iter()
        .position(|f| {
            !f.extensions.is_empty()
                && !f.extensions.iter().any(|e| e == "*")
                && f.extensions
                    .iter()
                    .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(ext))
        })
        .filter(|&ix| ix != current_index)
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
    let trimmed = clean_input_path(file_name);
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
            apply_save_extension(&mut target, filter, None);
            Some(vec![target])
        }
    }
}

/// File in the roaming folder storing the most recently visited/used directories (newest first,
/// one per line) so subsequent Open/Save dialogs open at the latest folder and the sidebar History
/// group includes folders chosen in Browse / Download / Save dialogs across processes.
const LAST_DIR_FILE: &str = "last_dialog_dir.txt";
pub(crate) const DIALOG_HISTORY_MAX: usize = 20;

fn last_dir_file() -> Option<PathBuf> {
    crate::platform::paths::roaming_file(LAST_DIR_FILE)
}

fn read_recent_dirs_from(file: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if !dirs.iter().any(|p| arke_core::path::same(p, &path)) {
            dirs.push(path);
        }
        if dirs.len() >= DIALOG_HISTORY_MAX {
            break;
        }
    }
    dirs
}

fn read_last_dir_from(file: &Path) -> Option<PathBuf> {
    read_recent_dirs_from(file).into_iter().next()
}

fn write_last_dir_to(file: &Path, dir: &Path) -> std::io::Result<()> {
    let Some(text) = dir.to_str() else {
        return Ok(());
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let mut lines: Vec<String> = vec![trimmed.to_owned()];
    for existing in read_recent_dirs_from(file) {
        if arke_core::path::same(&existing, dir) {
            continue;
        }
        if let Some(s) = existing.to_str() {
            let s = s.trim();
            if !s.is_empty() {
                lines.push(s.to_owned());
            }
        }
        if lines.len() >= DIALOG_HISTORY_MAX {
            break;
        }
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = lines.join("\n");
    // Per-process temp file so concurrent writes from the main app and `--browse-dialog` never
    // collide on Windows rename.
    let tmp = file.with_extension(format!("txt.{}.tmp", std::process::id()));
    let res = arke_core::fs::replace_file(file, &tmp, content.as_bytes());
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Clears cross-process dialog history (`last_dialog_dir.txt`). No-op in unit tests.
pub(crate) fn clear_recent_dirs() {
    if cfg!(test) {
        return;
    }
    if let Some(file) = last_dir_file()
        && let Err(err) = std::fs::remove_file(&file)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("failed to clear {}: {err}", file.display());
    }
}

/// Returns recent directories stored in `last_dialog_dir.txt` (newest first). Empty in unit tests.
pub(crate) fn read_recent_dirs() -> Vec<PathBuf> {
    if cfg!(test) {
        return Vec::new();
    }
    last_dir_file().map_or_default(|f| read_recent_dirs_from(&f))
}

/// Merges cross-process dialog history ahead of `settings.recent`, deduplicating paths and
/// keeping at most `limit` entries.
pub(crate) fn merge_history_dirs(
    dialog_dirs: impl IntoIterator<Item = PathBuf>,
    settings_recent: impl IntoIterator<Item = PathBuf>,
    limit: usize,
) -> Vec<PathBuf> {
    let mut merged: Vec<PathBuf> = Vec::new();
    for dir in dialog_dirs.into_iter().chain(settings_recent) {
        if !merged.iter().any(|p| arke_core::path::same(p, &dir)) {
            merged.push(dir);
            if merged.len() >= limit {
                break;
            }
        }
    }
    merged
}

/// Persists `dir` atomically to `last_dialog_dir.txt` so separate `--browse-dialog` processes see
/// it immediately without waiting for `settings.json` debounce or risking cross-process overwrites.
pub(crate) fn remember_last_dir(dir: &Path) {
    if cfg!(test) || !dir.is_dir() {
        return;
    }
    if let Some(file) = last_dir_file()
        && let Err(err) = write_last_dir_to(&file, dir)
    {
        log::warn!("failed to write {}: {err}", file.display());
    }
}

/// Chooses the opening folder for an Open/Save dialog: saved last directory first, then
/// `settings.recent`, then the caller's `requested` folder, and finally the current directory.
pub(crate) fn resolve_initial_dir(
    saved: Option<PathBuf>,
    recent: Option<PathBuf>,
    requested: Option<PathBuf>,
) -> PathBuf {
    saved
        .filter(|p| p.is_dir())
        .or_else(|| recent.filter(|p| p.is_dir()))
        .or_else(|| requested.filter(|p| p.is_dir()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Resolves the opening folder for a live Open/Save dialog using the persisted roaming file.
pub(crate) fn resolve_dialog_initial_dir(
    recent: Option<PathBuf>,
    requested: Option<PathBuf>,
) -> PathBuf {
    let saved = if cfg!(test) {
        None
    } else {
        last_dir_file().and_then(|f| read_last_dir_from(&f))
    };
    resolve_initial_dir(saved, recent, requested)
}

fn dir_to_remember(mode: BrowseMode, current_dir: &Path, paths: &[PathBuf]) -> PathBuf {
    if let Some(first) = paths.first() {
        if matches!(mode, BrowseMode::PickFolder) && first.is_dir() {
            return first.clone();
        }
        if let Some(parent) = first.parent()
            && parent.is_dir()
        {
            return parent.to_path_buf();
        }
    }
    current_dir.to_path_buf()
}

#[derive(Clone, Debug)]
pub(crate) enum BrowseDialogEvent {
    Done,
    RevealFile(PathBuf),
    OpenFolder(PathBuf),
}

pub(crate) type BrowseDone = Rc<dyn Fn(BrowseDialogReply, &mut App)>;

pub(crate) struct BrowseDialogFooter {
    request: BrowseDialogRequest,
    filter_index: usize,
    filter_menu_open: bool,
    name_input: Entity<TextInput>,
    confirm_overwrite: Option<PathBuf>,
    current_dir: PathBuf,
    selected: Vec<PathBuf>,
    last_revealed: Option<PathBuf>,
    reveal_task: Option<gpui::Task<()>>,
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
        if matches!(
            request.mode,
            BrowseMode::Save | BrowseMode::Open | BrowseMode::OpenMulti
        ) {
            window.focus(&focus, cx);
        }
        let filter_index = if request.filters.is_empty() {
            0
        } else {
            request.filter_index.min(request.filters.len() - 1)
        };
        Self {
            request,
            filter_index,
            filter_menu_open: false,
            name_input,
            confirm_overwrite: None,
            current_dir: initial_dir,
            selected: Vec::new(),
            last_revealed: None,
            reveal_task: None,
            done: false,
            on_done,
            focus,
            _input_sub: input_sub,
        }
    }

    pub(crate) fn set_current_dir(&mut self, dir: PathBuf) {
        self.current_dir = dir;
    }

    pub(crate) fn sync_location(
        &mut self,
        dir: PathBuf,
        selected: Vec<(PathBuf, bool)>,
        cx: &mut Context<Self>,
    ) {
        self.current_dir = dir;
        let paths: Vec<PathBuf> = selected.iter().map(|(p, _)| p.clone()).collect();
        if paths != self.selected {
            self.selected = paths;
            let cleared_overwrite = self.confirm_overwrite.take().is_some();
            // Only overwrite the File name box when a single FILE (not a folder) is selected,
            // so navigating between parent/child folders preserves the suggested save filename.
            // Also skip overwriting when the selection matches a path the user just typed/pasted
            // so the text box does not snap/jump mid-interaction.
            if let [(single, false)] = selected.as_slice()
                && !matches!(self.request.mode, BrowseMode::PickFolder)
                && should_sync_file_name(self.last_revealed.as_deref(), single)
                && let Some(name) = single.file_name().and_then(|n| n.to_str())
            {
                self.last_revealed = None;
                let text = if matches!(self.request.mode, BrowseMode::Save)
                    && let Some(active_ext) =
                        self.active_filter().and_then(FileFilter::default_extension)
                {
                    replace_known_filter_extension(
                        name,
                        &self.request.filters,
                        self.request.default_extension.as_deref(),
                        active_ext,
                    )
                } else {
                    name.to_owned()
                };
                self.name_input
                    .update(cx, |input, cx| input.set_text(&text, cx));
            }
            if cleared_overwrite {
                cx.notify();
            }
        }
    }

    fn active_filter(&self) -> Option<&FileFilter> {
        self.request.filters.get(self.filter_index)
    }

    fn toggle_filter_menu(&mut self, cx: &mut Context<Self>) {
        self.filter_menu_open = !self.filter_menu_open;
        cx.notify();
    }

    fn select_filter(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.request.filters.len() {
            self.filter_index = ix;
        }
        if matches!(self.request.mode, BrowseMode::Save)
            && let Some(new_ext) = self.active_filter().and_then(FileFilter::default_extension)
        {
            let current = self.name_input.read(cx).text().to_owned();
            let updated = replace_known_filter_extension(
                &current,
                &self.request.filters,
                self.request.default_extension.as_deref(),
                new_ext,
            );
            if updated != current {
                self.name_input
                    .update(cx, |input, cx| input.set_text(&updated, cx));
                self.confirm_overwrite = None;
            }
        }
        self.filter_menu_open = false;
        cx.notify();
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
            InputEvent::Cancel => {
                if self.filter_menu_open {
                    self.filter_menu_open = false;
                    cx.notify();
                } else {
                    self.cancel(window, cx);
                }
            }
            InputEvent::Changed => {
                if self.confirm_overwrite.take().is_some() {
                    cx.notify();
                }
                self.reveal_task = None;
                if matches!(self.request.mode, BrowseMode::Open | BrowseMode::OpenMulti) {
                    let raw = self.name_input.read(cx).text().to_owned();
                    let cleaned = clean_input_path(&raw);
                    let candidate = PathBuf::from(cleaned);
                    if candidate.is_absolute()
                        && !self
                            .last_revealed
                            .as_deref()
                            .is_some_and(|p| arke_core::path::same(p, &candidate))
                    {
                        let check_path = candidate.clone();
                        self.reveal_task = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(REVEAL_DEBOUNCE).await;
                            let is_file = cx
                                .background_executor()
                                .spawn(async move { check_path.is_file() })
                                .await;
                            if !is_file {
                                return;
                            }
                            let _ = this.update(cx, |this, cx| {
                                if this
                                    .last_revealed
                                    .as_deref()
                                    .is_some_and(|p| arke_core::path::same(p, &candidate))
                                {
                                    return;
                                }
                                this.last_revealed = Some(candidate.clone());
                                cx.emit(BrowseDialogEvent::RevealFile(candidate));
                            });
                        }));
                    }
                }
            }
        }
    }

    fn finish(&mut self, paths: Option<Vec<PathBuf>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.done {
            return;
        }
        self.done = true;
        self.reveal_task = None;
        if let Some(chosen) = paths.as_deref() {
            let dir = dir_to_remember(self.request.mode, &self.current_dir, chosen);
            remember_last_dir(&dir);
            crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
                s.update(|st| st.remember(&dir), cx);
            });
        }
        let reply = BrowseDialogReply {
            paths,
            filter_index: self.filter_index,
        };
        (self.on_done)(reply, cx);
        cx.emit(BrowseDialogEvent::Done);
        window.defer(cx, |window, _| window.remove_window());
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
        let cleaned = clean_input_path(&name);
        if matches!(
            self.request.mode,
            BrowseMode::Open | BrowseMode::OpenMulti | BrowseMode::Save
        ) && !cleaned.is_empty()
        {
            let candidate = Path::new(cleaned);
            let raw_path = if candidate.is_absolute() {
                candidate.to_path_buf()
            } else {
                self.current_dir.join(candidate)
            };
            if raw_path.is_dir() {
                self.current_dir.clone_from(&raw_path);
                let restored = if matches!(self.request.mode, BrowseMode::Save) {
                    self.request.default_name.clone().unwrap_or_default()
                } else {
                    String::new()
                };
                self.name_input
                    .update(cx, |input, cx| input.set_text(&restored, cx));
                self.last_revealed = None;
                self.reveal_task = None;
                self.confirm_overwrite = None;
                cx.emit(BrowseDialogEvent::OpenFolder(raw_path));
                return;
            }
        }
        let Some(mut paths) = resolve_paths(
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
            && let Some(target) = paths.first_mut()
        {
            if let Some(matched_ix) =
                match_filter_by_extension(target, &self.request.filters, self.filter_index)
            {
                self.filter_index = matched_ix;
            }
            apply_save_extension(
                target,
                self.active_filter(),
                self.request.default_extension.as_deref(),
            );
        }
        if matches!(self.request.mode, BrowseMode::Open | BrowseMode::OpenMulti)
            && let [only] = paths.as_slice()
            && only.is_dir()
        {
            let folder = only.clone();
            self.name_input
                .update(cx, |input, cx| input.set_text("", cx));
            self.last_revealed = None;
            self.reveal_task = None;
            cx.emit(BrowseDialogEvent::OpenFolder(folder));
            return;
        }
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
                                this.toggle_filter_menu(cx);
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

impl BrowseDialogFooter {
    fn filter_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.filter_menu_open {
            return None;
        }
        let entries: Vec<String> = if self.request.filters.is_empty() {
            vec!["All Files (*.*)".to_owned()]
        } else {
            self.request.filters.iter().map(FileFilter::label).collect()
        };
        let rows = entries.into_iter().enumerate().map(|(ix, label)| {
            let active = ix == self.filter_index;
            let short = compact_filter_label(&label);
            div()
                .id(("browse-filter-opt", ix))
                .debug_selector(move || format!("browse-filter-opt-{ix}"))
                .w_full()
                .px(theme::s_12())
                .py(theme::s_8())
                .rounded(theme::r_4())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .cursor_pointer()
                .when(active, |d| d.bg(theme::signal_tint()))
                .hover(|s| s.bg(theme::wash()))
                .tooltip(crate::workspace::tooltip(label))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.select_filter(ix, cx);
                }))
                .child(
                    div()
                        .w(theme::icon_sm())
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(active, |d| {
                            d.child(
                                gpui::svg()
                                    .path(crate::assets::Icon::Check.path())
                                    .size(theme::icon_sm())
                                    .text_color(theme::signal()),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme::fs_13())
                        .text_color(if active {
                            theme::text()
                        } else {
                            theme::text_muted()
                        })
                        .child(short),
                )
        });
        Some(
            div()
                .id("browse-filter-menu")
                .occlude()
                .absolute()
                .left(theme::scaled_px(132.))
                .bottom_full()
                .mb(theme::s_4())
                .w(theme::scaled_px(420.))
                .max_h(theme::scaled_px(260.))
                .overflow_y_scroll()
                .p(theme::s_4())
                .rounded(theme::r_8())
                .bg(theme::overlay())
                .border_1()
                .border_color(theme::line())
                .shadow(theme::elev_float())
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .children(rows)
                .into_any_element(),
        )
    }
}

impl Render for BrowseDialogFooter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("browse-dialog-footer")
            .relative()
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
            .children(self.filter_menu(cx))
    }
}

/// Delay before auto-revealing a pasted/typed absolute path in the Open dialog, so rapid edits
/// collapse into a single navigation and the text input stays smooth.
const REVEAL_DEBOUNCE: Duration = Duration::from_millis(120);

/// Returns `false` when `selected` is the file the user just revealed by typing/pasting its full
/// path, so `sync_location` does not snap the input back to just the file name.
fn should_sync_file_name(last_revealed: Option<&Path>, selected: &Path) -> bool {
    !last_revealed.is_some_and(|p| arke_core::path::same(p, selected))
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
            resolve_paths(BrowseMode::PickFolder, dir, "", &[], None,),
            Some(vec![dir.to_path_buf()])
        );
    }

    #[test]
    fn clean_input_path_strips_surrounding_quotes_and_whitespace() {
        assert_eq!(
            clean_input_path("  \"/tmp/test/song.flac\"  "),
            "/tmp/test/song.flac"
        );
        assert_eq!(clean_input_path("  song.flac "), "song.flac");
        assert_eq!(clean_input_path("\"\""), "");
        assert_eq!(clean_input_path("\""), "\"");
    }

    #[test]
    fn resolve_paths_prefers_pasted_quoted_path_over_selection() {
        let dir = Path::new("/tmp/test");
        let pasted = "/tmp/other/upload.png";
        assert_eq!(
            resolve_paths(
                BrowseMode::OpenMulti,
                dir,
                &format!("\"{pasted}\""),
                &[dir.join("a.png"), dir.join("b.png")],
                None,
            ),
            Some(vec![PathBuf::from(pasted)])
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

    #[test]
    fn resolve_initial_dir_prefers_saved_then_recent_then_requested() {
        let saved = tempfile::tempdir().expect("saved dir");
        let recent = tempfile::tempdir().expect("recent dir");
        let requested = tempfile::tempdir().expect("requested dir");
        let missing = PathBuf::from("/definitely/missing/archas_dialog_dir");

        assert_eq!(
            resolve_initial_dir(
                Some(saved.path().to_path_buf()),
                Some(recent.path().to_path_buf()),
                Some(requested.path().to_path_buf()),
            ),
            saved.path()
        );
        assert_eq!(
            resolve_initial_dir(
                Some(missing.clone()),
                Some(recent.path().to_path_buf()),
                Some(requested.path().to_path_buf()),
            ),
            recent.path()
        );
        assert_eq!(
            resolve_initial_dir(
                Some(missing.clone()),
                Some(missing),
                Some(requested.path().to_path_buf()),
            ),
            requested.path()
        );
    }

    #[test]
    fn last_dir_round_trips_atomically() {
        let root = tempfile::tempdir().expect("temp root");
        let state_file = root.path().join("nested").join(LAST_DIR_FILE);
        let chosen = root.path().join("work");
        let second = root.path().join("downloads");
        std::fs::create_dir_all(&chosen).expect("create chosen dir");
        std::fs::create_dir_all(&second).expect("create second dir");

        write_last_dir_to(&state_file, &chosen).expect("write first dir");
        assert_eq!(read_last_dir_from(&state_file), Some(chosen.clone()));
        write_last_dir_to(&state_file, &second).expect("write second dir");
        assert_eq!(read_last_dir_from(&state_file), Some(second.clone()));
        write_last_dir_to(&state_file, &chosen).expect("re-write first dir");
        assert_eq!(
            read_recent_dirs_from(&state_file),
            vec![chosen.clone(), second.clone()]
        );

        let merged = merge_history_dirs(
            vec![chosen.clone(), second.clone()],
            vec![second, root.path().join("other")],
            10,
        );
        assert_eq!(
            merged,
            vec![
                chosen,
                root.path().join("downloads"),
                root.path().join("other")
            ]
        );
    }

    #[test]
    fn dir_to_remember_handles_save_absolute_path_and_pick_folder() {
        let current = tempfile::tempdir().expect("current dir");
        let other = tempfile::tempdir().expect("other dir");

        assert_eq!(
            dir_to_remember(
                BrowseMode::Save,
                current.path(),
                &[other.path().join("report.docx")],
            ),
            other.path()
        );
        assert_eq!(
            dir_to_remember(
                BrowseMode::PickFolder,
                current.path(),
                &[other.path().to_path_buf()],
            ),
            other.path()
        );
        assert_eq!(
            dir_to_remember(
                BrowseMode::Save,
                current.path(),
                &[PathBuf::from("/definitely/missing/file.docx")],
            ),
            current.path()
        );
    }

    #[test]
    fn should_sync_file_name_skips_last_revealed_path() {
        let revealed = Path::new("/tmp/docs/report.pdf");
        let other = Path::new("/tmp/docs/notes.txt");

        assert!(!should_sync_file_name(Some(revealed), revealed));
        assert!(should_sync_file_name(Some(revealed), other));
        assert!(should_sync_file_name(None, revealed));
    }

    #[test]
    fn apply_save_extension_handles_dotted_names_and_all_files() {
        let pdf = FileFilter {
            name: "PDF (*.pdf)".into(),
            extensions: vec!["pdf".into()],
        };
        let all = FileFilter {
            name: "All Files (*.*)".into(),
            extensions: vec!["*".into()],
        };

        let mut signed = PathBuf::from("167.20261217_KH_ngay_23.12.2026_-_final-signed");
        apply_save_extension(&mut signed, Some(&pdf), None);
        assert_eq!(
            signed,
            PathBuf::from("167.20261217_KH_ngay_23.12.2026_-_final-signed.pdf")
        );

        let mut report = PathBuf::from("Bao_cao_28.12");
        apply_save_extension(&mut report, Some(&pdf), None);
        assert_eq!(report, PathBuf::from("Bao_cao_28.12.pdf"));

        let mut notes = PathBuf::from("notes.txt");
        apply_save_extension(&mut notes, Some(&all), Some("pdf"));
        assert_eq!(notes, PathBuf::from("notes.txt"));

        let mut upper = PathBuf::from("report.PDF");
        apply_save_extension(&mut upper, Some(&pdf), None);
        assert_eq!(upper, PathBuf::from("report.PDF"));

        let mut no_ext_all = PathBuf::from("notes");
        apply_save_extension(&mut no_ext_all, Some(&all), Some("pdf"));
        assert_eq!(no_ext_all, PathBuf::from("notes.pdf"));
    }

    #[test]
    fn replace_known_filter_extension_syncs_save_name() {
        let filters = vec![
            FileFilter {
                name: "Word Document (*.docx)".into(),
                extensions: vec!["docx".into()],
            },
            FileFilter {
                name: "Word 97-2003 Document (*.doc)".into(),
                extensions: vec!["doc".into()],
            },
            FileFilter {
                name: "PDF (*.pdf)".into(),
                extensions: vec!["pdf".into()],
            },
        ];

        assert_eq!(
            replace_known_filter_extension("Report.docx", &filters, Some("docx"), "pdf"),
            "Report.pdf"
        );
        assert_eq!(
            replace_known_filter_extension(
                "Dang Minh Khoa's Confirmation Letter.docx",
                &filters,
                Some("doc"),
                "doc"
            ),
            "Dang Minh Khoa's Confirmation Letter.doc"
        );
        assert_eq!(
            replace_known_filter_extension("Bao_cao_28.12", &filters, Some("docx"), "pdf"),
            "Bao_cao_28.12"
        );
        assert_eq!(
            replace_known_filter_extension(
                r"D:\Work\Report.v2.DOCX",
                &filters,
                Some("docx"),
                "pdf"
            ),
            r"D:\Work\Report.v2.pdf"
        );
        assert_eq!(
            replace_known_filter_extension("Report.docx", &filters, Some("docx"), "*"),
            "Report.docx"
        );
    }

    #[test]
    fn match_filter_by_extension_switches_index_on_explicit_type() {
        let filters = vec![
            FileFilter {
                name: "Word Document (*.docx)".into(),
                extensions: vec!["docx".into()],
            },
            FileFilter {
                name: "All Files (*.*)".into(),
                extensions: vec!["*".into()],
            },
            FileFilter {
                name: "Word 97-2003 Document (*.doc)".into(),
                extensions: vec!["doc".into()],
            },
            FileFilter {
                name: "PDF (*.pdf)".into(),
                extensions: vec!["pdf".into()],
            },
        ];

        assert_eq!(
            match_filter_by_extension(Path::new("Letter.docx"), &filters, 2),
            Some(0)
        );
        assert_eq!(
            match_filter_by_extension(Path::new("Letter.PDF"), &filters, 0),
            Some(3)
        );
        assert_eq!(
            match_filter_by_extension(Path::new("Letter.docx"), &filters, 0),
            None
        );
        assert_eq!(
            match_filter_by_extension(Path::new("Letter.docx"), &filters, 1),
            None
        );
        assert_eq!(
            match_filter_by_extension(Path::new("Letter.xyz"), &filters, 2),
            None
        );
    }
}
