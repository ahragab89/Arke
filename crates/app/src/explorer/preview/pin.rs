//! The pinned preview: the hover card's Pin opens the item in a window of its own, which stays
//! open while the list moves on.
//!
//! The window keeps a preview entity of its own and its own channel for the reads, so the pane it
//! was pinned from is untouched and the pinned item can be scrolled and paged on its own. Where the
//! window was left is saved when Settings › Hover says to remember it, and the next one opens
//! there.

use std::path::PathBuf;

use arke_core::Entry;
use gpui::{
    App, Bounds, Context, Entity, Render, Task, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowOptions, div, point, prelude::*, px, size,
};

use super::{AppEvent, PreviewPane, PreviewProps};
use crate::explorer::Services;
use crate::settings::{PropertiesPlace, SettingsStore};
use crate::theme::{self, UiFont as _};

/// The window's starting size, and the smallest it can be dragged to.
const WIDTH: f32 = 460.;
const HEIGHT: f32 = 560.;
const MIN_WIDTH: f32 = 260.;
const MIN_HEIGHT: f32 = 220.;

/// Opens the pinned preview window for `path`.
pub(crate) fn open(
    services: Services,
    path: PathBuf,
    entry: Entry,
    cx: &mut App,
) -> Option<WindowHandle<PinnedPreview>> {
    let title = arke_core::tree::leaf(&entry.name).to_owned();
    let bounds = start_bounds(cx);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..Default::default()
            }),
            focus: true,
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            window_background: if theme::mica() {
                gpui::WindowBackgroundAppearance::MicaBackdrop
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            },
            ..Default::default()
        },
        move |window, cx| {
            if let Some(hwnd) = crate::shell::window_ref(window) {
                crate::platform::sys::label_app_window(hwnd);
            }
            cx.new(|cx| PinnedPreview::new(services, path, entry, window, cx))
        },
    );
    match opened {
        Ok(handle) => Some(handle),
        Err(err) => {
            log::error!("cannot open the pinned preview window: {err:#}");
            None
        }
    }
}

/// Where the window goes: where it was left when that is remembered and still on a screen, else
/// over the window it was pinned from.
fn start_bounds(cx: &mut App) -> Bounds<gpui::Pixels> {
    let hover = SettingsStore::global(cx).read(cx).settings.hover.clone();
    let saved = hover.pin_place.filter(|_| hover.pin_remember);
    let (w, h) = saved
        .as_ref()
        .map_or((WIDTH, HEIGHT), |p| (p.width, p.height.unwrap_or(HEIGHT)));
    let (w, h) = (theme::scaled_px(w), theme::scaled_px(h));
    let source = cx
        .active_window()
        .and_then(|handle| handle.update(cx, |_, window, _| window.bounds()).ok());
    let area = cx.primary_display().map(|d| d.visible_bounds());
    let center = source
        .map(|b| b.center())
        .or_else(|| area.map(|a| a.center()));
    let (x, y) = match (saved, center) {
        (Some(place), _) => (px(place.x), px(place.y)),
        (None, Some(c)) => (c.x - w / 2., c.y - h / 2.),
        (None, None) => (px(80.), px(80.)),
    };
    let (x, y) = match area {
        Some(a) => (
            x.max(a.origin.x).min(a.origin.x + a.size.width - w),
            y.max(a.origin.y).min(a.origin.y + a.size.height - h),
        ),
        None => (x, y),
    };
    Bounds::new(point(x, y), size(w, h))
}

/// One pinned preview window: the item, its own preview, and where it was left.
pub(crate) struct PinnedPreview {
    pane: Entity<PreviewPane>,
    _subscriptions: Vec<gpui::Subscription>,
    _pump: Task<()>,
}

impl PinnedPreview {
    fn new(
        services: Services,
        path: PathBuf,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::workspace::apply_theme(window, cx);
        // Its own channel: the reads of this preview never reach the pane it was pinned from.
        let (tx, rx) = flume::unbounded::<AppEvent>();
        let pane = cx.new(|cx| PreviewPane::new(services.clone(), tx, cx));
        let pump = cx.spawn(async move |this, cx| {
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
        let width = window.viewport_size().width;
        let screen = (window.viewport_size(), window.scale_factor());
        pane.update(cx, |pane, cx| {
            pane.set_props(
                PreviewProps {
                    width,
                    screen,
                    bordered: false,
                    ..PreviewProps::default()
                },
                cx,
            );
            pane.show(path.clone(), entry, cx);
        });
        let _subscriptions = vec![cx.observe_window_bounds(window, |this, window, cx| {
            this.bounds_changed(window, cx);
        })];
        let mut this = Self {
            pane,
            _subscriptions,
            _pump: pump,
        };
        // Where it opened is where the next one opens, even if it is never dragged: the window
        // that forgot its place was the other half of "the pin does not stick".
        this.remember(window, cx);
        this
    }

    /// The window moved or changed size: remembered when Settings › Hover says to.
    fn bounds_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.remember(window, cx);
    }

    /// Saves where the window is, when Settings › Hover says to.
    fn remember(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !SettingsStore::global(cx)
            .read(cx)
            .settings
            .hover
            .pin_remember
        {
            return;
        }
        let bounds = window.bounds();
        let place = PropertiesPlace {
            x: f32::from(bounds.origin.x),
            y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: Some(f32::from(bounds.size.height)),
            scale: Some(window.scale_factor()),
            other: serde_json::Map::new(),
        };
        SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(|s| s.hover.pin_place = Some(place), cx);
        });
    }
}

impl Render for PinnedPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The pane sizes its content from the window, so a resize lays it out again.
        let width = window.viewport_size().width;
        let screen = (window.viewport_size(), window.scale_factor());
        self.pane.update(cx, |pane, cx| {
            pane.set_props(
                PreviewProps {
                    width,
                    screen,
                    bordered: false,
                    ..PreviewProps::default()
                },
                cx,
            );
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::overlay())
            .ui_font()
            .text_size(theme::fs_13())
            .text_color(theme::text())
            .child(div().flex_1().min_h_0().child(self.pane.clone()))
    }
}
