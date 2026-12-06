//! The bookmarks bar: the favorites as a strip under the tabs, as a browser has it.
//!
//! It shows the same favorites the sidebar does, so a folder pinned anywhere appears here too.
//! Clicking one goes there in the active pane; Ctrl+click opens it in a tab of its own. Settings ›
//! Appearance turns the bar off.

use super::Workspace;
use super::sidebar::tree::place_default_name;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::settings::SettingsStore;
use crate::theme::{self, UiFont as _};
use gpui::{AnyElement, ClickEvent, Context, div, prelude::*};

/// How many favorites the bar shows. Past that the bar stops rather than pushing the panes down
/// further; the sidebar still lists them all.
const BAR_MAX: usize = 16;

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
                .take(BAR_MAX)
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
        let mut bar = div()
            .id("bookmarks-bar")
            .debug_selector(|| "bookmarks-bar".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_4())
            .h(theme::h_ctl())
            .pl(theme::s_8())
            .pr(theme::s_8())
            .border_b_1()
            .border_color(theme::line());
        for (path, name) in items {
            let target = path.clone();
            let label = name.clone();
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("bookmark-{}", path.display())))
                    .a11y_button(name.clone())
                    .flex()
                    .items_center()
                    .gap(theme::s_4())
                    .px(theme::s_8())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::wash_strong()))
                    .child(
                        gpui::svg()
                            .path(Icon::Folder.path())
                            .size(theme::icon())
                            .text_color(theme::text_muted()),
                    )
                    .child(
                        div()
                            .text_size(theme::fs_14())
                            .text_color(theme::text())
                            .child(label),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        this.open_clicked(target.clone(), e.modifiers(), window, cx);
                    })),
            );
        }
        Some(bar.into_any_element())
    }
}
