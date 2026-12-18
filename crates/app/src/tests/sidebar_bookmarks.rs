//! GPUI tests: OneCommander-style sidebar bookmark groups (`workspace/sidebar/bookmarks.rs`).

use gpui::{Bounds, Modifiers, MouseButton, Pixels, Point, point, px};

use super::*;
use crate::settings::{BookmarkGroup, BookmarkItem, Settings, SettingsStore, SidebarSection};

fn open(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\work",
        vec![dir("sub"), file("a.txt", 1), file("b.txt", 2)],
    );
    fs.insert_dir(r"C:\work\sub", vec![file("inner.txt", 1)]);
    fs.insert_dir(r"C:\cloud", vec![file("b.txt", 2)]);
    fs.insert_dir(r"C:\design", vec![file("c.txt", 3)]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\work");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\work"));
    cx.run_until_parked();
    (ws, cx)
}

fn change(cx: &mut VisualTestContext, f: impl FnOnce(&mut Settings) + 'static) {
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| s.update(f, cx));
    });
    cx.run_until_parked();
}

fn current(cx: &mut VisualTestContext) -> Settings {
    cx.update(|_, cx| SettingsStore::global(cx).read(cx).settings.clone())
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.run_until_parked();
    cx.debug_bounds(selector).is_some()
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.run_until_parked();
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = bounds(cx, selector);
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

fn right_click(cx: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(cx, selector).center();
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
}

fn drag_pick_up(cx: &mut VisualTestContext, from: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    for nudge in [6., 8.] {
        cx.simulate_mouse_move(
            from + point(px(nudge), px(0.)),
            Some(MouseButton::Left),
            Modifiers::none(),
        );
        cx.run_until_parked();
    }
}

fn two_groups(cx: &mut VisualTestContext) {
    change(cx, |s| {
        s.bookmark_groups = vec![
            BookmarkGroup {
                id: 1,
                name: "Work".to_owned(),
                collapsed: false,
                items: vec![
                    BookmarkItem {
                        path: PathBuf::from(r"C:\work"),
                        name: None,
                        is_file: false,
                    },
                    BookmarkItem {
                        path: PathBuf::from(r"C:\cloud"),
                        name: None,
                        is_file: false,
                    },
                ],
            },
            BookmarkGroup {
                id: 2,
                name: "Design".to_owned(),
                collapsed: true,
                items: vec![BookmarkItem {
                    path: PathBuf::from(r"C:\design"),
                    name: None,
                    is_file: false,
                }],
            },
        ];
    });
}

#[gpui::test]
fn empty_bookmarks_header_creates_group_and_collapses(cx: &mut TestAppContext) {
    let (_ws, cx) = open(cx);
    assert!(drawn(cx, "bookmarks-header"));
    assert!(drawn(cx, "bookmarks-new-group"));
    // Empty header toggles its collapsed state in settings rather than snapping back.
    click(cx, "bookmarks-header");
    assert!(current(cx).is_collapsed(SidebarSection::Bookmarks));
    click(cx, "bookmarks-header");
    assert!(!current(cx).is_collapsed(SidebarSection::Bookmarks));

    click(cx, "bookmarks-new-group");
    assert_eq!(current(cx).bookmark_groups.len(), 1);
    assert!(drawn(cx, "bm-group-header-1"));
}

#[gpui::test]
fn plus_button_adds_active_folder_and_prevents_duplicates(cx: &mut TestAppContext) {
    let (_ws, cx) = open(cx);
    change(cx, |s| {
        s.bookmark_groups = vec![BookmarkGroup {
            id: 1,
            name: "Work".to_owned(),
            collapsed: false,
            items: Vec::new(),
        }];
    });
    click(cx, "bm-group-add-1");
    assert_eq!(current(cx).bookmark_groups[0].items.len(), 1);
    assert_eq!(
        current(cx).bookmark_groups[0].items[0].path,
        PathBuf::from(r"C:\work")
    );
    // Clicking `+` again does not duplicate the folder.
    click(cx, "bm-group-add-1");
    assert_eq!(current(cx).bookmark_groups[0].items.len(), 1);
    assert!(drawn(cx, "bm-row-1-0"));

    // On a non-folder page (Home), `+` stays disabled and does nothing.
    click(cx, "open-home");
    click(cx, "bm-group-add-1");
    assert_eq!(current(cx).bookmark_groups[0].items.len(), 1);
}

#[gpui::test]
fn group_more_menu_reorders_and_deletes_with_undo(cx: &mut TestAppContext) {
    let (_ws, cx) = open(cx);
    two_groups(cx);
    click(cx, "bm-group-more-1");
    let more_labels = side_menus::labels(cx).expect("more menu");
    // Compact `⋯` menu stays focused on group commands (no section Hide/Show noise).
    assert!(!more_labels.iter().any(|l| l.contains("Hide")));
    side_menus::pick(cx, &t!("sidebar.group_move_down"));
    cx.run_until_parked();
    assert_eq!(
        current(cx)
            .bookmark_groups
            .iter()
            .map(|g| g.id)
            .collect::<Vec<_>>(),
        [2, 1]
    );

    click(cx, "bm-group-more-1");
    side_menus::pick(cx, &t!("sidebar.group_delete"));
    cx.run_until_parked();
    assert_eq!(current(cx).bookmark_groups.len(), 1);
    assert!(drawn(cx, "toast-notice-action-0"));
    click(cx, "toast-notice-action-0");
    assert_eq!(current(cx).bookmark_groups.len(), 2);

    // Right-clicking the group header includes sidebar section options (Hide Bookmarks).
    right_click(cx, "bm-group-header-1");
    let ctx_labels = side_menus::labels(cx).expect("header context menu");
    assert!(
        ctx_labels.contains(&t!("layout.hide_item", name = t!("sidebar.bookmarks")).into_owned()),
        "{ctx_labels:?}"
    );
    side_menus::pick(cx, &t!("layout.hide_item", name = t!("sidebar.bookmarks")));
    cx.run_until_parked();
    assert!(current(cx).is_hidden(SidebarSection::Bookmarks));
}

#[gpui::test]
fn drag_bookmark_reorders_within_and_across_groups_and_escape_clears_mark(cx: &mut TestAppContext) {
    let (_ws, cx) = open(cx);
    two_groups(cx);

    // Drag first bookmark (`C:\work`) onto bottom half of second bookmark (`C:\cloud`).
    let first = bounds(cx, "bm-row-1-0");
    let second = bounds(cx, "bm-row-1-1");
    drag_pick_up(cx, first.center());
    let bottom_half = point(second.center().x, second.bottom() - px(2.));
    cx.simulate_mouse_move(bottom_half, Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert!(drawn(cx, "bm-insertion-mark"));
    // Verify mark sits on row 1 (`second`), not row 0 (`first`).
    let mark_b = bounds(cx, "bm-insertion-mark");
    assert!(
        (mark_b.bottom() - second.bottom()).abs() < px(6.),
        "mark {mark_b:?} should sit at bottom of {second:?}"
    );

    // Press Esc mid-drag: drag ends cleanly and insertion mark clears without moving.
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(bottom_half, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!drawn(cx, "bm-insertion-mark"));
    assert_eq!(
        current(cx).bookmark_groups[0].items[0].path,
        PathBuf::from(r"C:\work")
    );

    // Complete reorder within group 1: `C:\work` moves after `C:\cloud`.
    let first = bounds(cx, "bm-row-1-0");
    let second = bounds(cx, "bm-row-1-1");
    drag_pick_up(cx, first.center());
    let bottom_half = point(second.center().x, second.bottom() - px(2.));
    cx.simulate_mouse_move(bottom_half, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(bottom_half, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!drawn(cx, "bm-insertion-mark"));
    assert_eq!(
        current(cx).bookmark_groups[0]
            .items
            .iter()
            .map(|i| i.path.as_path())
            .collect::<Vec<_>>(),
        [Path::new(r"C:\cloud"), Path::new(r"C:\work")]
    );

    // Drag `C:\cloud` onto collapsed group 2's header: expands group 2 and inserts at top.
    let src = bounds(cx, "bm-row-1-0");
    let group2_hdr = bounds(cx, "bm-group-header-2");
    drag_pick_up(cx, src.center());
    cx.simulate_mouse_move(
        group2_hdr.center(),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert!(drawn(cx, "bm-insertion-mark"));
    cx.simulate_mouse_up(group2_hdr.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!drawn(cx, "bm-insertion-mark"));
    let st = current(cx);
    assert_eq!(st.bookmark_groups[0].items.len(), 1);
    assert!(!st.bookmark_groups[1].collapsed);
    assert_eq!(
        st.bookmark_groups[1]
            .items
            .iter()
            .map(|i| i.path.as_path())
            .collect::<Vec<_>>(),
        [Path::new(r"C:\cloud"), Path::new(r"C:\design")]
    );
}

#[gpui::test]
fn drag_tab_adds_folder_and_ignores_home_tab(cx: &mut TestAppContext) {
    let (ws, cx) = open(cx);
    two_groups(cx);

    // Open a second folder tab (`C:\design`) and drag it onto group 1 header.
    ws.update_in(cx, |ws, window, cx| {
        ws.open_tab(PathBuf::from(r"C:\design"), 1, true, window, cx);
    });
    cx.run_until_parked();
    let tab1 = bounds(cx, "tab-1");
    let hdr1 = bounds(cx, "bm-group-header-1");
    drag_pick_up(cx, tab1.center());
    cx.simulate_mouse_move(hdr1.center(), Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert!(drawn(cx, "bm-insertion-mark"));
    cx.simulate_mouse_up(hdr1.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!drawn(cx, "bm-insertion-mark"));
    assert_eq!(current(cx).bookmark_groups[0].items.len(), 3);
    assert_eq!(
        current(cx).bookmark_groups[0].items[0].path,
        PathBuf::from(r"C:\design")
    );

    // Open Home in tab 2 and drag it over group 1 header: no mark and nothing added.
    change(cx, |s| s.new_tab = crate::settings::NewTabAction::Home);
    click(cx, "new-tab");
    let tab2 = bounds(cx, "tab-2");
    let hdr1 = bounds(cx, "bm-group-header-1");
    drag_pick_up(cx, tab2.center());
    cx.simulate_mouse_move(hdr1.center(), Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert!(!drawn(cx, "bm-insertion-mark"));
    cx.simulate_mouse_up(hdr1.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(current(cx).bookmark_groups[0].items.len(), 3);
}

#[gpui::test]
fn drag_folder_from_file_list_shows_insertion_mark_and_adds(cx: &mut TestAppContext) {
    let (ws, cx) = open(cx);
    two_groups(cx);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    // Drag folder `sub` by its name label (blank row space starts a marquee).
    let list_row = bounds(cx, "name:sub");
    let target = bounds(cx, "bm-group-header-1");
    drag_pick_up(cx, list_row.center());
    cx.simulate_mouse_move(target.center(), Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert!(drawn(cx, "bm-insertion-mark"));
    cx.simulate_mouse_up(target.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let _ = view;
    assert!(!drawn(cx, "bm-insertion-mark"));
    assert_eq!(
        current(cx).bookmark_groups[0].items[0].path,
        PathBuf::from(r"C:\work").join("sub")
    );
}

#[gpui::test]
fn keyboard_nav_reorder_and_f2_rename_work_on_groups_and_items(cx: &mut TestAppContext) {
    let (ws, cx) = open(cx);
    two_groups(cx);

    let cursor = |cx: &mut VisualTestContext| -> Option<String> {
        ws.update(cx, |ws, cx| ws.sidebar().read(cx).cursor())
    };

    // Move focus into the sidebar with F6: `C:\work` is `here`, so it lands on `bm-item-1:C:\work`.
    cx.simulate_keystrokes("f6");
    cx.run_until_parked();
    assert_eq!(cursor(cx).as_deref(), Some(r"bm-item-1:C:\work"));
    // Left moves from the bookmark row up to its parent group header `bm-group-1`.
    cx.simulate_keystrokes("left");
    cx.run_until_parked();
    assert_eq!(cursor(cx).as_deref(), Some("bm-group-1"));

    // Shift+Alt+Down reorders group 1 below group 2 (keeping the Bookmarks section in place).
    let order_before = current(cx).sidebar_order;
    cx.simulate_keystrokes("alt-shift-down");
    cx.run_until_parked();
    assert_eq!(current(cx).sidebar_order, order_before);
    assert_eq!(
        current(cx)
            .bookmark_groups
            .iter()
            .map(|g| g.id)
            .collect::<Vec<_>>(),
        [2, 1]
    );
    assert_eq!(cursor(cx).as_deref(), Some("bm-group-1"));

    // Right steps into the first item of group 1 (`C:\work`), Shift+Alt+Down moves it below `C:\cloud`.
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert_eq!(cursor(cx).as_deref(), Some(r"bm-item-1:C:\work"));
    cx.simulate_keystrokes("alt-shift-down");
    cx.run_until_parked();
    assert_eq!(
        current(cx).bookmark_groups[1]
            .items
            .iter()
            .map(|i| i.path.as_path())
            .collect::<Vec<_>>(),
        [Path::new(r"C:\cloud"), Path::new(r"C:\work")]
    );
    assert_eq!(cursor(cx).as_deref(), Some(r"bm-item-1:C:\work"));

    // F2 renames the bookmark inline; Enter commits.
    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    cx.simulate_keystrokes("mywork");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        current(cx).bookmark_groups[1].items[1].name.as_deref(),
        Some("mywork")
    );
}

#[gpui::test]
fn add_to_bookmark_group_submenu_works_in_file_list(cx: &mut TestAppContext) {
    let (ws, cx) = open(cx);
    two_groups(cx);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());

    // Right-click file `a.txt` (row 1) in the file list.
    super::right_click(&view, cx, Some(1));
    cx.run_until_parked();

    super::popup_menus::highlight_row(cx, &t!("sidebar.add_to_group"));
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    super::popup_menus::highlight_row(cx, "Design");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    let target_file = PathBuf::from(r"C:\work").join("a.txt");
    let st = current(cx);
    assert!(!st.bookmark_groups[1].collapsed);
    assert!(
        st.bookmark_groups[1]
            .items
            .iter()
            .any(|i| i.path == target_file && i.is_file)
    );
}

#[gpui::test]
fn favorites_header_plus_pins_current_folder(cx: &mut TestAppContext) {
    let (_ws, cx) = open(cx);
    let target = PathBuf::from(r"C:\work");
    assert!(
        !current(cx)
            .favorites
            .as_ref()
            .is_some_and(|f| f.contains(&target))
            && !current(cx).pinned.contains(&target)
    );
    let at = cx
        .debug_bounds("fav-add-current")
        .expect("fav-add-current is drawn")
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    let st = current(cx);
    assert!(
        st.favorites.as_ref().is_some_and(|f| f.contains(&target)) || st.pinned.contains(&target),
        "current folder should be pinned to Favorites: favorites={:?}, pinned={:?}",
        st.favorites,
        st.pinned
    );
}
