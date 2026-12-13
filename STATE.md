# Where the card's own window stands

## Released

5.4.0 published from the proven commit (bd0da92 + version bump): tag windows-v5.4.0-up0.12.3,
arke-v5.4.0-up0.12.3.exe, 65,081,856 bytes, sha256
8c18076ddaa488e4a738e1540c2fac2fb139c426ae47cce474acb45825e083d8.

## Still open

- Pin, close and the four edge drags in the card's own window are NOT proven. Clicking the pin's
  position in the bar did not hold the card, so the bar's buttons in that window are suspect:
  check `PreviewEvent::PinLook`/`CloseLook` reaching the Explorer from the card window's pane
  (`CardWindow`'s `cx.subscribe_in(&pane, ...)`), and whether the harness clicks the bar's real
  positions (the card is drawn with a margin inside its window: the bar's buttons sit at about
  0.87 and 0.925 of the window's width, 24 px down).
- Edge drags: the card's edges are inside the window by that same margin; the watch ignores up to
  64 px outside so a drag is not read as the pointer leaving.

The card draws in its own borderless window at the top of the screen Arke's window is on, and leaves
with Quick Look. Code: `crates/app/src/explorer/preview/card_window.rs`; opened from
`Explorer::open_card_window` in `crates/app/src/explorer/preview.rs`, closed through
`CardSignal::Close`; the pane in Arke's window stops drawing the card while it is up
(`PreviewProps::own_window`, `card_elsewhere()`).

## Done

The page draws in the card's own window (shots run 49116636808, `71-card-at-the-top-of-the-screen.png`:
the spread on page 1 of 12 with Arke low behind it). The cause was `let _ = reads;` in
`CardWindow::new`: the task that feeds the preview's read results into the card's pane was dropped
the moment it was created, so every render result was thrown away. It is kept as `_reads` now.

## Next step, exactly

1. ~~The stage in the card's window must draw a page.~~ The card's pane is given
   `PreviewProps { own_window: true, look_open: true, card: false }` and its own read channel, and
   it shows the item's name, size and date, but the page count reads `0 of 0`. Find what the
   Quick Look card in Arke's window has that this pane does not: start at
   `PreviewPane::render_quick_look` (`explorer/preview/quick_look.rs`) and follow where its PDF
   stage gets its pages (`explorer/preview/pdf_pane.rs`, `load.rs`), and whether the request needs
   the pane's window or the `crate::pdf_surface` state that only the Explorer sets
   (`set_look_up`, `show_card`).
2. Then the lifetime proofs, one screenshot each, from `tools/pdf-spread-shots.ps1` block 70-74:
   page drawn (71), pointer to empty space (73), another file under the pointer, arrow keys, pin,
   close, one resize edge. The bar's buttons and the pointer leaving already come back to the
   Explorer as `CardFromWindow::{Close,Pin,Left}`; the edges resize the window through
   `crate::prefs::look_size()` on the next frame.
3. Nothing published. 5.3.9 is the shipped build; the next build is 5.4.0 (ARKE_VERSION in
   `.github/workflows/windows-custom-build.yml`).
