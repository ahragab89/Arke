//! Settings › Hover: the preview card a resting pointer shows, and the window Pin opens.

use std::borrow::Cow;

use gpui::{AnyElement, Context, SharedString, div, prelude::*, svg};
use rust_i18n::t;

use super::rows::{card, choice, regroup, set, switch, wrapping_card};
use super::{Page, SettingsPanel};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::keynav::KeyStop as _;
use crate::settings::{HoverSize, PIN_KEYS, Settings};
use crate::theme;

pub(super) fn draw(p: &Page<'_>, _cx: &mut Context<SettingsPanel>) -> Vec<AnyElement> {
    let Page { s, ui, .. } = *p;
    let rows = vec![
        card(
            Icon::Image,
            t!("settings.hover"),
            Some(t!("settings.hover_desc")),
            switch("hover-on", s.hover.on, |st| st.hover.on = !st.hover.on),
        ),
        card(
            Icon::HoverPreview,
            t!("settings.hover_mode"),
            Some(t!("settings.hover_mode_desc")),
            choice(
                "hover-mode",
                &[
                    (false, t!("settings.hover_mode_hover")),
                    (true, t!("settings.hover_mode_space")),
                ],
                s.hover.requires_space,
                |st, v| st.hover.requires_space = v,
                ui,
            ),
        ),
        card(
            Icon::Clock,
            t!("settings.hover_delay"),
            Some(t!("settings.hover_delay_desc")),
            choice(
                "hover-delay",
                &[
                    (200, Cow::Borrowed("0.2 s")),
                    (400, Cow::Borrowed("0.4 s")),
                    (700, Cow::Borrowed("0.7 s")),
                    (1200, Cow::Borrowed("1.2 s")),
                ],
                s.hover.delay_ms,
                |st, v| st.hover.delay_ms = v,
                ui,
            ),
        ),
        card(
            Icon::Dimensions,
            t!("settings.hover_size"),
            None,
            choice(
                "hover-size",
                &[
                    (HoverSize::Small, t!("settings.hover_size_small")),
                    (HoverSize::Medium, t!("settings.hover_size_medium")),
                    (HoverSize::Large, t!("settings.hover_size_large")),
                ],
                s.hover.size,
                |st, v| st.hover.size = v,
                ui,
            ),
        ),
        wrapping_card(
            "hover-kinds-card",
            Icon::FileExt,
            t!("settings.hover_kinds"),
            Some(t!("settings.hover_kinds_desc")),
            kind_toggles(s),
        ),
        card(
            Icon::Pin,
            t!("settings.hover_pin_key"),
            Some(t!("settings.hover_pin_key_desc")),
            choice(
                "hover-pin-key",
                &[
                    (PIN_KEYS[0].to_owned(), Cow::Borrowed("P")),
                    (PIN_KEYS[1].to_owned(), Cow::Borrowed("Shift+P")),
                    (PIN_KEYS[2].to_owned(), Cow::Borrowed("Ctrl+P")),
                    (PIN_KEYS[3].to_owned(), t!("settings.hover_pin_key_none")),
                ],
                s.hover.pin_key.clone(),
                |st, v| st.hover.pin_key = v,
                ui,
            ),
        ),
        card(
            Icon::Pin,
            t!("settings.hover_pin"),
            Some(t!("settings.hover_pin_desc")),
            switch("hover-pin-remember", s.hover.pin_remember, |st| {
                st.hover.pin_remember = !st.hover.pin_remember;
            }),
        ),
    ];
    regroup(
        rows,
        &[
            (Some(t!("settings.group_hover")), &[0, 1, 2, 3, 4]),
            (Some(t!("settings.group_hover_pin")), &[5, 6]),
        ],
    )
}

/// Which kinds of item the card previews: a chip each, accent colored when on. A kind switched off
/// opens no card at all.
fn kind_toggles(s: &Settings) -> AnyElement {
    let chips: [(Icon, Cow<'static, str>, bool, fn(&mut Settings)); 5] = [
        (
            Icon::Image,
            t!("settings.hover_kinds_images"),
            s.hover.images,
            |st| st.hover.images = !st.hover.images,
        ),
        (
            Icon::PageLine,
            t!("settings.hover_kinds_documents"),
            s.hover.documents,
            |st| st.hover.documents = !st.hover.documents,
        ),
        (
            Icon::FtSheet,
            t!("settings.hover_kinds_text"),
            s.hover.text,
            |st| st.hover.text = !st.hover.text,
        ),
        (
            Icon::FtVideo,
            t!("settings.hover_kinds_media"),
            s.hover.media,
            |st| st.hover.media = !st.hover.media,
        ),
        (
            Icon::Folder,
            t!("settings.hover_kinds_folders"),
            s.hover.folders,
            |st| st.hover.folders = !st.hover.folders,
        ),
    ];
    div()
        .debug_selector(|| "hover-kinds".to_owned())
        .flex()
        .flex_wrap()
        .justify_end()
        .gap(theme::s_6())
        .children(
            chips
                .into_iter()
                .enumerate()
                .map(|(ix, (icon, label, on, toggle))| {
                    let label = label.into_owned();
                    div()
                        .id(("hover-kind", ix))
                        .a11y_toggle(label.clone(), on)
                        .key_stop()
                        .h(theme::s_24())
                        .px(theme::s_12())
                        .flex()
                        .items_center()
                        .gap(theme::s_6())
                        .rounded(theme::R_FULL)
                        .border_1()
                        .cursor_pointer()
                        .text_size(theme::fs_12())
                        .when(on, |d| {
                            d.bg(theme::signal_wash())
                                .border_color(theme::signal_line())
                                .text_color(theme::text())
                        })
                        .when(!on, |d| {
                            d.border_color(theme::line_strong())
                                .text_color(theme::text_subtle())
                                .hover(|s| s.bg(theme::wash()))
                        })
                        .child(
                            svg()
                                .path(icon.path())
                                .size(theme::icon())
                                .text_color(theme::text_subtle()),
                        )
                        .child(SharedString::from(label))
                        .on_click(move |_, _, cx| set(cx, toggle))
                }),
        )
        .into_any_element()
}
