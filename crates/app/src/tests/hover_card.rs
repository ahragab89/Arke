//! GPUI tests: the hover preview card (`explorer/hover.rs`) in both views.

use gpui::{Modifiers, Pixels, Point, point, px};

use super::*;

fn refresh(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    let id: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(id).is_some()
}

/// Puts the pointer at `at`, checks the item's delay started, then lets it run out.
fn rest(view: &Entity<Explorer>, cx: &mut VisualTestContext, at: Point<Pixels>, what: &str) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        view.update(cx, |v, _| v.hover_pending_for_test()),
        Some(0),
        "{what}: resting on the item starts the card's delay"
    );
    cx.executor().advance_clock(Duration::from_millis(900));
    refresh(cx);
}

fn shown_card(view: &Entity<Explorer>, cx: &mut VisualTestContext) -> Option<PathBuf> {
    view.update(cx, |v, _| v.hover_shown_for_test())
}

fn card_fs() -> Arc<FakeFs> {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\card",
        vec![dir("Photos"), file("a.png", 100), file("b.txt", 100)],
    );
    fs.insert_dir(r"C:\card\Photos", vec![file("p1.png", 100)]);
    fs.set_content(r"C:\card\a.png", png_bytes(30, 30));
    fs.set_content(r"C:\card\Photos\p1.png", png_bytes(30, 30));
    fs
}

/// Resting on a folder's row in the details list opens the card on that folder.
#[gpui::test]
fn resting_on_a_row_opens_the_hover_card(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, card_fs(), shell, r"C:\card");
    wait_until(cx, &view, "load", loaded(r"C:\card"));
    refresh(cx);
    let (bounds, row) = view.update(cx, |v, _| (v.list_bounds_for_test(), v.row_height()));
    let at = point(bounds.left() + px(60.), bounds.top() + row * 0.5);
    rest(&view, cx, at, "the row");
    assert_eq!(
        shown_card(&view, cx),
        Some(PathBuf::from(r"C:\card\Photos")),
        "the folder's card, from its row"
    );
    assert!(drawn(cx, "hover-card-layer"), "the card is drawn");
}

/// Resting on a folder's tile in the icons grid opens the same card: the grid is where the
/// pointer rests on an item's picture, and the card has to come up there too.
#[gpui::test]
fn resting_on_a_tile_opens_the_hover_card(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, card_fs(), shell, r"C:\card");
    wait_until(cx, &view, "load", loaded(r"C:\card"));
    cx.simulate_keystrokes("ctrl-shift-2");
    refresh(cx);
    let tile = cx
        .debug_bounds("tile-visual-0")
        .expect("the first tile is drawn");
    rest(&view, cx, tile.center(), "the tile");
    assert_eq!(
        shown_card(&view, cx),
        Some(PathBuf::from(r"C:\card\Photos")),
        "the folder's card, from its tile"
    );
    assert!(drawn(cx, "hover-card-layer"), "the card is drawn");
}

/// The folder's rows in the card, once the folder has been read: the card draws them a frame or
/// two after it appears.
fn card_row(cx: &mut VisualTestContext, ix: usize) -> gpui::Bounds<gpui::Pixels> {
    let selector: &'static str = Box::leak(format!("preview-row-{ix}").into_boxed_str());
    for _ in 0..30 {
        refresh(cx);
        if let Some(bounds) = cx.debug_bounds(selector) {
            return bounds;
        }
    }
    panic!("the card draws row {ix} of the folder");
}

/// Resting on a picture's row inside the card shows that picture in the card, so a folder can be
/// looked through without opening it.
#[gpui::test]
fn resting_on_a_picture_inside_the_card_shows_it(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, card_fs(), shell, r"C:\card");
    wait_until(cx, &view, "load", loaded(r"C:\card"));
    refresh(cx);
    let (bounds, row) = view.update(cx, |v, _| (v.list_bounds_for_test(), v.row_height()));
    let at = point(bounds.left() + px(60.), bounds.top() + row * 0.5);
    rest(&view, cx, at, "the row");
    assert_eq!(shown_card(&view, cx), Some(PathBuf::from(r"C:\card\Photos")));
    let row = card_row(cx, 0);
    cx.simulate_mouse_move(row.center(), None, Modifiers::none());
    refresh(cx);
    assert_eq!(
        shown_card(&view, cx),
        Some(PathBuf::from(r"C:\card\Photos\p1.png")),
        "the card shows the picture the row lists"
    );
}

/// The card's Enlarge: Quick Look opens on the item the card showed, though the card was opened
/// by resting and the cursor may be on another item or on none.
#[gpui::test]
fn the_card_enlarges_into_quick_look_on_its_item(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, card_fs(), shell, r"C:\card");
    wait_until(cx, &view, "load", loaded(r"C:\card"));
    refresh(cx);
    let (bounds, row) = view.update(cx, |v, _| (v.list_bounds_for_test(), v.row_height()));
    let at = point(bounds.left() + px(60.), bounds.top() + row * 0.5);
    rest(&view, cx, at, "the row");
    assert_eq!(shown_card(&view, cx), Some(PathBuf::from(r"C:\card\Photos")));
    view.update(cx, |v, cx| v.hover_enlarge_for_test(cx));
    refresh(cx);
    assert_eq!(shown_card(&view, cx), None, "the card gives way to Quick Look");
    view.update(cx, |v, _| {
        assert!(v.quick_look_open_for_test(), "Quick Look is open");
        assert_eq!(
            v.preview_target_for_test(),
            Some(PathBuf::from(r"C:\card\Photos")),
            "Quick Look shows the item the card showed"
        );
    });
}

/// The mode that waits for Space: resting alone opens nothing, Space opens the card on the item
/// the pointer is on, and letting go closes it again.
#[gpui::test]
fn the_space_mode_opens_the_card_only_while_space_is_held(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, card_fs(), shell, r"C:\card");
    wait_until(cx, &view, "load", loaded(r"C:\card"));
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.hover.requires_space = true, cx);
        });
    });
    refresh(cx);
    let (bounds, row) = view.update(cx, |v, _| (v.list_bounds_for_test(), v.row_height()));
    // The list takes keys only while it has the keyboard: a click on its empty space gives it
    // that without selecting anything.
    cx.simulate_click(
        point(bounds.left() + px(60.), bounds.bottom() - px(30.)),
        gpui::Modifiers::none(),
    );
    refresh(cx);
    let at = point(bounds.left() + px(60.), bounds.top() + row * 0.5);
    rest(&view, cx, at, "the row");
    assert_eq!(
        shown_card(&view, cx),
        None,
        "in the Space mode, resting alone opens nothing"
    );
    cx.simulate_keystrokes("space");
    refresh(cx);
    assert_eq!(
        shown_card(&view, cx),
        Some(PathBuf::from(r"C:\card\Photos")),
        "Space opens the card on the item the pointer rests on"
    );
    let keystroke = gpui::Keystroke::parse("space").unwrap();
    cx.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
            cx,
        );
    });
    refresh(cx);
    assert_eq!(shown_card(&view, cx), None, "letting go closes it");
}
