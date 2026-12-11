//! The hover card: the item's preview in a small box at the pointer (`explorer/hover.rs` decides
//! when it shows and where it goes; this draws it).
//!
//! It is the side pane's own layout at card size: the name and type in a bar with Pin and Close,
//! then the content the pane draws (image, PDF page, text, document, folder, archive, video
//! poster), sized from the card's width so it fits.

use gpui::{AnyElement, ClickEvent, Context, SharedString, div, prelude::*};
use rust_i18n::t;

use super::pane::{PreviewEvent, PreviewPane};
use crate::assets::Icon;
use crate::explorer::kind_icon;
use crate::theme::{self, UiFont as _};

impl PreviewPane {
    /// The card a hover shows. Nothing read yet draws the loading skeleton the pane shows too, so
    /// the card appears at once and fills in.
    pub(in crate::explorer) fn render_hover_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let (name, meta, kind) = match self.preview.as_ref() {
            Some(preview) => (
                SharedString::from(arke_core::tree::leaf(&preview.entry.name).to_owned()),
                SharedString::from(self.look_meta(preview)),
                arke_core::filetype::known_kind(&preview.path, &preview.entry),
            ),
            None => (
                SharedString::default(),
                SharedString::default(),
                arke_core::filetype::FileKind::Other,
            ),
        };
        let header = div()
            .h(theme::h_bar())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_8())
            .pl(theme::s_12())
            .pr(theme::s_4())
            .child(kind_icon(kind, theme::icon_lg()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().font_weight(theme::FW_STRONG).child(name))
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::fs_11())
                            .text_color(theme::text_subtle())
                            .child(meta),
                    ),
            )
            .child(super::super::ghost_button(
                "hover-enlarge",
                Icon::Fullscreen,
                true,
                t!("hover.enlarge"),
                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PreviewEvent::EnlargeHover)),
            ))
            .child(super::super::ghost_button(
                "hover-pin",
                Icon::Pin,
                true,
                t!("hover.pin"),
                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PreviewEvent::PinHover)),
            ))
            .child(super::super::ghost_button(
                "hover-close",
                Icon::Close,
                true,
                t!("hover.close"),
                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PreviewEvent::CloseHover)),
            ));
        let body = self.preview_column(
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .px(theme::s_12())
                .pb(theme::s_12()),
            cx,
        );
        div()
            .id("hover-card")
            .size_full()
            .flex()
            .flex_col()
            // No frame and no rounded corners: the card's shadow alone sets it off the desktop.
            .bg(theme::overlay())
            .shadow(theme::elev_3())
            .overflow_hidden()
            .ui_font()
            .text_size(theme::fs_13())
            .text_color(theme::text())
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
