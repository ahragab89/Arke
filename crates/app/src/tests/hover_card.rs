//! GPUI tests: the hover preview card (`explorer/hover.rs`) in both views.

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
    Arc::new(fs)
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
