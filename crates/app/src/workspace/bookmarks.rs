//! The bookmarks bar: the favorites as a strip under the tabs, as a browser has it.
//!
//! It shows the same favorites the sidebar does, so a folder pinned anywhere appears here too.
//! Each entry wears the folder's own Windows icon, the yellow one Explorer draws, the same icon
//! the shortcuts bar shows. Clicking one goes there in the active pane; Ctrl+click opens it in a
//! tab of its own. More entries than fit scroll sideways with the mouse wheel instead of being
//! cut off. Settings › Appearance turns the bar off.

use super::Workspace;
use super::sidebar::tree::place_default_name;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::settings::SettingsStore;
use crate::theme;
use gpui::{AnyElement, ClickEvent, Context, SharedString, div, prelude::*};

impl Workspace {
    /// The strip under the tabs: nothing when Settings › Appearance turns it off or nothing is
    /// pinned.
    pub(super) fn render_bookmarks_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let places = self.active_view().read(cx).places.clone();
        let items: Vec<(std::path::PathBuf, String)> = {
            let store = SettingsStore::global(cx);
            let store = store.read(cx);
            let s = &store.settings;
            if !s.bookmarks_bar {
                return None;
            }
            let mut paths = s.tiles(&places);
            paths.extend(s.pinned.iter().cloned());
            if paths.is_empty() {
                return None;
            }
            paths
                .into_iter()
                .map(|path| {
                    let name = place_default_name(s, &places, &path).unwrap_or_else(|| {
                        path.file_name().map_or_else(
                            || path.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        )
                    });
                    (path, name)
                })
                .collect()
        };
        let entries: Vec<(std::path::PathBuf, String, Icon)> = items
            .into_iter()
            .map(|(path, name)| (path, name, Icon::Folder))
            .collect();
        let icons = self.shortcut_icons(&entries, cx);
        // The wheel scrolls the bar sideways once the entries are wider than it.
        let scroll = self.strip.bookmarks_scroll.clone();
        let mut row = div()
            .id("bookmarks-row")
            .debug_selector(|| "bookmarks-row".to_owned())
            .flex()
            .flex_1()
            .items_center()
            .gap(theme::s_4())
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&scroll);
        for (ix, ((path, name, _kind), icon)) in entries.into_iter().zip(icons).enumerate() {
            let target = path.clone();
            let has_icon = icon.is_some();
            row = row.child(
                div()
                    .id(SharedString::from(format!("bookmark-{}", path.display())))
                    .debug_selector(move || format!("bookmark-{ix}"))
                    .a11y_button(name.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_4())
                    .px(theme::s_8())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::wash_strong()))
                    .children(icon.map(|image| {
                        gpui::img(image).size(theme::icon()).flex_none()
                    }))
                    .when(!has_icon, |d| {
                        d.child(
                            gpui::svg()
                                .path(Icon::Folder.path())
                                .size(theme::icon())
                                .flex_none()
                                .text_color(theme::text_muted()),
                        )
                    })
                    .child(
                        div()
                            .text_size(theme::fs_14())
                            .text_color(theme::text())
                            .child(name),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_shortcut(target.clone(), window, cx);
                    })),
            );
        }
        let bar = div()
            .id("bookmarks-bar")
            .debug_selector(|| "bookmarks-bar".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .h(theme::h_ctl())
            .pl(theme::s_8())
            .pr(theme::s_8())
            .border_b_1()
            .border_color(theme::line())
            .child(row);
        Some(bar.into_any_element())
    }
}
