//! Quick Look in a window of its own: borderless, at the top of the screen Arke's window is on, so
//! the card starts where the screen starts instead of where Arke's window does.
//!
//! The window keeps a preview of its own and its own channel for the reads, as the pinned preview
//! does, so the pane in Arke's window is untouched. It draws the same card the pane draws inside
//! Arke's window ([`PreviewPane::render_quick_look`]) and closes when Quick Look closes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use arke_core::Entry;
use gpui::{
    App, Bounds, Context, Entity, Render, Task, Window, WindowBounds, WindowHandle, WindowOptions,
    div, point, prelude::*,
};

use super::{AppEvent, PreviewPane, PreviewProps};
use crate::explorer::Services;

/// The card is drawn in its own window: the pane in Arke's window leaves it out, so one card shows.
static CARD_ELSEWHERE: AtomicBool = AtomicBool::new(false);

/// Whether the card is drawn somewhere other than Arke's own window.
pub(crate) fn card_elsewhere() -> bool {
    CARD_ELSEWHERE.load(Ordering::Relaxed)
}

/// What the Explorer tells the card's window.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CardSignal {
    /// Quick Look is closed: take the window down.
    Close,
}

/// Opens the card's window over `area`, at the top of the screen.
pub(crate) fn open(
    services: Services,
    path: PathBuf,
    entry: Entry,
    area: Bounds<gpui::Pixels>,
    signals: flume::Receiver<CardSignal>,
    cx: &mut App,
) -> Option<WindowHandle<CardWindow>> {
    let card = super::quick_look::look_card(area.size);
    // The top of the screen, centered across it: the card starts where the screen starts.
    let bounds = Bounds::new(
        point(
            area.origin.x + (area.size.width - card.width) / 2.,
            area.origin.y,
        ),
        card,
    );
    CARD_ELSEWHERE.store(true, Ordering::Relaxed);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        move |window, cx| {
            if let Some(hwnd) = crate::shell::window_ref(window) {
                crate::platform::sys::label_app_window(hwnd);
            }
            cx.new(|cx| CardWindow::new(services, path, entry, signals, window, cx))
        },
    );
    match opened {
        Ok(handle) => Some(handle),
        Err(err) => {
            CARD_ELSEWHERE.store(false, Ordering::Relaxed);
            log::error!("cannot open the card's own window: {err:#}");
            None
        }
    }
}

/// One card window: the item, its own preview, and the signal that takes it down.
pub(crate) struct CardWindow {
    pane: Entity<PreviewPane>,
    _pump: Task<()>,
}

impl CardWindow {
    fn new(
        services: Services,
        path: PathBuf,
        entry: Entry,
        signals: flume::Receiver<CardSignal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::workspace::apply_theme(window, cx);
        // Its own channel: the reads of this preview never reach the pane in Arke's window.
        let (tx, rx) = flume::unbounded::<AppEvent>();
        let pane = cx.new(|cx| PreviewPane::new(services.clone(), tx, cx));
        let reads = cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv_async().await {
                let handled = this.update(cx, |this, cx| {
                    this.pane
                        .update(cx, |pane, cx| pane.handle_app_event(event, cx));
                });
                if handled.is_err() {
                    return;
                }
            }
        });
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(signal) = signals.recv_async().await {
                match signal {
                    CardSignal::Close => {
                        CARD_ELSEWHERE.store(false, Ordering::Relaxed);
                        let _ = this.update_in(cx, |_, window, _| window.remove_window());
                        return;
                    }
                }
            }
        });
        let width = window.viewport_size().width;
        let screen = (window.viewport_size(), window.scale_factor());
        pane.update(cx, |pane, cx| {
            pane.set_props(
                PreviewProps {
                    card: false,
                    own_window: true,
                    look_open: true,
                    width,
                    screen,
                    bordered: false,
                    ..PreviewProps::default()
                },
                cx,
            );
            pane.show(path.clone(), entry, cx);
        });
        let this = Self {
            pane,
            _pump: pump,
        };
        let _ = reads;
        this
    }
}

impl Render for CardWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The card sizes itself from the window, so a resize lays it out again.
        let width = window.viewport_size().width;
        let screen = (window.viewport_size(), window.scale_factor());
        let card = self.pane.update(cx, |pane, cx| {
            pane.set_props(
                PreviewProps {
                    card: false,
                    own_window: true,
                    look_open: true,
                    width,
                    screen,
                    bordered: false,
                    ..PreviewProps::default()
                },
                cx,
            );
            pane.render_quick_look(window, cx)
        });
        div()
            .id("card-window")
            .debug_selector(|| "card-window".to_owned())
            .size_full()
            .when_some(card, |this, card| this.child(card))
    }
}
