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

use super::{AppEvent, PreviewEvent, PreviewPane, PreviewProps};
use crate::explorer::Services;

/// The card is drawn in its own window: the pane in Arke's window leaves it out, so one card shows.
static CARD_ELSEWHERE: AtomicBool = AtomicBool::new(false);

/// Where the pointer is on the screen. A window is told nothing when the pointer leaves it, so the
/// card has to look.
#[cfg(windows)]
fn cursor_at() -> Option<(f32, f32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut at = POINT::default();
    // SAFETY: GetCursorPos writes only the point it is handed.
    unsafe { GetCursorPos(&mut at).ok()? };
    Some((at.x as f32, at.y as f32))
}

/// Whether the left button is down: an edge being dragged takes the pointer outside the card, and
/// that is not the pointer leaving.
#[cfg(windows)]
fn left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: no arguments, no memory touched.
    unsafe { GetAsyncKeyState(0x01) < 0 }
}

#[cfg(not(windows))]
fn cursor_at() -> Option<(f32, f32)> {
    None
}

#[cfg(not(windows))]
fn left_button_down() -> bool {
    false
}

/// Whether the card is drawn somewhere other than Arke's own window.
pub(crate) fn card_elsewhere() -> bool {
    CARD_ELSEWHERE.load(Ordering::Relaxed)
}

/// What the Explorer tells the card's window.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CardSignal {
    /// Quick Look is closed: take the window down.
    Close,
    /// The cursor's place in the list and the list's length: the card's bottom bar says where the
    /// item is, and the card in its own window was saying "0 of 0".
    Position(Option<usize>, usize),
}

/// What the card's window tells the Explorer: its own buttons, and the pointer leaving it, which
/// are the Explorer's to act on because Quick Look is its state.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CardFromWindow {
    /// The pointer left the card for empty space.
    Left,
    /// Its Close button.
    Close,
    /// Its Pin button.
    Pin,
}

/// Opens the card's window over `area`, at the top of the screen.
pub(crate) fn open(
    services: Services,
    path: PathBuf,
    entry: Entry,
    area: Bounds<gpui::Pixels>,
    signals: flume::Receiver<CardSignal>,
    back: flume::Sender<CardFromWindow>,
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
            cx.new(|cx| CardWindow::new(services, path, entry, signals, back, window, cx))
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
    back: flume::Sender<CardFromWindow>,
    /// The pointer is on the card: only a pointer that was on it and left dismisses it.
    hovered: bool,
    /// Where the item is in the list, from the Explorer: the bottom bar's "n of m".
    position: (Option<usize>, usize),
    _subscriptions: Vec<gpui::Subscription>,
    /// The reads of this card's preview: dropped with the window, so they must be kept.
    _reads: Task<()>,
    /// The pointer watch: the card goes when the pointer has left it for empty space.
    _watch: Task<()>,
    _pump: Task<()>,
}

impl CardWindow {
    fn new(
        services: Services,
        path: PathBuf,
        entry: Entry,
        signals: flume::Receiver<CardSignal>,
        back: flume::Sender<CardFromWindow>,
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
                    CardSignal::Position(at, len) => {
                        let _ = this.update(cx, |this, cx| {
                            this.position = (at, len);
                            cx.notify();
                        });
                    }
                    CardSignal::Close => {
                        CARD_ELSEWHERE.store(false, Ordering::Relaxed);
                        // Nothing this window put on the screen outlives it: the card is down, and
                        // any surface asked for while it was up goes with it.
                        crate::pdf_surface::set_card_up(false);
                        crate::pdf_surface::hide_card();
                        crate::pdf_surface::hide();
                        let _ = this.update_in(cx, |_, window, _| window.remove_window());
                        return;
                    }
                }
            }
        });
        // The card's own width, not the window's: the stage is sized from it, as in Arke's window.
        let width = super::quick_look::look_card(window.viewport_size()).width;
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
        // Its own bar's buttons are the Explorer's: they come back as signals, because Quick Look
        // and its pin are the Explorer's state.
        let to_explorer = back.clone();
        let subscriptions = vec![cx.subscribe_in(&pane, window, move |_, _, event: &PreviewEvent, _, _| {
            match event {
                PreviewEvent::CloseLook => {
                    let _ = to_explorer.send(CardFromWindow::Close);
                }
                PreviewEvent::PinLook => {
                    let _ = to_explorer.send(CardFromWindow::Pin);
                }
                _ => {}
            }
        })];
        let back_for_watch = back.clone();
        let watch = cx.spawn_in(window, async move |this, cx| {
            let mut was_inside = false;
            let mut outside_for = 0u32;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let state = this.update_in(cx, |_, window, _| {
                    let b = window.bounds();
                    // A drag of an edge ends with the pointer just outside the new edge, which is
                    // not the pointer leaving the card: only a pointer well off it dismisses.
                    let slack = 32.;
                    let inside = cursor_at().is_some_and(|(x, y)| {
                        x >= f32::from(b.origin.x) - slack
                            && x <= f32::from(b.origin.x + b.size.width) + slack
                            && y >= f32::from(b.origin.y) - slack
                            && y <= f32::from(b.origin.y + b.size.height) + slack
                    });
                    (inside, left_button_down())
                });
                let Ok((inside, pressed)) = state else {
                    return;
                };
                if inside {
                    was_inside = true;
                    outside_for = 0;
                    continue;
                }
                if !was_inside || pressed {
                    outside_for = 0;
                    continue;
                }
                outside_for += 1;
                // A moment off the card, as leaving the file is in Arke's window.
                if outside_for >= 3 {
                    let _ = back_for_watch.send(CardFromWindow::Left);
                    return;
                }
            }
        });
        Self {
            pane,
            back,
            hovered: false,
            position: (None, 0),
            _subscriptions: subscriptions,
            _reads: reads,
            _watch: watch,
            _pump: pump,
        }
    }
}

impl Render for CardWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The card sizes itself from the window, so a resize lays it out again.
        let width = super::quick_look::look_card(window.viewport_size()).width;
        let screen = (window.viewport_size(), window.scale_factor());
        let card = self.pane.update(cx, |pane, cx| {
            pane.set_props(
                PreviewProps {
                    card: false,
                    own_window: true,
                    look_open: true,
                    position: self.position,
                    width,
                    screen,
                    bordered: false,
                    ..PreviewProps::default()
                },
                cx,
            );
            pane.render_quick_look(window, cx)
        });
        // A card edge dragged in this window saves its size for all windows; the window follows it,
        // so the card is never smaller than the window it sits in.
        if let (Some(w), Some(h)) = crate::prefs::look_size() {
            let now = window.viewport_size();
            if (f32::from(now.width) - f32::from(w)).abs() > 1. || (f32::from(now.height) - f32::from(h)).abs() > 1. {
                window.resize(gpui::size(w, h));
            }
        }
        div()
            .id("card-window")
            .debug_selector(|| "card-window".to_owned())
            .size_full()
            .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                if !*hovered && this.hovered {
                    let _ = this.back.send(CardFromWindow::Left);
                }
                this.hovered = *hovered;
            }))
            .when_some(card, |this, card| this.child(card))
    }
}
