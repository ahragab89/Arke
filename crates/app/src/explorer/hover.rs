//! Hover preview: a small card with the item's preview, shown when the pointer rests on it
//! without clicking (Settings › Hover switches it on and off).
//!
//! - The card waits out the delay in the settings, so moving the pointer across a list opens
//!   nothing; resting on one item opens it once.
//! - It draws in the pane's own preview entity, at card size, so images, PDF pages, text,
//!   documents, folders, archives and video posters all come from the code the side pane uses.
//!   The card is only used while the side pane is off: the pane already shows the item under the
//!   cursor, and two previews of one item would only fight.
//! - It closes when the pointer leaves the row and the card, and at once when the item changes,
//!   the list is dragged or renamed, or Quick Look opens.
//! - Pin opens the item in a window of its own that stays open (`preview/pin.rs`); the card's
//!   Close closes it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arke_core::Entry;
use arke_core::filetype::{FileKind, known_kind};
use gpui::{
    AnyElement, Context, Entity, MouseDownEvent, MouseMoveEvent, Pixels, Point, Task, Window,
    anchored, deferred, div, point, prelude::*, px,
};

use super::Explorer;
use super::preview::{PreviewBody, PreviewPane};
use crate::splitter::{DragEnd, Splitter};
use crate::settings::{Hover as HoverSettings, SettingsStore};
use crate::theme;

/// How long the pointer has to be off the row and the card before the card closes: long enough to
/// cross the gap between them.
const HOVER_GRACE: Duration = Duration::from_millis(220);
/// How tall a row of the list is, near enough: the pointer within this of the spot it opened the
/// card from is still on that row, and further off it has gone.
const ROW_HEIGHT: f32 = 40.;

/// How much of the window a picture or video fills in the hover card: wide enough to see the
/// frame itself, never past the window.
const HOVER_MEDIA_SHARE: f32 = 0.62;
const HOVER_MEDIA_TALL: f32 = 0.72;

/// Whether the item is a document whose page is worth the room: the card opens at the size it
/// gives a picture, because a page in a thumbnail-sized card is too small to read.
fn hover_document(path: &std::path::Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    ext == "pdf"
}

/// Whether the item is a picture or a video, the kinds the card shows at their own size.
fn hover_media(path: &std::path::Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "webp"
            | "tif"
            | "tiff"
            | "ico"
            | "heic"
            | "avif"
            | "svg"
            | "mp4"
            | "mkv"
            | "avi"
            | "mov"
            | "webm"
            | "wmv"
            | "m4v"
            | "mpg"
            | "mpeg"
    )
}

/// Whether the settings let the card show this kind of item.
pub(crate) fn shows(kind: FileKind, hover: &HoverSettings, folder_previews: bool) -> bool {
    match kind {
        FileKind::Image => hover.images,
        FileKind::Pdf | FileKind::Document | FileKind::Spreadsheet | FileKind::Presentation => {
            hover.documents
        }
        FileKind::Text | FileKind::Code => hover.text,
        FileKind::Video | FileKind::Audio => hover.media,
        // A folder has its own switch, over both halves of its preview (the pictures on its tile
        // and the card that shows its contents).
        FileKind::Folder => hover.folders && folder_previews,
        FileKind::Archive => hover.folders,
        // Nothing to preview: the card would only repeat the icon and the details.
        FileKind::Executable
        | FileKind::Shortcut
        | FileKind::Font
        | FileKind::DiskImage
        | FileKind::Other => false,
    }
}

/// The hover card's state (`Explorer::hover`): the item it shows, where the pointer asked for it,
/// and the timers that open and close it.
pub(crate) struct Hover {
    /// The item the card shows, if it is up.
    shown: Option<(PathBuf, Entry)>,
    /// The item the pointer rests on while the delay runs.
    pending: Option<(usize, Arc<str>)>,
    /// Where the pointer was when the card was asked for, in window pixels.
    at: Point<Pixels>,
    /// The card's size, from the settings when it was asked for.
    card: (Pixels, Pixels),
    /// A size the user dragged the card to: it holds for the rest of the session instead of the
    /// size in the settings.
    resized: Option<(Pixels, Pixels)>,
    /// Where the pointer pressed the card's corner grip, and the card's size at that moment.
    grip: Option<(Point<Pixels>, (Pixels, Pixels))>,
    /// The pointer is on the card itself: leaving the row doesn't close it.
    on_card: bool,
    /// Space is held: in the mode that waits for it (`Hover::requires_space`), that is what opens
    /// the card on the item the pointer rests on.
    space_held: bool,
    /// The timer waiting out the delay, or closing after the pointer left.
    timer: Option<Task<()>>,
    /// Asks where the pointer is while the card is up. The card's body can be another window's
    /// surface - a PDF page - and a pointer that leaves it through that surface is reported to
    /// nobody, so the card would stay up until he clicked something. This is what notices.
    watch: Option<Task<()>>,
    /// The item whose card the user closed by hand: the card stays away from it while the
    /// pointer rests there, instead of opening again a moment later.
    dismissed: Option<PathBuf>,
    /// The folder the card is looking through while the pointer rests on one of its rows: the
    /// item the card shows was picked from this one, and leaving the row shows it again.
    parent: Option<(PathBuf, Entry)>,
    /// The folder the card looked through, and the entries it listed: resting on a row finds that
    /// item here, even once the card has moved on to show it.
    looking: Option<(PathBuf, Arc<Vec<Entry>>)>,
    /// The preview the card draws in: the pane's own, since only one of them shows at a time.
    pane: Entity<PreviewPane>,
    /// The card is pinned: it stays where it is, showing what it shows, while the cursor moves
    /// over the list and the list changes. Only the pin (or its Close) takes it down.
    held: bool,
    /// Why the card last stayed away from the item the pointer is on (`None`: it may open).
    /// Logged when it changes, so a log says why no card came up without a line per mouse move.
    blocked: Option<&'static str>,
}

impl Hover {
    pub(crate) fn new(pane: Entity<PreviewPane>) -> Self {
        Self {
            shown: None,
            pending: None,
            at: point(px(0.), px(0.)),
            card: (px(380.), px(340.)),
            resized: None,
            grip: None,
            on_card: false,
            space_held: false,
            dismissed: None,
            parent: None,
            looking: None,
            timer: None,
            watch: None,
            pane,
            held: false,
            blocked: None,
        }
    }

    /// The card is on screen.
    pub(crate) fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    /// Whether `at` is inside the card as it sits now. The card's body can be another window's
    /// (a PDF's own surface, a video's player), which takes the pointer away from the list and the
    /// card without either of them hearing where it went; its box is the honest test.
    fn holds_pointer(&self, at: Point<Pixels>, window: &Window) -> bool {
        if !self.is_visible() {
            return false;
        }
        let (w, h) = self.card;
        let origin = self.place(window);
        at.x >= origin.x && at.x <= origin.x + w && at.y >= origin.y && at.y <= origin.y + h
    }

    /// The item the card shows (tests).
    #[cfg(test)]
    pub(crate) fn shown_for_test(&self) -> Option<PathBuf> {
        self.shown.as_ref().map(|(path, _)| path.clone())
    }

    /// The item whose delay is running (tests): `None` when the pointer resting on the item
    /// never started one.
    #[cfg(test)]
    pub(crate) fn pending_for_test(&self) -> Option<usize> {
        self.pending.as_ref().map(|(ix, _)| *ix)
    }

    /// Notes why the card stays away from the item under the pointer, for the log: only when the
    /// reason changes, so resting on an item never fills the log with a line per mouse move.
    fn blocked_by(&mut self, why: Option<&'static str>) {
        if self.blocked == why {
            return;
        }
        self.blocked = why;
        match why {
            Some(why) => log::info!("hover card: kept away, {why}"),
            None => log::info!("hover card: resting on an item may open it"),
        }
    }

    /// The card's width: the pane sizes its content from it.
    pub(crate) fn card_w(&self) -> Pixels {
        self.card.0
    }

    /// Where the card's top-left corner goes: beside the pointer, moved so it stays in the window.
    fn place(&self, window: &Window) -> Point<Pixels> {
        let (w, h) = self.card;
        let view = window.viewport_size();
        let gap = px(16.);
        let margin = px(8.);
        let mut x = self.at.x + gap;
        let mut y = self.at.y + gap;
        if x + w + margin > view.width {
            x = (self.at.x - w - gap).max(margin);
        }
        if y + h + margin > view.height {
            y = (view.height - h - margin).max(margin);
        }
        point(x, y)
    }
}

impl Explorer {

    /// The card takes the video's own frame and size: the picture then fills it whole instead of
    /// being fitted into a shape chosen for it. A card the user dragged keeps the size they gave
    /// it, and nothing happens for a card that is not up.
    pub(in crate::explorer) fn hover_video_shape(
        &mut self,
        width: u32,
        height: u32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.hover.is_visible() || self.hover.resized.is_some() || width == 0 || height == 0 {
            return;
        }
        let scale = f32::from(window.scale_factor());
        let scale = if scale > 0.1 { scale } else { 1. };
        let view = window.viewport_size();
        // The card's own chrome: the title bar above the picture and the padding around it.
        let chrome_w = theme::s_12() * 2.;
        let chrome_h = theme::h_bar() + theme::s_12();
        let room_w = (view.width * 0.9 - chrome_w).max(px(1.));
        let room_h = (view.height * 0.9 - chrome_h).max(px(1.));
        let picture_w = px(width as f32 / scale).min(room_w);
        let picture_h = px(height as f32 / scale).min(room_h);
        self.hover.card = (picture_w + chrome_w, picture_h + chrome_h);
        // The pane draws its content from the card's width, so it is told before the next frame.
        self.push_preview_props(cx);
        cx.notify();
    }

    /// Whether the preview pane on screen is already showing `path`.
    fn pane_shows(&self, path: &std::path::Path, cx: &gpui::App) -> bool {
        self.preview_shown()
            && self
                .preview
                .read(cx)
                .preview
                .as_ref()
                .is_some_and(|shown| shown.path.as_path() == path)
    }

    /// The item under `ix`: its path and entry, in the folder or in the search results.
    fn hover_target(&self, ix: usize) -> Option<(PathBuf, Entry)> {
        if self.search.mode {
            let hit = self.search_hit(Some(ix))?;
            let root = &self.search.results.as_ref()?.root;
            return Some((root.join(&*hit.rel), hit.entry.clone()));
        }
        let entry = self.view()?.get(ix)?.clone();
        let dir = self.model.as_ref()?.path.clone();
        Some((dir.join(&*entry.name), entry))
    }

    /// The pointer moved over item `ix`: the card opens once it rests there for the delay.
    pub(super) fn hover_pointer_moved(
        &mut self,
        ix: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (hover, folder_previews) = {
            let settings = SettingsStore::global(cx).read(cx);
            (settings.settings.hover.clone(), settings.settings.folder_previews)
        };
        // Resting may also be about to select the item (Windows' single-click mode, #46): the
        // card waits out its own delay beside that, instead of never opening where it is on.
        let blocked = if !hover.on {
            Some("the card is switched off in Settings")
        } else if self.quick_look.open {
            Some("Quick Look is open")
        } else if self.renaming.is_some() {
            Some("a name is being edited")
        } else if self.marquee.is_some() {
            Some("a marquee is being drawn")
        } else if cx.has_active_drag() {
            Some("an item is being dragged")
        } else {
            None
        };
        // Pinned: the card stays exactly as it is, whatever the pointer does over the list.
        if self.hover.held {
            return;
        }
        if blocked.is_some() {
            self.hover.blocked_by(blocked);
            self.hover_close(cx);
            return;
        }
        let Some((path, entry)) = self.hover_target(ix) else {
            return;
        };
        // Closed by hand on this item: it stays closed until the pointer rests on another one.
        if self.hover.dismissed.as_deref() == Some(path.as_path()) {
            self.hover.blocked_by(Some("the user closed it on this item"));
            return;
        }
        self.hover.dismissed = None;
        // The pane already showing this item says everything the card would: the card is for the
        // items the pane is not showing. It used to stay closed whenever the pane was open at
        // all, so with the pane up nothing ever opened on hover.
        if self.pane_shows(&path, cx) {
            self.hover.blocked_by(Some("the preview pane is showing this item"));
            self.hover_close(cx);
            return;
        }
        if !shows(known_kind(&path, &entry), &hover, folder_previews) {
            self.hover.blocked_by(Some("this kind of preview is switched off"));
            self.hover_close(cx);
            return;
        }
        self.hover.blocked_by(None);
        // Already up for this item: the pointer moving inside the row changes nothing.
        if self
            .hover
            .shown
            .as_ref()
            .is_some_and(|(shown, _)| *shown == path)
        {
            return;
        }
        let name = Arc::clone(&entry.name);
        if self
            .hover
            .pending
            .as_ref()
            .is_some_and(|(p, n)| *p == ix && *n == name)
        {
            return;
        }
        let delay = Duration::from_millis(u64::from(hover.delay_ms));
        self.hover.pending = Some((ix, Arc::clone(&name)));
        self.hover.at = position;
        // The mode that waits for Space opens nothing on its own: the item is remembered, and
        // Space opens it (`hover_space_down`).
        if hover.requires_space && !self.hover.space_held {
            self.hover.blocked_by(Some("the card waits for Space"));
            self.hover.timer = None;
            return;
        }
        self.hover.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.hover_ready(ix, &name, window, cx)
            });
        }));
    }

    /// The delay ran out on item `ix`, still named `name`: the card shows it. Checked again here
    /// because the list, the settings and the pointer can all change while the timer runs.
    fn hover_ready(
        &mut self,
        ix: usize,
        name: &Arc<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .hover
            .pending
            .as_ref()
            .is_some_and(|(p, n)| *p == ix && *n == *name)
        {
            log::info!("hover card: the delay was cancelled before it ran out");
            return;
        }
        self.hover.pending = None;
        // The pointer is on the card: it keeps what it shows and the size it has. Moving inside a
        // page or a player is not asking for another item, and a card that resized under the
        // pointer would move the thing he is looking at.
        if self.hover.holds_pointer(window.mouse_position(), window) {
            log::info!("hover card: the pointer is on the card, so it keeps its item and its size");
            return;
        }
        if self.quick_look.open || cx.has_active_drag() {
            log::info!("hover card: kept away, the list changed while the delay ran");
            return;
        }
        let Some((path, entry)) = self.hover_target(ix) else {
            return;
        };
        if self.pane_shows(&path, cx) {
            log::info!("hover card: kept away, the preview pane is showing this item");
            return;
        }
        if entry.name != *name {
            log::info!("hover card: the item under the pointer changed");
            return;
        }
        self.hover.blocked_by(None);
        let (w, h) = SettingsStore::global(cx)
            .read(cx)
            .settings
            .hover
            .size
            .card();
        let mut card = (theme::scaled_px(w), theme::scaled_px(h));
        // A picture or a video shows at its own size, as large as the window allows, instead of
        // in a card the size of a thumbnail.
        if hover_media(&path) || hover_document(&path) {
            let view = window.viewport_size();
            card = (
                (view.width * HOVER_MEDIA_SHARE).max(card.0),
                (view.height * HOVER_MEDIA_TALL).max(card.1),
            );
        }
        if let Some(resized) = self.hover.resized {
            card = resized;
        }
        self.hover.card = card;
        self.hover.shown = Some((path.clone(), entry.clone()));
        // The pane sizes its content from its props: the card's width, before it reads the item.
        self.push_preview_props(cx);
        self.preview.update(cx, |p, cx| p.show(path, entry, cx));
        self.hover_watch_start(window, cx);
        cx.notify();
    }

    /// Asks where the pointer is, a few times a second, for as long as the card is up.
    fn hover_watch_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hover.watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let keep = this.update_in(cx, |this, window, cx| this.hover_watch(window, cx));
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// One look at the pointer while the card is up: on the card it stays, off it the grace
    /// starts and the card closes as it always does. Says whether to keep asking.
    fn hover_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.hover.is_visible() {
            return false;
        }
        // Quick Look opened over the card: the card goes, and with it the surface it may have put
        // up, instead of standing there under Quick Look's own.
        if self.quick_look.open {
            self.hover_close(cx);
            return false;
        }
        // Pinned: it stays where it is until the pin or its Close takes it down.
        if self.hover.held {
            return true;
        }
        let at = window.mouse_position();
        if self.hover.holds_pointer(at, window) {
            // On the card, whether or not the card's own hover ever said so: its box is the
            // honest test, and the page inside it reports nothing.
            self.hover.on_card = true;
            self.hover.timer = None;
            return true;
        }
        // Off the card. The row it opened from is where the pointer was at that moment, and a row
        // is one line tall: a pointer still within a row's height of that spot is still on it, and
        // the card stays. Anything further off is the pointer gone, which the card's own events
        // never see when it left through the page's surface.
        let near_row = f32::from(at.y - self.hover.at.y).abs() <= ROW_HEIGHT;
        self.hover.on_card = false;
        if near_row || self.hover.pending.is_some() {
            self.hover.timer = None;
            return true;
        }
        // Off the card and off every row: the grace, then the card goes. Started once, so a
        // pointer that comes back onto the card before it runs out keeps it.
        if self.hover.timer.is_none() {
            self.hover.timer = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(HOVER_GRACE).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if !this.hover.on_card
                        && this.hover.pending.is_none()
                        && !this.hover.holds_pointer(window.mouse_position(), window)
                    {
                        this.hover_close(cx);
                    }
                });
            }));
        }
        true
    }

    /// The card's corner was dragged to `at`: the card takes that size and keeps it for the
    /// session, and the preview inside is laid out again for it.
    pub(super) fn hover_resize_card(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((from, start)) = self.hover.grip else {
            return;
        };
        let width = (f32::from(start.0) + f32::from(at.x - from.x)).clamp(240., 1400.);
        let height = (f32::from(start.1) + f32::from(at.y - from.y)).clamp(180., 1200.);
        self.hover.card = (px(width), px(height));
        self.hover.resized = Some(self.hover.card);
        self.push_preview_props(cx);
        cx.notify();
    }

    /// Space went down: in the mode that waits for it, the card opens on the item the pointer
    /// rests on, at once instead of after the delay. Says whether that mode took the key, so
    /// Space keeps its Quick Look only where the card has nothing to show.
    pub(super) fn hover_space_down(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (on, requires_space) = {
            let settings = SettingsStore::global(cx).read(cx);
            (
                settings.settings.hover.on,
                settings.settings.hover.requires_space,
            )
        };
        if !on || !requires_space {
            return false;
        }
        // The key being held: its repeats keep the card, and never fall through to Quick Look.
        if self.hover.space_held {
            return true;
        }
        if self.quick_look.open {
            return false;
        }
        let Some((ix, name)) = self.hover.pending.clone() else {
            return false;
        };
        self.hover.space_held = true;
        self.hover.timer = None;
        self.hover_ready(ix, &name, window, cx);
        true
    }

    /// Space came up: the card it opened goes, and the item it showed is remembered, so Space
    /// opens it again.
    pub(super) fn hover_space_up(&mut self, cx: &mut Context<Self>) {
        if !self.hover.space_held {
            return;
        }
        self.hover.space_held = false;
        let pending = self.hover.pending.take();
        self.hover_close(cx);
        self.hover.pending = pending;
    }

    /// The pointer left a row: the card closes unless the pointer is on the card or resting on
    /// another item (whose own delay is running).
    pub(super) fn hover_pointer_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hover.pending = None;
        if !self.hover.is_visible() || self.hover.on_card {
            return;
        }
        // A video open in the card is being watched: moving the pointer must not take it down.
        // It goes when he moves to another item (whose own card replaces it) or closes it.
        if self.video_open(cx) {
            return;
        }
        // The pointer is on the card: whatever the list last heard, the card's own box says where
        // the pointer is, and a page's surface or a player over it never reports to the list.
        if self.hover.holds_pointer(window.mouse_position(), window) {
            self.hover.on_card = true;
            return;
        }
        self.hover.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HOVER_GRACE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Asked again when the grace ran out: the pointer may have come back onto the
                // card, and the card does not go while it is on it.
                if !this.hover.on_card
                    && this.hover.pending.is_none()
                    && !this.hover.holds_pointer(window.mouse_position(), window)
                {
                    this.hover_close(cx);
                }
            });
        }));
    }

    /// The pointer went onto the card (or left it): while it is there the card stays.
    pub(super) fn hover_card_hover(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover.on_card = on;
        if !on && self.hover.is_visible() {
            self.hover_pointer_left(window, cx);
        }
    }

    /// Takes the card down, and the item with it.
    pub(super) fn hover_close(&mut self, cx: &mut Context<Self>) {
        // Pinned: nothing but the pin itself, its Close, or leaving the folder takes the card
        // down. Everything else that closes a card leaves a pinned one alone.
        if self.hover.held {
            return;
        }
        self.hover.pending = None;
        self.hover.timer = None;
        self.hover.watch = None;
        self.hover.on_card = false;
        self.hover.parent = None;
        self.hover.looking = None;
        if self.hover.shown.take().is_some() {
            self.preview.update(cx, PreviewPane::clear);
            // The card is gone: the pane draws at pane size again, not at the card's.
            self.push_preview_props(cx);
            cx.notify();
        }
    }

    /// The card's Close: it goes, and stays away from that item while the pointer rests on it
    /// (moving to another item brings the card back for that one).
    pub(super) fn hover_dismiss(&mut self, cx: &mut Context<Self>) {
        // Close takes a pinned card down too.
        self.hover.held = false;
        if let Some((path, _)) = self.hover.shown.clone() {
            self.hover.dismissed = Some(path);
        }
        self.hover_close(cx);
    }

    /// The pointer rests on a row of the folder the card shows: the card shows that item at once,
    /// so a folder can be looked through without opening it.
    pub(super) fn hover_child(
        &mut self,
        dir: &std::path::Path,
        name: Arc<str>,
        cx: &mut Context<Self>,
    ) {
        if !self.hover.is_visible() || self.quick_look.open {
            return;
        }
        let Some((shown, entry)) = self.hover.shown.clone() else {
            return;
        };
        // Only a folder's card has rows to rest on.
        if !entry.is_dir_like() {
            return;
        }
        let path = dir.join(&*name);
        if shown == path {
            return;
        }
        // The folder's own list, kept from the first row the pointer rested on: once the card
        // shows one of the folder's items its body is that item, so the next row would have
        // nothing to look in.
        let entries = match self.hover.looking.clone() {
            Some((folder, entries)) if folder == dir => entries,
            _ => {
                let entries = self.preview.read(cx).preview.as_ref().and_then(|preview| {
                    match &preview.body {
                        PreviewBody::Folder { entries, .. } => Some(Arc::clone(entries)),
                        _ => None,
                    }
                });
                let Some(entries) = entries else {
                    return;
                };
                self.hover.looking = Some((dir.to_path_buf(), Arc::clone(&entries)));
                entries
            }
        };
        let Some(child) = entries.iter().find(|e| e.name == name).cloned() else {
            return;
        };
        let (hover, folder_previews) = {
            let settings = SettingsStore::global(cx).read(cx);
            (settings.settings.hover.clone(), settings.settings.folder_previews)
        };
        if !hover.on || !shows(known_kind(&path, &child), &hover, folder_previews) {
            return;
        }
        // The first folder the pointer came from is the one it goes back to.
        if self.hover.parent.is_none() {
            self.hover.parent = Some((shown, entry));
        }
        self.hover.shown = Some((path.clone(), child.clone()));
        self.preview.update(cx, |pane, cx| pane.show(path, child, cx));
        cx.notify();
    }

    /// The pointer left that row: the card shows the folder it came from again.
    pub(super) fn hover_child_left(&mut self, cx: &mut Context<Self>) {
        let Some((path, entry)) = self.hover.parent.take() else {
            return;
        };
        if !self.hover.is_visible() {
            return;
        }
        self.hover.shown = Some((path.clone(), entry.clone()));
        self.preview.update(cx, |pane, cx| pane.show(path, entry, cx));
        cx.notify();
    }

    /// The card's Enlarge: the item it shows fills the Quick Look card instead of the small box.
    pub(super) fn hover_enlarge(&mut self, cx: &mut Context<Self>) {
        let Some((path, entry)) = self.hover.shown.clone() else {
            return;
        };
        // Quick Look takes its item from the cursor, and the card was opened by resting, which
        // moves no cursor: it is told which item to show, and keeps showing it until the cursor
        // moves to another one.
        self.quick_look.pinned = Some((self.current_cursor(), path, entry));
        // The card goes without clearing the item: Quick Look draws the same one, larger.
        self.hover.pending = None;
        self.hover.timer = None;
        self.hover.on_card = false;
        self.hover.parent = None;
        self.hover.shown = None;
        self.quick_look.open = true;
        self.quick_look.closing = None;
        self.push_preview_props(cx);
        cx.notify();
    }

    /// The card's Pin: the card itself stays where it is, showing this item, while the cursor
    /// moves over the list and the list changes - the same card, the same place, the video still
    /// playing in it. A second click lets it follow the cursor again.
    pub(super) fn hover_pin(&mut self, cx: &mut Context<Self>) {
        if self.hover.shown.is_none() {
            return;
        }
        self.hover.held = !self.hover.held;
        cx.notify();
    }

    /// The item the card shows, if it is up (tests).
    #[cfg(test)]
    pub(crate) fn hover_shown_for_test(&self) -> Option<PathBuf> {
        self.hover.shown_for_test()
    }

    /// The item whose delay is running (tests).
    #[cfg(test)]
    pub(crate) fn hover_pending_for_test(&self) -> Option<usize> {
        self.hover.pending_for_test()
    }

    /// The card's Enlarge, as its button sends it (tests).
    #[cfg(test)]
    pub(crate) fn hover_enlarge_for_test(&mut self, cx: &mut Context<Self>) {
        self.hover_enlarge(cx);
    }

    /// Quick Look is open (tests).
    #[cfg(test)]
    pub(crate) fn quick_look_open_for_test(&self) -> bool {
        self.quick_look.open
    }

    /// The item the preview draws, Quick Look's when it is open (tests).
    #[cfg(test)]
    pub(crate) fn preview_target_for_test(&self) -> Option<PathBuf> {
        self.preview_target().map(|(path, _)| path)
    }

    /// The card, over the list at the pointer: drawn while it is up.
    pub(super) fn render_hover_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.hover.is_visible() {
            // The card is not up, so the pane may have the surface back.
            crate::pdf_surface::set_card_up(false);
            return None;
        }
        // Up: the pane draws its own pages under it and leaves the surface to the card.
        crate::pdf_surface::set_card_up(true);
        let (w, h) = self.hover.card;
        let at = self.hover.place(window);
        let pane = self.preview.clone();
        // The card is the only thing that puts the pdf.js surface where a card is: the pane's own
        // body draws its pages itself, so the overlay measures the card and places the browser's
        // window on the card's body, under its header and inside its padding.
        let surface = self.preview.read(cx).card_surface();
        Some(
            deferred(
                anchored().position(at).child(
                    div()
                        .id("hover-card-layer")
                        .debug_selector(|| "hover-card-layer".to_owned())
                        .w(w)
                        .h(h)
                        // The list under it takes neither the wheel nor the pointer while the card
                        // is up: it belongs to the card, which closes when the pointer leaves both.
                        .occlude()
                        // A video open in the card owns the arrows here too, whether the focus
                        // sits on the card or back on the list under it.
                        .on_key_down(cx.listener(
                            |this, event: &gpui::KeyDownEvent, _, cx| {
                                let key = event.keystroke.key.as_str();
                                if !matches!(key, "left" | "right") || !this.video_open(cx) {
                                    return;
                                }
                                let sign = if key == "left" { -1. } else { 1. };
                                let moved = if event.keystroke.modifiers.control {
                                    this.video_seek_ctrl_by(sign, cx)
                                } else {
                                    this.video_seek_plain_by(sign, cx)
                                };
                                if moved {
                                    cx.stop_propagation();
                                }
                            },
                        ))
                        .on_hover(cx.listener(
                            |this, hovered: &bool, window, cx| {
                                this.hover_card_hover(*hovered, window, cx);
                            },
                        ))
                        .child(
                            gpui::canvas(
                                move |_bounds, _, _| {},
                                move |bounds, (), window, _cx| {
                                    let scale = window.scale_factor();
                                    let bar = f32::from(theme::h_bar()) + f32::from(theme::s_8());
                                    let pad = f32::from(theme::s_12());
                                    let frame = crate::pdf_surface::Frame {
                                        x: ((f32::from(bounds.origin.x) + pad) * scale).round()
                                            as i32,
                                        y: ((f32::from(bounds.origin.y) + bar) * scale).round()
                                            as i32,
                                        width: ((f32::from(bounds.size.width) - 2. * pad) * scale)
                                            .round() as i32,
                                        height: ((f32::from(bounds.size.height) - bar - pad) * scale)
                                            .round() as i32,
                                    };
                                    match surface.clone() {
                                        Some((path, spread)) => {
                                            let owner = crate::shell::window_ref(window)
                                                .map_or(0, crate::shell::WindowRef::raw);
                                            crate::pdf_surface::show_card(
                                                owner, frame, &path, spread,
                                            );
                                        }
                                        None => crate::pdf_surface::hide_card(),
                                    }
                                },
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        )
                        .child(pane)
                        .child(self.hover_grip(cx)),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl Explorer {
    /// The card's corner grip: dragging it sizes the card, and a press on it doesn't reach the
    /// list under the card.
    fn hover_grip(&self, cx: &mut Context<Self>) -> AnyElement {
        let hit = div()
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(16.))
            .occlude()
            .cursor_pointer();
        let line = div()
            .absolute()
            .right(px(3.))
            .bottom(px(3.))
            .size(px(8.))
            .rounded(px(2.))
            .border_1()
            .border_color(theme::line());
        Splitter::new("hover-card-grip", gpui::CursorStyle::ResizeUpLeftDownRight)
            .dragging(self.hover.grip.is_some())
            .on_start(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                this.hover.grip = Some((e.position, this.hover.card));
                cx.notify();
            }))
            .on_drag(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.hover_resize_card(e.position, cx);
            }))
            .on_end(cx.listener(|this, _: &DragEnd, _, cx| {
                if this.hover.grip.take().is_some() {
                    cx.notify();
                }
            }))
            .render(hit, line)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of preview has its own switch, and nothing with no preview to show opens a card.
    #[test]
    fn each_kind_follows_its_own_switch() {
        let all = HoverSettings::default();
        assert!(shows(FileKind::Image, &all, true));
        assert!(shows(FileKind::Pdf, &all, true));
        assert!(shows(FileKind::Document, &all, true));
        assert!(shows(FileKind::Code, &all, true));
        assert!(shows(FileKind::Video, &all, true));
        assert!(shows(FileKind::Audio, &all, true));
        assert!(shows(FileKind::Folder, &all, true));
        assert!(shows(FileKind::Archive, &all, true));
        assert!(
            !shows(FileKind::Folder, &all, false),
            "his folder switch turns a folder's card off"
        );
        assert!(
            shows(FileKind::Image, &all, false),
            "and leaves a picture's card on"
        );
        assert!(!shows(FileKind::Font, &all, true));
        assert!(!shows(FileKind::Executable, &all, true));
        assert!(!shows(FileKind::Other, &all, true));

        let images_off = HoverSettings {
            images: false,
            ..HoverSettings::default()
        };
        assert!(!shows(FileKind::Image, &images_off, true));
        assert!(
            shows(FileKind::Pdf, &images_off, true),
            "the other switches stay on"
        );

        let text_off = HoverSettings {
            text: false,
            ..HoverSettings::default()
        };
        assert!(!shows(FileKind::Text, &text_off, true));
        assert!(!shows(FileKind::Code, &text_off, true));
        assert!(shows(FileKind::Image, &text_off, true));
    }
}
