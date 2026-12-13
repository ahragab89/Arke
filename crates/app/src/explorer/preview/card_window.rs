//! The preview card in a window of its own: borderless, at the top of the screen Arke's window is
//! on, so the card reaches the screen's top and not only the top of Arke's window. He asked for
//! exactly that: the preview starts where the screen starts, and the band above it was the desktop.
//!
//! The card draws the same thing it drew inside Arke's window - the same pane, the same bar, the
//! same page or film - because it is the same preview pane, drawn here instead of there.

use gpui::{
    AnyElement, App, Bounds, Context, Entity, Render, Window, WindowBounds, WindowOptions, div,
    point, prelude::*, px, size,
};

use super::PreviewPane;

/// The card's window: it holds the preview pane that draws the card.
pub(crate) struct CardWindow {
    pane: Entity<PreviewPane>,
}

impl CardWindow {
    /// A window showing `pane`'s card.
    pub(crate) fn new(pane: Entity<PreviewPane>, cx: &mut Context<Self>) -> Self {
        Self { pane }
    }

    /// The card's own element, drawn by the pane it belongs to.
    fn card(&self, cx: &mut Context<Self>) -> AnyElement {
        self.pane
            .update(cx, |pane, cx| pane.card_element(cx))
    }
}

impl Render for CardWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("card-window")
            .debug_selector(|| "card-window".to_owned())
            .size_full()
            .overflow_hidden()
            .child(self.card(cx))
    }
}

/// Where the card's window goes: the top of the display Arke's window is on, as wide and as tall as
/// the card itself.
fn card_bounds(cx: &App, width: f32, height: f32) -> Bounds<gpui::Pixels> {
    let display = cx.primary_display().map(|d| d.bounds());
    let origin = display.map_or_else(gpui::Point::default, |b| b.origin);
    Bounds::new(origin, size(px(width), px(height)))
}

/// Opens the card's window on `pane`, at the top of the screen. `None` when the window could not be
/// opened: the card then stays in Arke's window, where it has always been.
pub(crate) fn open(
    pane: Entity<PreviewPane>,
    width: f32,
    height: f32,
    cx: &mut App,
) -> Option<gpui::WindowHandle<CardWindow>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(card_bounds(cx, width, height))),
        titlebar: None,
        focus: false,
        show: true,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    cx.open_window(options, move |_, cx| cx.new(|cx| CardWindow::new(pane, cx)))
        .inspect_err(|err| log::warn!("could not open the card's own window: {err:#}"))
        .ok()
}
