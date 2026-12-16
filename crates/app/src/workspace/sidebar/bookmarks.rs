//! User-defined bookmark groups (OneCommander-style): collapsible groups with a `⋯` options menu
//! and a 1-click `+` button that bookmarks the active pane's current folder, inline rename for
//! groups and bookmarks, drag-and-drop (folders, tabs, and reordering within or across groups),
//! and full keyboard navigation.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use arke_ui::components::{IconButton, IconButtonSize};
use gpui::{
    AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle,
    Focusable as _, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Subscription, Window,
    div, prelude::*, px, svg,
};
use rust_i18n::t;

use super::favorites::favorite_default;
use super::sections::{section_id, section_rule};
use super::{
    FileDropTarget as _, Sidebar, SidebarAction, SidebarEvent, SidebarRow, display_name,
    place_icon, row,
};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::drop_policy::{Highlight, Insert, Role, Target as DropTarget};
use crate::explorer::{Added, DropPlace, Edges, Look, TakesDrops as _};
use crate::key_reorder::KeyMove;
use crate::layout::Item;
use crate::layout::marks::Mark;
use crate::settings::{BookmarkGroup, BookmarkItem, SettingsStore, SidebarSection};
use crate::shell::Place;
use crate::text_input::{InputEvent, TextInput};
use crate::theme;
use crate::workspace::arrange;
use crate::workspace::sidebar_keys::{BookmarkNav, NavRow};
use crate::workspace::{DraggedTab, TooltipBelowExt as _, Workspace};

/// Pointer drift tolerance before a hover mark clears when leaving the target.
const DROP_REACH: f32 = 6.;

/// A bookmark row being dragged within its group or to another group.
#[derive(Clone, Debug)]
pub(crate) struct DraggedBookmark {
    pub(super) group_id: u64,
    pub(super) path: PathBuf,
    pub(super) label: SharedString,
    pub(super) is_file: bool,
}

/// Visual insertion mark while dragging a bookmark, tab, or folder over a bookmark group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BookmarkDropMark {
    pub(super) group_id: u64,
    /// Row index to insert relative to (`None` = header / top of group).
    pub(super) ix: Option<usize>,
    pub(super) before: bool,
}

/// Per-sidebar bookmark drag state and flash cue.
#[derive(Default)]
pub(in crate::workspace) struct BookmarkState {
    /// Hover mark from `DraggedBookmark` or `DraggedTab`.
    pub(super) drag_mark: Option<BookmarkDropMark>,
    /// Last pointer position when `drag_mark` was updated.
    last_hover_at: Option<Point<Pixels>>,
    /// Hover mark from `DraggedFiles` or `ExternalPaths` via `explorer::hovered_at`.
    file_mark: Option<BookmarkDropMark>,
    /// Last bookmark added or already-present when pressing `+`, flashed with `motion::FLASH`.
    flash: HashMap<(u64, PathBuf), u64>,
    flash_serial: u64,
    /// Last group id toggled, for the chevron turn and drop-in animation.
    cue: Option<(u64, crate::motion::Cue)>,
}

impl BookmarkState {
    /// Synchronizes hover insertion marks with the active drag and pointer position each frame.
    pub(in crate::workspace) fn frame(&mut self, window: &Window, cx: &App) {
        if !cx.has_active_drag() {
            self.clear_drop();
            return;
        }
        let pos = window.mouse_position();
        if self.drag_mark.is_some()
            && !self.last_hover_at.is_some_and(|at| {
                (at.x - pos.x).abs() <= px(DROP_REACH) && (at.y - pos.y).abs() <= px(DROP_REACH)
            })
        {
            self.drag_mark = None;
            self.last_hover_at = None;
        }
        self.file_mark = crate::explorer::hovered_at(pos, cx).and_then(|place| {
            let Highlight::Insert(at) = place.decision.highlight else {
                return None;
            };
            parse_file_drop_mark(&place.key, at)
        });
    }

    /// Clears both drag and file insertion marks.
    pub(in crate::workspace) fn clear_drop(&mut self) {
        self.drag_mark = None;
        self.last_hover_at = None;
        self.file_mark = None;
    }

    fn active_mark(&self, cx: &App) -> Option<BookmarkDropMark> {
        if !cx.has_active_drag() {
            return None;
        }
        self.drag_mark.or(self.file_mark)
    }

    fn set_drag_mark(&mut self, mark: BookmarkDropMark, at: Point<Pixels>) -> bool {
        let changed = self.drag_mark != Some(mark);
        self.drag_mark = Some(mark);
        self.last_hover_at = Some(at);
        changed
    }

    /// Marks `(group_id, path)` to flash on the next render.
    pub(super) fn flash(&mut self, group_id: u64, path: PathBuf) {
        self.flash_serial = self.flash_serial.wrapping_add(1);
        self.flash.insert((group_id, path), self.flash_serial);
    }

    fn flash_serial_of(&self, group_id: u64, path: &Path) -> Option<u64> {
        self.flash.get(&(group_id, path.to_path_buf())).copied()
    }

    fn fire_cue(&mut self, group_id: u64) {
        if let Some((prev, cue)) = self.cue.as_mut()
            && *prev == group_id
        {
            cue.fire();
        } else {
            let mut cue = crate::motion::Cue::default();
            cue.fire();
            self.cue = Some((group_id, cue));
        }
    }
}

fn parse_file_drop_mark(key: &str, at: Insert) -> Option<BookmarkDropMark> {
    if let Some(rest) = key.strip_prefix("bm-h:") {
        let group_id = rest.parse().ok()?;
        return Some(BookmarkDropMark {
            group_id,
            ix: None,
            before: false,
        });
    }
    let rest = key
        .strip_prefix("bm-r:")
        .or_else(|| key.strip_prefix("bm-f:"))?;
    let (group_str, rest) = rest.split_once(':')?;
    let ix_str = rest.split_once(':').map_or(rest, |(i, _)| i);
    let group_id = group_str.parse().ok()?;
    let ix = ix_str.parse().ok()?;
    Some(BookmarkDropMark {
        group_id,
        ix: Some(ix),
        before: !matches!(at, Insert::After),
    })
}

/// Horizontal insertion line drawn at the top or bottom edge of a bookmark row or heading.
fn bookmark_insertion_mark(before: bool) -> AnyElement {
    let bar = div()
        .absolute()
        .left(theme::s_4())
        .right(theme::s_4())
        .h(px(2.))
        .rounded(theme::R_FULL)
        .bg(theme::signal());
    let bar = if before {
        bar.top(px(-2.))
    } else {
        bar.bottom(px(-2.))
    };
    bar.debug_selector(|| "bm-insertion-mark".to_owned())
        .into_any_element()
}

/// A bookmark group being renamed inline.
pub(in crate::workspace) struct GroupRename {
    id: u64,
    input: Entity<TextInput>,
    back: Option<FocusHandle>,
    _subscriptions: [Subscription; 2],
}

/// A bookmark item inside a group being renamed inline.
pub(in crate::workspace) struct BookmarkRename {
    group_id: u64,
    path: PathBuf,
    default: String,
    input: Entity<TextInput>,
    back: Option<FocusHandle>,
    _subscriptions: [Subscription; 2],
}

/// Lightweight chip following the pointer while dragging a bookmark row.
struct BookmarkDragPreview {
    bookmark: DraggedBookmark,
}

impl Render for BookmarkDragPreview {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let icon = if self.bookmark.is_file {
            Icon::PageLine
        } else {
            Icon::Folder
        };
        let label = self.bookmark.label.clone();
        let run = gpui::TextRun {
            len: label.len(),
            font: theme::ui_font_at(gpui::FontWeight::NORMAL),
            color: gpui::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let width = window
            .text_system()
            .shape_line(label.clone(), theme::fs_14(), &[run], None)
            .width;
        let row_w =
            (theme::s_8() * 2. + theme::icon() + theme::s_8() + width).min(theme::s_32() * 8.);
        div()
            .h(theme::h_row_side())
            .w(row_w)
            .px(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(crate::assets::tinted(
                icon,
                theme::icon(),
                theme::text_muted(),
            ))
            .child(div().flex_1().min_w_0().truncate().child(label))
    }
}

/// The `+` button in the empty `Bookmarks` header to create the first group.
fn empty_add_group_button(cx: &mut Context<Sidebar>) -> impl IntoElement + use<> {
    IconButton::new(
        "bookmarks-new-group",
        Icon::Plus,
        t!("sidebar.new_group").into_owned(),
    )
    .size(IconButtonSize::Compact)
    .icon_color(theme::text_subtle())
    .into_div()
    .debug_selector(|| "bookmarks-new-group".to_owned())
    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
        cx.emit(SidebarEvent::Action(SidebarAction::BookmarkGroupNew));
    }))
    .tooltip_below(t!("sidebar.new_group"))
}

/// The `⋯` options button on a bookmark group header.
fn group_more_button(group_id: u64, cx: &mut Context<Sidebar>) -> impl IntoElement + use<> {
    let last_pos: Rc<Cell<Option<Point<Pixels>>>> = Rc::new(Cell::new(None));
    let pos_down = Rc::clone(&last_pos);
    IconButton::new(
        ("bm-group-more", group_id),
        Icon::More,
        t!("sidebar.group_options").into_owned(),
    )
    .size(IconButtonSize::Compact)
    .icon_color(theme::text_subtle())
    .into_div()
    .debug_selector(move || format!("bm-group-more-{group_id}"))
    .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, _| {
        pos_down.set(Some(e.position));
    })
    .on_click(cx.listener(move |_, e: &ClickEvent, _, cx| {
        let pos = last_pos.get().unwrap_or_else(|| e.position());
        let items = bookmark_group_menu(group_id, cx);
        cx.emit(SidebarEvent::OpenMenu {
            position: pos,
            items,
        });
    }))
    .tooltip_below(t!("sidebar.group_options"))
}

/// The 1-click `+` button on a bookmark group header that bookmarks the active folder.
fn group_add_button(
    group_id: u64,
    enabled: bool,
    cx: &mut Context<Sidebar>,
) -> impl IntoElement + use<> {
    IconButton::new(
        ("bm-group-add", group_id),
        Icon::Plus,
        t!("sidebar.group_add_current").into_owned(),
    )
    .size(IconButtonSize::Compact)
    .icon_color(theme::text_subtle())
    .disabled(!enabled)
    .into_div()
    .debug_selector(move || format!("bm-group-add-{group_id}"))
    .when(enabled, |d| {
        d.on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
            cx.emit(SidebarEvent::Action(SidebarAction::BookmarkAddCurrent(
                group_id,
            )));
        }))
    })
    .tooltip_below(t!("sidebar.group_add_current"))
}

/// Builds the compact `⋯` options menu for a bookmark group (OneCommander order).
pub(in crate::workspace) fn bookmark_group_menu(group_id: u64, cx: &App) -> Vec<SidebarRow> {
    let groups =
        SettingsStore::try_global(cx).map_or(&[][..], |s| &s.read(cx).settings.bookmark_groups);
    let count = groups.len();
    let Some(at) = groups.iter().position(|g| g.id == group_id) else {
        return Vec::new();
    };
    let mut items = vec![row(
        t!("sidebar.group_rename"),
        SidebarAction::BookmarkGroupRename(group_id),
    )];
    if at > 0 {
        items.push(row(
            t!("sidebar.group_move_up"),
            SidebarAction::BookmarkGroupMove {
                id: group_id,
                to: KeyMove::Earlier,
            },
        ));
    }
    if at + 1 < count {
        items.push(row(
            t!("sidebar.group_move_down"),
            SidebarAction::BookmarkGroupMove {
                id: group_id,
                to: KeyMove::Later,
            },
        ));
    }
    if at > 0 {
        items.push(row(
            t!("sidebar.group_move_top"),
            SidebarAction::BookmarkGroupMove {
                id: group_id,
                to: KeyMove::First,
            },
        ));
    }
    if at + 1 < count {
        items.push(row(
            t!("sidebar.group_move_bottom"),
            SidebarAction::BookmarkGroupMove {
                id: group_id,
                to: KeyMove::Last,
            },
        ));
    }
    items.push(row(
        t!("sidebar.new_group"),
        SidebarAction::BookmarkGroupNew,
    ));
    items.push(row(
        t!("sidebar.group_delete"),
        SidebarAction::BookmarkGroupDelete(group_id),
    ));
    items
}

/// Right-click / Shift+F10 menu on a group header: group options plus sidebar section commands
/// (`Hide Bookmarks`, `Show hidden items ›`, etc.).
fn bookmark_group_context_menu(group_id: u64, cx: &App) -> Vec<SidebarRow> {
    let mut items = bookmark_group_menu(group_id, cx);
    let shown = arrange::sidebar_shown(cx);
    items.extend(arrange::item_rows(Item::Bookmarks, &shown));
    items.extend(Workspace::sidebar_space_menu(cx));
    items
}

/// Builds the context menu for a bookmark row inside `group_id`.
pub(in crate::workspace) fn bookmark_item_menu(
    group_id: u64,
    item: &BookmarkItem,
    group_count: usize,
) -> Vec<SidebarRow> {
    let path = item.path.clone();
    let mut items = if item.is_file {
        vec![
            row(t!("menu.open"), SidebarAction::OpenFile(path.clone())),
            row(
                t!("menu.open_file_location"),
                SidebarAction::RevealFile(path.clone()),
            ),
        ]
    } else {
        vec![
            row(
                t!("sidebar.open_in_new_tab"),
                SidebarAction::OpenInNewTab(path.clone()),
            ),
            row(
                t!("menu.open_in_split"),
                SidebarAction::OpenInSplit(path.clone()),
            ),
            row(
                t!("menu.open_new_window"),
                SidebarAction::OpenInNewWindow(path.clone()),
            ),
        ]
    };
    items.push(row(
        t!("menu.rename"),
        SidebarAction::BookmarkRename {
            group_id,
            path: path.clone(),
        },
    ));
    if group_count > 1 {
        items.push(row(
            t!("sidebar.move_to_group"),
            SidebarAction::BookmarkMoveToGroupMenu {
                from_group: group_id,
                path: path.clone(),
            },
        ));
    }
    items.push(row(
        t!("sidebar.remove_bookmark"),
        SidebarAction::BookmarkRemove {
            group_id,
            path: path.clone(),
        },
    ));
    items.push(row(
        t!("menu.copy_path"),
        SidebarAction::CopyPath(path.clone()),
    ));
    items.push(row(
        t!("menu.properties"),
        SidebarAction::Properties(path, !item.is_file),
    ));
    items
}

/// Display label for a bookmark item inside a group.
fn bookmark_label(
    item: &BookmarkItem,
    place_names: &crate::place_names::Names,
    places: &[Place],
) -> String {
    if let Some(custom) = item.name.as_deref()
        && !custom.is_empty()
    {
        return custom.to_owned();
    }
    if item.is_file {
        display_name(&item.path)
    } else {
        favorite_default(place_names, places, &item.path)
    }
}

/// Drop place that inserts dragged folders into `group_id` at `ix`.
fn bookmark_gap_place(
    group_id: u64,
    ix: usize,
    key: String,
    ws: gpui::WeakEntity<Workspace>,
) -> DropPlace {
    DropPlace::new(DropTarget::FavoritesGap, Workspace::tab_target(&ws))
        .key(key)
        .look(Look::Not)
        .on_add(move |added, _, cx| {
            if let Added::Favorites { folders, .. } = added {
                let _ = ws.update(cx, |ws, cx| {
                    ws.add_bookmarks_to_group(group_id, &folders, Some(ix), cx);
                });
            }
        })
}

/// Drop place for a folder bookmark row: middle drops into the folder, edges insert into the group.
fn bookmark_folder_drop_place(
    group_id: u64,
    ix: usize,
    path: &Path,
    ws: gpui::WeakEntity<Workspace>,
) -> DropPlace {
    DropPlace::folder(path, Role::Favorite, Workspace::tab_target(&ws))
        .edges(Edges::TopBottom)
        .key(format!("bm-r:{group_id}:{ix}:{}", path.display()))
        .on_add(move |added, _, cx| {
            if let Added::Favorites { folders, at } = added {
                let insert_at = match at {
                    Insert::After => ix + 1,
                    Insert::Before | Insert::Here => ix,
                };
                let _ = ws.update(cx, |ws, cx| {
                    ws.add_bookmarks_to_group(group_id, &folders, Some(insert_at), cx);
                });
            }
        })
}

impl Sidebar {
    /// Renders the `Bookmarks` section: either an empty header with `+` to create the first group,
    /// or all user-defined bookmark groups in order.
    pub(super) fn render_bookmark_groups(
        &self,
        current: Option<&Path>,
        rule: bool,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let (groups, empty_collapsed) = {
            let settings = &SettingsStore::global(cx).read(cx).settings;
            (
                settings.bookmark_groups.clone(),
                settings.is_collapsed(SidebarSection::Bookmarks),
            )
        };
        if groups.is_empty() {
            if rule {
                out.push(section_rule(section_id(SidebarSection::Bookmarks).0));
            }
            let header = self
                .section_header(
                    SidebarSection::Bookmarks,
                    empty_collapsed,
                    vec![empty_add_group_button(cx).into_any_element()],
                    cx,
                )
                .into_any_element();
            out.push(header);
            return;
        }
        let group_count = groups.len();
        let can_add_current = current.is_some();
        for (g_ix, group) in groups.iter().enumerate() {
            if rule || g_ix > 0 {
                out.push(section_rule("bookmarks-header"));
            }
            self.render_bookmark_group(
                group,
                g_ix == 0,
                group_count,
                can_add_current,
                current,
                out,
                cx,
            );
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "group header with inline rename, drop targets and flat bookmark rows read top to bottom"
    )]
    fn render_bookmark_group(
        &self,
        group: &BookmarkGroup,
        is_first: bool,
        group_count: usize,
        can_add_current: bool,
        current: Option<&Path>,
        out: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let group_id = group.id;
        let renaming_group = self
            .group_rename
            .as_ref()
            .filter(|r| r.id == group_id)
            .map(|r| r.input.clone());
        let collapsed = group.collapsed
            && renaming_group.is_none()
            && self
                .bookmark_rename
                .as_ref()
                .is_none_or(|r| r.group_id != group_id);
        let turning = self
            .bookmarks
            .cue
            .as_ref()
            .filter(|(id, cue)| *id == group_id && cue.live_at(Instant::now()))
            .map(|(_, cue)| cue.serial());
        let turn = move |t: f32| {
            gpui::Transformation::rotate(gpui::percentage(if collapsed {
                0.25 * (1. - t)
            } else {
                0.25 * t
            }))
        };
        let glyph = svg()
            .path(Icon::ChevronRight.path())
            .size(theme::icon_sm())
            .text_color(theme::text_subtle());
        let glyph = match turning {
            Some(serial) => glyph
                .with_animation(
                    gpui::ElementId::Name(format!("bm-group-{group_id}-chev-{serial}").into()),
                    crate::motion::fast(),
                    move |s, t| s.with_transformation(turn(t)),
                )
                .into_any_element(),
            None => glyph.with_transformation(turn(1.)).into_any_element(),
        };
        let hover_group = SharedString::from(format!("bm-group-{group_id}"));
        let active_mark = self.bookmarks.active_mark(cx);
        let header_drop_mark = active_mark
            == Some(BookmarkDropMark {
                group_id,
                ix: None,
                before: false,
            });
        let title_el: AnyElement = match renaming_group {
            Some(input) => div()
                .flex_1()
                .min_w_0()
                .h(theme::h_row_side())
                .flex()
                .items_center()
                .px(theme::s_4())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(input)
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .child(
                    div()
                        .h(theme::h_row_side())
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(theme::s_4())
                        .px(theme::s_8())
                        .text_size(theme::fs_14())
                        .font_weight(theme::FW_STRONG)
                        .text_color(theme::text())
                        .child(div().min_w_0().truncate().child(group.name.clone()))
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .when(!collapsed, |d| {
                                    d.invisible()
                                        .group_hover(hover_group.clone(), gpui::Styled::visible)
                                })
                                .child(glyph),
                        ),
                )
                .into_any_element(),
        };
        let header = div()
            .id(("bm-group-header", group_id))
            .debug_selector(move || format!("bm-group-header-{group_id}"))
            .a11y_button(group.name.clone())
            .a11y_open_close(!collapsed, cx.entity().downgrade(), move |this, _, cx| {
                this.toggle_bookmark_group(group_id, cx);
            })
            .group(hover_group)
            // Attach the single Layout Editor handle for Item::Bookmarks to the first group header.
            .when(is_first, |d| {
                crate::layout::marks::mark(d, Mark::Item(Item::Bookmarks))
            })
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .rounded(theme::r_8())
            .cursor_pointer()
            .when(header_drop_mark, |d| {
                d.child(bookmark_insertion_mark(false))
            })
            .child(title_el)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(group_more_button(group_id, cx))
                    .child(group_add_button(group_id, can_add_current, cx)),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_bookmark_group(group_id, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let items = bookmark_group_context_menu(group_id, cx);
                    cx.emit(SidebarEvent::OpenMenu {
                        position: e.position,
                        items,
                    });
                }),
            )
            .drop_target(bookmark_gap_place(
                group_id,
                0,
                format!("bm-h:{group_id}"),
                self.workspace.clone(),
            ))
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<DraggedBookmark>, _, cx| {
                    if !e.bounds.contains(&e.event.position) {
                        return;
                    }
                    let mark = BookmarkDropMark {
                        group_id,
                        ix: None,
                        before: false,
                    };
                    if this.bookmarks.set_drag_mark(mark, e.event.position) {
                        cx.notify();
                    }
                }),
            )
            .on_drag_move(
                self.on_window(move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    if !e.bounds.contains(&e.event.position) {
                        return;
                    }
                    if this.tab_folder_at(e.drag(cx).ix, cx).is_none() {
                        return;
                    }
                    let pos = e.event.position;
                    let mark = BookmarkDropMark {
                        group_id,
                        ix: None,
                        before: false,
                    };
                    this.sidebar.update(cx, |s, cx| {
                        if s.bookmarks.set_drag_mark(mark, pos) {
                            cx.notify();
                        }
                    });
                }),
            )
            .on_drop(self.on_window(move |this, dragged: &DraggedBookmark, _, cx| {
                this.drop_bookmark_in_group(dragged, group_id, 0, cx);
            }))
            .on_drop(self.on_window(move |this, dragged: &DraggedTab, _, cx| {
                this.drop_tab_in_bookmark_group(dragged, group_id, 0, cx);
            }));

        out.push(
            self.nav_row(
                header,
                SharedString::from(format!("bm-group-{group_id}")),
                false,
                move || bookmark_group_nav_row(group_id, collapsed),
                self.workspace.clone(),
            )
            .into_any_element(),
        );

        if collapsed {
            return;
        }

        let start = out.len();
        let looks: Vec<(String, Option<Icon>)> = {
            let settings = &SettingsStore::global(cx).read(cx).settings;
            let places = self.places(cx);
            group
                .items
                .iter()
                .map(|item| {
                    let label = bookmark_label(item, &settings.place_names, places);
                    let icon = if item.is_file {
                        Some(Icon::PageLine)
                    } else {
                        places
                            .iter()
                            .find(|p| p.path == item.path)
                            .map(|p| place_icon(p.kind))
                    };
                    (label, icon)
                })
                .collect()
        };
        let customs: Vec<Option<Arc<gpui::RenderImage>>> = {
            let folders = group
                .items
                .iter()
                .filter(|item| !item.is_file)
                .map(|item| item.path.as_path());
            let mut found = self.favorite_icons(folders, theme::icon(), cx).into_iter();
            group
                .items
                .iter()
                .map(|item| {
                    if item.is_file {
                        None
                    } else {
                        found.next().flatten()
                    }
                })
                .collect()
        };

        for (ix, ((item, (label, icon)), custom)) in
            group.items.iter().zip(looks).zip(customs).enumerate()
        {
            out.push(self.render_bookmark_row(
                group_id,
                group_count,
                ix,
                item,
                label,
                icon,
                custom,
                current,
                active_mark,
                cx,
            ));
        }

        // Drop-in animation when the group was just expanded.
        if let Some((cued, cue)) = &self.bookmarks.cue
            && *cued == group_id
            && let Some(t) = self.cue_progress(cue)
        {
            let rows: Vec<AnyElement> = out.drain(start..).collect();
            out.extend(crate::motion::drop_in(rows, t));
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "bookmark row takes group metadata, item data, resolved icon, current path and drag mark"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "single flat row with inline rename, icon, click, tooltip, context menu and drag/drop"
    )]
    fn render_bookmark_row(
        &self,
        group_id: u64,
        group_count: usize,
        ix: usize,
        item: &BookmarkItem,
        label: String,
        icon: Option<Icon>,
        custom: Option<Arc<gpui::RenderImage>>,
        current: Option<&Path>,
        active_mark: Option<BookmarkDropMark>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = item.path.clone();
        let is_file = item.is_file;
        let here = !is_file && current.is_some_and(|c| arke_core::path::same(c, &path));
        let renaming = self
            .bookmark_rename
            .as_ref()
            .filter(|r| r.group_id == group_id && arke_core::path::same(&r.path, &path))
            .map(|r| r.input.clone());
        let icon_el: AnyElement = if let Some(img) = custom {
            gpui::img(img)
                .size(theme::icon())
                .flex_none()
                .into_any_element()
        } else {
            let icon_kind = icon.unwrap_or(if is_file {
                Icon::PageLine
            } else {
                Icon::Folder
            });
            crate::assets::tinted(icon_kind, theme::icon(), theme::text_muted())
        };
        let content: AnyElement = match renaming {
            Some(input) => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(input)
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(label.clone())
                .into_any_element(),
        };
        let mark_before = active_mark
            == Some(BookmarkDropMark {
                group_id,
                ix: Some(ix),
                before: true,
            });
        let mark_after = active_mark
            == Some(BookmarkDropMark {
                group_id,
                ix: Some(ix),
                before: false,
            });
        let dragged = DraggedBookmark {
            group_id,
            path: path.clone(),
            label: label.clone().into(),
            is_file,
        };
        let drops = if is_file {
            bookmark_gap_place(
                group_id,
                ix,
                format!("bm-f:{group_id}:{ix}:{}", path.display()),
                self.workspace.clone(),
            )
        } else {
            bookmark_folder_drop_place(group_id, ix, &path, self.workspace.clone())
        };
        let path_click = path.clone();
        let path_mid = path.clone();
        let item_menu_data = item.clone();
        let tooltip_path = path.display().to_string();
        let row_el = div()
            .id(SharedString::from(format!("bm-row-{group_id}-{ix}")))
            .debug_selector(move || format!("bm-row-{group_id}-{ix}"))
            .a11y_button(label)
            .relative()
            .h(theme::h_row_side())
            .px(theme::s_8())
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .cursor_pointer()
            .text_size(theme::fs_14())
            .text_color(if here {
                theme::text()
            } else {
                theme::text_muted()
            })
            .when(here, |d| {
                d.bg(theme::wash_strong()).font_weight(theme::FW_STRONG)
            })
            .when(!here, |d| d.hover(|s| s.bg(theme::wash())))
            .tooltip(crate::workspace::tooltip(tooltip_path))
            .child(icon_el)
            .child(content)
            .when(mark_before, |d| d.child(bookmark_insertion_mark(true)))
            .when(mark_after, |d| d.child(bookmark_insertion_mark(false)))
            .with_file_drop(drops, cx)
            .on_drag(dragged, |dragged, _, _, cx| {
                cx.new(|_| BookmarkDragPreview {
                    bookmark: dragged.clone(),
                })
            })
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<DraggedBookmark>, _, cx| {
                    if !e.bounds.contains(&e.event.position) {
                        return;
                    }
                    let before = is_top_half(Some(e.bounds), e.event.position.y);
                    let mark = BookmarkDropMark {
                        group_id,
                        ix: Some(ix),
                        before,
                    };
                    if this.bookmarks.set_drag_mark(mark, e.event.position) {
                        cx.notify();
                    }
                }),
            )
            .on_drag_move(
                self.on_window(move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    if !e.bounds.contains(&e.event.position) {
                        return;
                    }
                    if this.tab_folder_at(e.drag(cx).ix, cx).is_none() {
                        return;
                    }
                    let pos = e.event.position;
                    let before = is_top_half(Some(e.bounds), pos.y);
                    let mark = BookmarkDropMark {
                        group_id,
                        ix: Some(ix),
                        before,
                    };
                    this.sidebar.update(cx, |s, cx| {
                        if s.bookmarks.set_drag_mark(mark, pos) {
                            cx.notify();
                        }
                    });
                }),
            )
            .on_drop(
                self.on_window(move |this, dragged: &DraggedBookmark, _, cx| {
                    let target = this
                        .sidebar
                        .read(cx)
                        .bookmarks
                        .drag_mark
                        .filter(|m| m.group_id == group_id && m.ix == Some(ix))
                        .map_or(ix, |m| if m.before { ix } else { ix + 1 });
                    this.drop_bookmark_in_group(dragged, group_id, target, cx);
                }),
            )
            .on_drop(self.on_window(move |this, dragged: &DraggedTab, _, cx| {
                let target = this
                    .sidebar
                    .read(cx)
                    .bookmarks
                    .drag_mark
                    .filter(|m| m.group_id == group_id && m.ix == Some(ix))
                    .map_or(ix, |m| if m.before { ix } else { ix + 1 });
                this.drop_tab_in_bookmark_group(dragged, group_id, target, cx);
            }))
            .on_click(cx.listener(move |_, e: &ClickEvent, _, cx| {
                if is_file {
                    cx.emit(SidebarEvent::Action(SidebarAction::OpenFile(
                        path_click.clone(),
                    )));
                } else {
                    cx.emit(SidebarEvent::Open {
                        path: path_click.clone(),
                        modifiers: e.modifiers(),
                    });
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                    if !is_file {
                        cx.emit(SidebarEvent::OpenMiddle {
                            path: path_mid.clone(),
                            modifiers: e.modifiers,
                        });
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let items = bookmark_item_menu(group_id, &item_menu_data, group_count);
                    cx.emit(SidebarEvent::OpenMenu {
                        position: e.position,
                        items,
                    });
                }),
            );
        let nav_key = SharedString::from(format!("bm-item-{group_id}:{}", path.display()));
        let path_open = path.clone();
        let path_nav = path.clone();
        let item_for_menu = item.clone();
        let nav = self.nav_row(
            row_el,
            nav_key,
            here,
            move || NavRow {
                depth: 1,
                expanded: None,
                open: Rc::new(move |ws, window, cx| {
                    if is_file {
                        ws.open_with_shell(path_open.clone(), cx);
                    } else {
                        ws.open_clicked(path_open.clone(), gpui::Modifiers::none(), window, cx);
                    }
                }),
                expand: None,
                menu: Some(Rc::new(move |_, _| {
                    bookmark_item_menu(group_id, &item_for_menu, group_count)
                })),
                pin: None,
                section: None,
                bookmark: Some(BookmarkNav::Item {
                    group_id,
                    path: path_nav.clone(),
                    ix,
                }),
            },
            self.workspace.clone(),
        );
        match self.bookmarks.flash_serial_of(group_id, &path) {
            Some(serial) => nav
                .with_animation(
                    ("bm-flash", serial as usize),
                    gpui::Animation::new(crate::motion::FLASH),
                    |el, t| el.bg(theme::blend(theme::signal_wash(), theme::clear(), t)),
                )
                .into_any_element(),
            None => nav.into_any_element(),
        }
    }

    pub(super) fn toggle_bookmark_group(&mut self, group_id: u64, cx: &mut Context<Self>) {
        self.bookmarks.fire_cue(group_id);
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| _ = st.toggle_bookmark_group_collapsed(group_id), cx);
        });
        cx.notify();
    }
}

fn is_top_half(bounds: Option<Bounds<Pixels>>, y: Pixels) -> bool {
    let Some(bounds) = bounds else {
        return true;
    };
    y < bounds.top() + bounds.size.height / 2.
}

fn bookmark_group_nav_row(group_id: u64, collapsed: bool) -> NavRow {
    NavRow {
        depth: 0,
        expanded: Some(!collapsed),
        open: Rc::new(move |ws, _, cx| {
            ws.sidebar
                .update(cx, |s, cx| s.toggle_bookmark_group(group_id, cx));
        }),
        expand: Some(Rc::new(move |ws, want, cx| {
            if want == collapsed {
                ws.sidebar
                    .update(cx, |s, cx| s.toggle_bookmark_group(group_id, cx));
            }
        })),
        menu: Some(Rc::new(move |_, cx| {
            bookmark_group_context_menu(group_id, cx)
        })),
        pin: None,
        section: None,
        bookmark: Some(BookmarkNav::Group(group_id)),
    }
}

impl Workspace {
    fn tab_folder_at(&self, ix: usize, cx: &App) -> Option<PathBuf> {
        let tab = self.tabs.get(ix)?;
        let view = tab.view();
        if self.page_title(view.entity_id()).is_some() {
            return None;
        }
        view.read(cx).display_path().map(Path::to_path_buf)
    }

    /// Creates a new bookmark group and opens inline rename for it right away.
    pub(in crate::workspace) fn new_bookmark_group(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let default_name = t!("sidebar.new_group_default").into_owned();
        let mut id = 0;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.set_hidden(SidebarSection::Bookmarks, false);
                    st.collapsed_sections
                        .retain(|sec| *sec != SidebarSection::Bookmarks);
                    id = st.add_bookmark_group(default_name);
                },
                cx,
            );
        });
        if id != 0 {
            self.start_group_rename(id, window, cx);
        }
        cx.notify();
    }

    /// Adds the active pane's current folder to bookmark group `group_id` (1-click `+`).
    /// If already present, expands the group and flashes the existing row.
    pub(in crate::workspace) fn add_current_to_bookmark_group(
        &mut self,
        group_id: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(here) = self.sidebar_here(cx) else {
            return;
        };
        self.add_bookmarks_to_group(group_id, &[here], None, cx);
    }

    /// Adds `paths` (folders) to bookmark group `group_id` at `at` (or end when `None`), expands
    /// the group and flashes the added (or already-present) rows.
    pub(in crate::workspace) fn add_bookmarks_to_group(
        &mut self,
        group_id: u64,
        paths: &[PathBuf],
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.set_bookmark_group_collapsed(group_id, false);
                    let mut insert_at = at;
                    for path in paths {
                        if st.add_bookmark_to_group(group_id, path.clone(), false, insert_at)
                            && let Some(i) = insert_at.as_mut()
                        {
                            *i += 1;
                        }
                    }
                },
                cx,
            );
        });
        self.sidebar.update(cx, |s, cx| {
            s.bookmarks.clear_drop();
            for path in paths {
                s.bookmarks.flash(group_id, path.clone());
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Toggles `path` in `group_id` from a folder/file context menu submenu.
    pub(in crate::workspace) fn toggle_bookmark_in_group(
        &mut self,
        group_id: u64,
        path: &Path,
        is_file: bool,
        present: bool,
        cx: &mut Context<Self>,
    ) {
        if present {
            self.remove_bookmark_from_group(group_id, path, cx);
            return;
        }
        let mut added = false;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.set_bookmark_group_collapsed(group_id, false);
                    added = st.add_bookmark_to_group(group_id, path.to_path_buf(), is_file, None);
                },
                cx,
            );
        });
        if added {
            self.sidebar.update(cx, |s, cx| {
                s.bookmarks.flash(group_id, path.to_path_buf());
                cx.notify();
            });
            cx.notify();
        }
    }

    /// Deletes a bookmark group immediately and offers Undo in a toast notice.
    pub(in crate::workspace) fn delete_bookmark_group(
        &mut self,
        group_id: u64,
        cx: &mut Context<Self>,
    ) {
        let mut removed = None;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| removed = st.delete_bookmark_group(group_id), cx);
        });
        let Some((ix, group)) = removed else {
            return;
        };
        let text = t!("sidebar.group_deleted", name = group.name.as_str()).into_owned();
        let saved = group;
        self.active_view().update(cx, |view, cx| {
            view.notice.text = Some(text.clone());
            view.notice.actions = vec![crate::explorer::NoticeAction {
                text: text.clone(),
                label: t!("toast.undo").into_owned().into(),
                run: Rc::new(move |cx: &mut App| {
                    let restored = saved.clone();
                    SettingsStore::global(cx).update(cx, |s, cx| {
                        s.update(|st| st.restore_bookmark_group(ix, restored), cx);
                    });
                }),
            }];
            cx.notify();
        });
        self.sidebar.update(cx, |s, cx| {
            s.keys.tell(text);
            cx.notify();
        });
        cx.notify();
    }

    /// Removes a single bookmark from `group_id` and offers Undo in a toast notice.
    pub(in crate::workspace) fn remove_bookmark_from_group(
        &mut self,
        group_id: u64,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let mut removed = None;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| removed = st.remove_bookmark_from_group(group_id, path),
                cx,
            );
        });
        let Some((ix, item)) = removed else {
            return;
        };
        let label = item
            .name
            .clone()
            .unwrap_or_else(|| display_name(&item.path));
        let text = t!("sidebar.bookmark_removed", name = label.as_str()).into_owned();
        self.active_view().update(cx, |view, cx| {
            view.notice.text = Some(text.clone());
            view.notice.actions = vec![crate::explorer::NoticeAction {
                text: text.clone(),
                label: t!("toast.undo").into_owned().into(),
                run: Rc::new(move |cx: &mut App| {
                    let restored = item.clone();
                    SettingsStore::global(cx).update(cx, |s, cx| {
                        s.update(
                            |st| st.restore_bookmark_in_group(group_id, ix, restored),
                            cx,
                        );
                    });
                }),
            }];
            cx.notify();
        });
        self.sidebar.update(cx, |s, cx| {
            s.keys.tell(text);
            cx.notify();
        });
        cx.notify();
    }

    /// Moves a bookmark group up, down, to top, or to bottom.
    pub(in crate::workspace) fn move_bookmark_group(
        &mut self,
        group_id: u64,
        to: KeyMove,
        cx: &mut Context<Self>,
    ) {
        let mut moved = None;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| moved = st.move_bookmark_group(group_id, to), cx);
        });
        if let Some((place, count)) = moved {
            self.sidebar.update(cx, |s, cx| {
                s.keys.tell(crate::key_reorder::position_text(place, count));
                cx.notify();
            });
            cx.notify();
        }
    }

    /// Moves a bookmark from `from_group` to `to_group` at `to_index`.
    pub(in crate::workspace) fn drop_bookmark_in_group(
        &mut self,
        dragged: &DraggedBookmark,
        to_group: u64,
        to_index: usize,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.set_bookmark_group_collapsed(to_group, false);
                    changed = st.move_bookmark(dragged.group_id, &dragged.path, to_group, to_index);
                },
                cx,
            );
        });
        self.sidebar.update(cx, |s, cx| {
            s.bookmarks.clear_drop();
            if changed {
                s.bookmarks.flash(to_group, dragged.path.clone());
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Moves a bookmark to the end of another group (from the "Move to group ›" submenu).
    pub(in crate::workspace) fn move_bookmark_to_group(
        &mut self,
        from_group: u64,
        path: &Path,
        to_group: u64,
        cx: &mut Context<Self>,
    ) {
        let target_len = SettingsStore::global(cx)
            .read(cx)
            .settings
            .bookmark_group(to_group)
            .map_or(0, |g| g.items.len());
        let mut changed = false;
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    st.set_bookmark_group_collapsed(to_group, false);
                    changed = st.move_bookmark(from_group, path, to_group, target_len);
                },
                cx,
            );
        });
        self.sidebar.update(cx, |s, cx| {
            if changed {
                s.bookmarks.flash(to_group, path.to_path_buf());
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Adds a dragged tab's folder (if it is showing one) to bookmark group `group_id`.
    pub(in crate::workspace) fn drop_tab_in_bookmark_group(
        &mut self,
        dragged: &DraggedTab,
        group_id: u64,
        to_index: usize,
        cx: &mut Context<Self>,
    ) {
        let path = self.tab_folder_at(dragged.ix, cx);
        self.tab_drag.tab = None;
        self.tab_drag.tabs_origin = None;
        if let Some(path) = path {
            self.add_bookmarks_to_group(group_id, &[path], Some(to_index), cx);
        } else {
            self.sidebar.update(cx, |s, cx| {
                s.bookmarks.clear_drop();
                cx.notify();
            });
        }
    }

    // --- Inline rename ---

    /// Starts inline renaming for bookmark group `group_id`.
    pub(in crate::workspace) fn start_group_rename(
        &mut self,
        group_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = SettingsStore::global(cx)
            .read(cx)
            .settings
            .bookmark_group(group_id)
            .map(|g| g.name.clone())
        else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_text(name, cx);
            input.select_all_text(cx);
            input
        });
        let focus = input.read(cx).focus_handle(cx);
        let subscriptions =
            [
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Confirm => this.commit_group_rename(window, cx),
                        InputEvent::Cancel => this.cancel_group_rename(window, cx),
                        InputEvent::Changed => {}
                    }
                }),
                cx.on_blur(&focus, window, |this, window, cx| {
                    this.commit_group_rename(window, cx);
                }),
            ];
        self.sidebar.update(cx, |s, _| {
            s.group_rename = Some(GroupRename {
                id: group_id,
                input,
                back: None,
                _subscriptions: subscriptions,
            });
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn commit_group_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.sidebar.update(cx, |s, _| s.group_rename.take()) else {
            return;
        };
        let typed = rename.input.read(cx).committed_text();
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| _ = st.rename_bookmark_group(rename.id, &typed), cx);
        });
        self.return_focus_after_bookmark_rename(rename.back.as_ref(), window, cx);
        cx.notify();
    }

    fn cancel_group_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = self.sidebar.update(cx, |s, _| s.group_rename.take()) {
            self.return_focus_after_bookmark_rename(rename.back.as_ref(), window, cx);
            cx.notify();
        }
    }

    /// Starts inline renaming for a bookmark inside `group_id`.
    pub(in crate::workspace) fn start_bookmark_rename(
        &mut self,
        group_id: u64,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let places = Arc::clone(&self.active_view().read(cx).places);
        let (default, text) = {
            let settings = &SettingsStore::global(cx).read(cx).settings;
            let Some(item) = settings.bookmark_group(group_id).and_then(|g| {
                g.items
                    .iter()
                    .find(|i| arke_core::path::same(&i.path, path))
            }) else {
                return;
            };
            let default = if item.is_file {
                display_name(&item.path)
            } else {
                favorite_default(&settings.place_names, &places, &item.path)
            };
            let text = item.name.clone().unwrap_or_else(|| default.clone());
            (default, text)
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_text(text, cx);
            input.select_all_text(cx);
            input
        });
        let focus = input.read(cx).focus_handle(cx);
        let subscriptions =
            [
                cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Confirm => this.commit_bookmark_rename(window, cx),
                        InputEvent::Cancel => this.cancel_bookmark_rename(window, cx),
                        InputEvent::Changed => {}
                    }
                }),
                cx.on_blur(&focus, window, |this, window, cx| {
                    this.commit_bookmark_rename(window, cx);
                }),
            ];
        self.sidebar.update(cx, |s, _| {
            s.bookmark_rename = Some(BookmarkRename {
                group_id,
                path: path.to_path_buf(),
                default,
                input,
                back: None,
                _subscriptions: subscriptions,
            });
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn commit_bookmark_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.sidebar.update(cx, |s, _| s.bookmark_rename.take()) else {
            return;
        };
        let typed = rename.input.read(cx).committed_text();
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    _ = st.rename_bookmark_in_group(
                        rename.group_id,
                        &rename.path,
                        &typed,
                        &rename.default,
                    );
                },
                cx,
            );
        });
        self.return_focus_after_bookmark_rename(rename.back.as_ref(), window, cx);
        cx.notify();
    }

    fn cancel_bookmark_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(rename) = self.sidebar.update(cx, |s, _| s.bookmark_rename.take()) {
            self.return_focus_after_bookmark_rename(rename.back.as_ref(), window, cx);
            cx.notify();
        }
    }

    /// Gives focus back to `back` when F2 started a group or bookmark rename.
    pub(in crate::workspace) fn bookmark_rename_returns_to(&self, back: FocusHandle, cx: &mut App) {
        self.sidebar.update(cx, |s, _| {
            if let Some(rename) = s.group_rename.as_mut() {
                rename.back = Some(back);
            } else if let Some(rename) = s.bookmark_rename.as_mut() {
                rename.back = Some(back);
            }
        });
    }

    fn return_focus_after_bookmark_rename(
        &mut self,
        back: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match back {
            Some(back) => window.focus(back, cx),
            None => self.focus_active(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_file_drop_keys_cleanly() {
        assert_eq!(
            parse_file_drop_mark("bm-h:12", Insert::Here),
            Some(BookmarkDropMark {
                group_id: 12,
                ix: None,
                before: false
            })
        );
        assert_eq!(
            parse_file_drop_mark(r"bm-r:3:2:C:\work", Insert::Before),
            Some(BookmarkDropMark {
                group_id: 3,
                ix: Some(2),
                before: true
            })
        );
        assert_eq!(
            parse_file_drop_mark(r"bm-r:3:2:C:\work", Insert::After),
            Some(BookmarkDropMark {
                group_id: 3,
                ix: Some(2),
                before: false
            })
        );
        assert_eq!(
            parse_file_drop_mark(r"bm-f:5:1:C:\a.txt", Insert::Here),
            Some(BookmarkDropMark {
                group_id: 5,
                ix: Some(1),
                before: true
            })
        );
        assert_eq!(parse_file_drop_mark("fav-row-0:x", Insert::Before), None);
    }
}
