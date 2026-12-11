//! The picture in the pane: the whole of it inside its frame by default, zoomed with the wheel or
//! the bar's buttons, turned, and panned by dragging, with a bar of controls along the bottom of
//! the frame while the pointer is on it (the video's bar behaves the same way).
//!
//! - Nothing is cropped: the aspect is kept and the bands around the picture are left empty. Fit
//!   width fills the frame's width and lets a tall picture reach past it, which is where the drag
//!   pans; the wheel zooms around the pointer.
//! - While the bar shows, the picture fits the room above it, so the bar never covers it.
//! - Turning a picture decodes it again, turned, in the background (`AppEvent::TurnImage`), so the
//!   turn costs nothing on the UI thread and a turned page stays sharp.
//! - The bar shows while the pointer is over the frame; its chevron folds it away and leaves a
//!   chevron in the corner that brings it back.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, RenderImage, ScrollEvent, Window, canvas, div, img,
    linear_color_stop, linear_gradient, point, prelude::*, px, svg,
};
use rust_i18n::t;

use super::pane::PreviewPane;
use super::video::{player_button, player_text_button};
use super::zoom::{ZOOM_MAX, ZOOM_STEP, clamp_pan};
use super::{IMAGE_SIDE, Preview, PreviewBody};
use super::super::{AppEvent, spawn_thread};
use crate::assets::Icon;
use crate::theme;

/// How the picture is sized in its frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fit {
    /// The whole picture inside the frame, as large as it goes: nothing cropped.
    Window,
    /// The frame's width, however tall the picture is.
    Width,
    /// One picture pixel to one screen pixel.
    Actual,
    /// A zoom of its own, from the wheel or the bar.
    Scale,
}

/// The room the bar takes at the bottom of the frame while it shows.
fn bar_h() -> Pixels {
    theme::h_ctl() + theme::s_16()
}

/// One picture's place in the pane: how it is sized, which way it is turned, where it is panned,
/// and whether the pointer is on it (the bar shows then).
pub(super) struct ImageStage {
    /// How the picture is sized.
    fit: Fit,
    /// Zoom relative to actual size, while `fit` is [`Fit::Scale`].
    scale: f32,
    /// Quarter turns clockwise.
    quarter: u8,
    /// The picture's top-left relative to the picture area's.
    pan: Point<Pixels>,
    /// The picture area's bounds, known after paint.
    view: Rc<Cell<Bounds<Pixels>>>,
    /// A press's start and last position: a drag pans the picture.
    press: Option<(Point<Pixels>, Point<Pixels>)>,
    /// The pointer is over the frame: the bar shows.
    hovered: bool,
    /// The bar's chevron folded it away.
    folded: bool,
    /// The picture turned, and the quarter turn it was made for.
    turned: Option<(u8, Arc<RenderImage>)>,
    /// Bumped by every turn: a picture of an older one is dropped when it arrives.
    turn_generation: u64,
}

impl Default for ImageStage {
    fn default() -> Self {
        Self {
            fit: Fit::Window,
            scale: 1.,
            quarter: 0,
            pan: Point::default(),
            view: Rc::default(),
            press: None,
            hovered: false,
            folded: false,
            turned: None,
            turn_generation: 0,
        }
    }
}

impl ImageStage {
    /// Back to the whole picture, upright and centered; the turned one goes with it.
    pub(super) fn reset(&mut self) -> Option<Arc<RenderImage>> {
        self.fit = Fit::Window;
        self.scale = 1.;
        self.quarter = 0;
        self.pan = Point::default();
        self.press = None;
        self.turn_generation += 1;
        self.turned.take().map(|(_, image)| image)
    }

    /// The picture turned `quarter` turns, once it is made.
    pub(super) fn set_turned(&mut self, quarter: u8, image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
        self.turned
            .replace((quarter, image))
            .map(|(_, old)| old)
    }

    /// The picture to draw: the turned one once it is ready, else the one that was read.
    fn source(&self, read: &Arc<RenderImage>) -> Arc<RenderImage> {
        match &self.turned {
            Some((quarter, image)) if *quarter == self.quarter => Arc::clone(image),
            _ => Arc::clone(read),
        }
    }

    /// The picture's width and height after its quarter turns.
    fn turned_size(&self, size: (u32, u32)) -> (u32, u32) {
        if self.quarter % 2 == 0 {
            size
        } else {
            (size.1, size.0)
        }
    }

    /// The picture at 100%: one picture pixel to one screen pixel (`factor` is the window's).
    fn actual(&self, size: (u32, u32), factor: f32) -> gpui::Size<Pixels> {
        let (width, height) = self.turned_size(size);
        gpui::size(px(width as f32 / factor), px(height as f32 / factor))
    }

    /// The scale the picture is drawn at, relative to its actual size. Fit never enlarges a small
    /// picture past its own pixels; fit width does, because that is what was asked for.
    fn scale_of(&self, frame: gpui::Size<Pixels>, actual: gpui::Size<Pixels>) -> f32 {
        let window = (frame.width / actual.width)
            .min(frame.height / actual.height)
            .min(1.);
        match self.fit {
            Fit::Window => window,
            Fit::Width => (frame.width / actual.width).min(ZOOM_MAX),
            Fit::Actual => 1.,
            Fit::Scale => self.scale,
        }
    }

    /// The picture's size in `frame`, at the fit it is set to.
    fn content(&self, frame: gpui::Size<Pixels>, size: (u32, u32), factor: f32) -> gpui::Size<Pixels> {
        let actual = self.actual(size, factor);
        let scale = self.scale_of(frame, actual);
        gpui::size(actual.width * scale, actual.height * scale)
    }

    /// Where the picture goes in `frame`: its size, and its top-left corner.
    fn placed(
        &self,
        frame: Bounds<Pixels>,
        size: (u32, u32),
        factor: f32,
    ) -> (gpui::Size<Pixels>, Point<Pixels>) {
        let content = self.content(frame.size, size, factor);
        let pan = clamp_pan(self.pan, content, frame.size);
        (
            content,
            point(frame.origin.x + pan.x, frame.origin.y + pan.y),
        )
    }

    /// Centers the picture in `frame` at the size it has now: a new fit starts from the middle.
    fn center(&mut self, frame: Bounds<Pixels>, size: (u32, u32), factor: f32) {
        let content = self.content(frame.size, size, factor);
        self.pan = point(
            (frame.size.width - content.width) / 2.,
            (frame.size.height - content.height) / 2.,
        );
    }

    /// Zooms to `next` (relative to actual size), keeping the picture's point at `at` (frame
    /// coordinates) where it is.
    fn zoom_to(
        &mut self,
        next: f32,
        at: Point<Pixels>,
        frame: Bounds<Pixels>,
        size: (u32, u32),
        factor: f32,
    ) {
        let actual = self.actual(size, factor);
        let window = (frame.size.width / actual.width)
            .min(frame.size.height / actual.height)
            .min(1.);
        let next = next.max(window.min(1.)).min(ZOOM_MAX);
        let current = self.scale_of(frame.size, actual);
        let shown = gpui::size(actual.width * current, actual.height * current);
        let pan = clamp_pan(self.pan, shown, frame.size);
        let fx = (at.x - pan.x) / shown.width;
        let fy = (at.y - pan.y) / shown.height;
        let content = gpui::size(actual.width * next, actual.height * next);
        self.fit = Fit::Scale;
        self.scale = next;
        self.pan = clamp_pan(
            point(at.x - content.width * fx, at.y - content.height * fy),
            content,
            frame.size,
        );
    }
}

impl PreviewPane {
    /// The picture in the pane's frame: the whole of it by default, the bar over the bottom of the
    /// frame while the pointer is on it.
    pub(super) fn pane_image(
        &self,
        preview: &Preview,
        frame: gpui::Size<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let PreviewBody::Image {
            image,
            width,
            height,
            ..
        } = &preview.body
        else {
            return div().into_any_element();
        };
        let size = (*width, *height);
        let factor = window.scale_factor();
        let stage = &self.previewer.image;
        let bar_up = stage.hovered && !stage.folded;
        let room = gpui::size(
            frame.width,
            if bar_up {
                (frame.height - bar_h()).max(px(1.))
            } else {
                frame.height
            },
        );
        let area = Bounds::new(Point::default(), room);
        let (content, origin) = stage.placed(area, size, factor);
        let panning = content.width > room.width || content.height > room.height;
        let view = Rc::clone(&stage.view);
        let capture = canvas(move |bounds, _, _| view.set(bounds), |_, (), _, _| {})
            .absolute()
            .size_full();
        let picture = img(stage.source(image))
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(content.width)
            .h(content.height)
            .rounded(theme::r_8());
        let picture_area = div()
            .id("pane-image-area")
            .debug_selector(|| "pane-image-area".into())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(if bar_up { bar_h() } else { px(0.) })
            .overflow_hidden()
            .when(panning, |d| d.cursor(gpui::CursorStyle::OpenHand))
            .child(capture)
            .child(picture)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.previewer.image.press = Some((e.position, e.position));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                let Some((start, last)) = this.previewer.image.press else {
                    return;
                };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.previewer.image.press = None;
                    return;
                }
                if e.position != last {
                    this.pan_image(e.position - last, window.scale_factor(), cx);
                }
                this.previewer.image.press = Some((start, e.position));
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.previewer.image.press.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                this.previewer.ctrl_wheel.set(true);
                let line = theme::scaled_px(20.);
                let notches = e.delta.pixel_delta(line).y / (line * 3.);
                let at = e.position - this.previewer.image.view.get().origin;
                this.zoom_image(at, notches, window.scale_factor(), cx);
                cx.stop_propagation();
            }));
        // Built before the stage so the closures below are the only ones holding the context.
        let bar = bar_up.then(|| self.image_bar(size, window, cx));
        let reopen = stage.folded.then(|| self.image_reopen(cx));
        div()
            .id("pane-image")
            .debug_selector(|| "pane-image".into())
            .relative()
            .size_full()
            .overflow_hidden()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.previewer.image.hovered != *hovered {
                    this.previewer.image.hovered = *hovered;
                    cx.notify();
                }
            }))
            .child(picture_area)
            .children(bar)
            .children(reopen)
            .into_any_element()
    }

    /// The bar over the bottom of the frame: the zoom, the fit, and the turn.
    fn image_bar(&self, size: (u32, u32), window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let factor = window.scale_factor();
        let stage = &self.previewer.image;
        let room = stage.view.get().size;
        let percent = stage.scale_of(room, stage.actual(size, factor)) * 100.;
        let middle = point(room.width / 2., room.height / 2.);
        let bar = div()
            .id("pane-image-bar")
            .debug_selector(|| "pane-image-bar".into())
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(bar_h())
            .occlude()
            .px(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_2())
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::video_scrim_clear(), 0.),
                linear_color_stop(theme::video_scrim(), 1.),
            ))
            .text_size(theme::fs_12())
            .text_color(theme::video_ink())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(player_button(
                "pane-image-zoom-out",
                Icon::ZoomOut,
                t!("preview.image_zoom_out").to_string(),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.zoom_image(middle, -1., window.scale_factor(), cx);
                }),
            ))
            .child(
                div()
                    .debug_selector(|| "pane-image-percent".into())
                    .min_w(px(48.))
                    .text_center()
                    .child(format!("{percent:.0}%")),
            )
            .child(player_button(
                "pane-image-zoom-in",
                Icon::ZoomIn,
                t!("preview.image_zoom_in").to_string(),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.zoom_image(middle, 1., window.scale_factor(), cx);
                }),
            ))
            .child(div().flex_none().w(theme::s_8()))
            .child(player_text_button(
                "pane-image-fit",
                t!("preview.zoom_fit").to_string(),
                t!("preview.image_fit").to_string(),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.fit_image(Fit::Window, window.scale_factor(), cx);
                }),
            ))
            .child(player_text_button(
                "pane-image-fit-width",
                t!("preview.image_fit_width").to_string(),
                t!("preview.image_fit_width_tip").to_string(),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.fit_image(Fit::Width, window.scale_factor(), cx);
                }),
            ))
            .child(player_text_button(
                "pane-image-actual",
                t!("preview.image_actual_size").to_string(),
                t!("preview.image_actual_tip").to_string(),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.fit_image(Fit::Actual, window.scale_factor(), cx);
                }),
            ))
            .child(div().flex_1())
            .child(player_button(
                "pane-image-turn-left",
                Icon::RotateLeft,
                t!("preview.image_turn_left").to_string(),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.turn_image(-1, window.scale_factor(), cx);
                }),
            ))
            .child(player_button(
                "pane-image-turn-right",
                Icon::RotateRight,
                t!("preview.image_turn_right").to_string(),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.turn_image(1, window.scale_factor(), cx);
                }),
            ))
            .child(player_button(
                "pane-image-fold",
                Icon::ChevronDown,
                t!("preview.image_hide_bar").to_string(),
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.previewer.image.folded = true;
                    cx.notify();
                }),
            ));
        bar.into_any_element()
    }

    /// The chevron a folded bar leaves in the corner of the picture: it brings the bar back.
    fn image_reopen(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("pane-image-reopen")
            .debug_selector(|| "pane-image-reopen".into())
            .absolute()
            .right(theme::s_8())
            .bottom(theme::s_8())
            .occlude()
            .size(theme::h_ctl())
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::r_8())
            .cursor_pointer()
            .bg(theme::video_scrim())
            .hover(|s| s.bg(theme::video_wash()))
            .tooltip(crate::workspace::tooltip(
                t!("preview.image_show_bar").to_string(),
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.previewer.image.folded = false;
                cx.notify();
                cx.stop_propagation();
            }))
            .child(
                svg()
                    .path(Icon::ArrowUp.path())
                    .size(theme::icon())
                    .text_color(theme::video_ink()),
            )
            .into_any_element()
    }

    /// A drag on the picture moves it, within its own edges.
    fn pan_image(&mut self, delta: Point<Pixels>, factor: f32, cx: &mut Context<Self>) {
        let Some(Preview {
            body: PreviewBody::Image { width, height, .. },
            ..
        }) = &self.preview
        else {
            return;
        };
        let size = (*width, *height);
        let frame = Bounds::new(Point::default(), self.previewer.image.view.get().size);
        let stage = &mut self.previewer.image;
        let content = stage.content(frame.size, size, factor);
        stage.pan = clamp_pan(stage.pan + delta, content, frame.size);
        cx.notify();
    }

    /// The wheel or the bar's + and −: `notches` in (positive) or out, keeping the picture's point
    /// at `at` (frame coordinates) where it is.
    fn zoom_image(&mut self, at: Point<Pixels>, notches: f32, factor: f32, cx: &mut Context<Self>) {
        if notches == 0. {
            return;
        }
        let Some(Preview {
            body: PreviewBody::Image { width, height, .. },
            ..
        }) = &self.preview
        else {
            return;
        };
        let size = (*width, *height);
        let frame = Bounds::new(Point::default(), self.previewer.image.view.get().size);
        if frame.size.width <= px(0.) {
            return;
        }
        let stage = &mut self.previewer.image;
        let current = stage.scale_of(frame.size, stage.actual(size, factor));
        stage.zoom_to(current * ZOOM_STEP.powf(notches), at, frame, size, factor);
        cx.notify();
    }

    /// The bar's fit buttons: the whole picture, its width, or its own pixels.
    fn fit_image(&mut self, fit: Fit, factor: f32, cx: &mut Context<Self>) {
        let Some(Preview {
            body: PreviewBody::Image { width, height, .. },
            ..
        }) = &self.preview
        else {
            return;
        };
        let size = (*width, *height);
        let frame = Bounds::new(Point::default(), self.previewer.image.view.get().size);
        let stage = &mut self.previewer.image;
        stage.fit = fit;
        stage.center(frame, size, factor);
        cx.notify();
    }

    /// The bar's turn buttons: a quarter turn clockwise (`delta` of 1) or back.
    fn turn_image(&mut self, delta: i8, factor: f32, cx: &mut Context<Self>) {
        let Some(Preview {
            path,
            body: PreviewBody::Image { width, height, .. },
            ..
        }) = &self.preview
        else {
            return;
        };
        let (path, size) = (path.clone(), (*width, *height));
        let frame = Bounds::new(Point::default(), self.previewer.image.view.get().size);
        let stage = &mut self.previewer.image;
        stage.quarter = (i16::from(stage.quarter) + i16::from(delta)).rem_euclid(4) as u8;
        stage.turn_generation += 1;
        let generation = stage.turn_generation;
        let quarter = stage.quarter;
        stage.center(frame, size, factor);
        let fs = Arc::clone(&self.services.fs);
        let tx = self.events_tx.clone();
        spawn_thread("turn-image", move || {
            let image = fs
                .read(&path, arke_core::filetype::MAX_THUMBNAIL_SOURCE)
                .ok()
                .and_then(|bytes| arke_core::thumbs::decode_photo(&bytes, IMAGE_SIDE).ok())
                .and_then(|photo| crate::media::turned_render_image(photo.image, quarter));
            let _ = tx.send(AppEvent::TurnImage { generation, quarter, image });
        });
        cx.notify();
    }

    /// The turned picture is ready, or a turn was overtaken by another.
    pub(in crate::explorer) fn handle_turn_image(
        &mut self,
        generation: u64,
        quarter: u8,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.image.turn_generation {
            if let Some(image) = image {
                crate::media::drop_image_later(image, cx);
            }
            return;
        }
        match image {
            Some(image) => {
                if let Some(old) = self.previewer.image.set_turned(quarter, image) {
                    crate::media::drop_image_later(old, cx);
                }
                cx.notify();
            }
            None => {}
        }
    }
}
