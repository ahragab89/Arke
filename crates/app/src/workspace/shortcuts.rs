//! The shortcuts bar: folders of his own as a strip under the tabs, apart from the favorites.
//!
//! The favorites are the sidebar's, named and ordered by it. This bar is separate: a folder
//! dragged onto it from Explorer or from a list stays here until it is taken off, in the order it
//! was dropped. Each entry shows the folder's own Windows icon, the yellow one Explorer draws.
//! Clicking one opens it in a new tab and leaves the tab he is in alone; the small cross that
//! appears on an entry takes it off; dragging an entry onto another one puts it there. The
//! button at the end opens Export and Import, which move the set to another machine as a plain
//! text file, one folder per line.
//!
//! A bar wider than the window shows what fits and a chevron at its end, which lists the rest by
//! name: the bar never wraps or scrolls, so the panes never move under it.

use super::Workspace;
use super::sidebar::SidebarAction;
use super::DraggedTab;
use crate::assets::Icon;
use crate::settings::SettingsStore;
use crate::theme;
use gpui::{
    AnyElement, App, ClickEvent, Context, DragMoveEvent, ExternalPaths, MouseButton, Point,
    SharedString, Window, div, prelude::*,
};
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::Arc;

/// How many entries the bar itself shows before the chevron takes over.
const BAR_MAX: usize = 12;

/// A shortcut being dragged within the bar, to put it where another one is.
#[derive(Clone)]
pub(crate) struct DraggedShortcut {
    pub(crate) path: PathBuf,
    pub(crate) label: SharedString,
}

impl gpui::Render for DraggedShortcut {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(theme::s_8())
            .py(theme::s_4())
            .rounded(theme::r_8())
            .bg(theme::overlay())
            .shadow(theme::elev_float())
            .text_size(theme::fs_12())
            .text_color(theme::text())
            .child(self.label.clone())
    }
}

/// Where a drag over the bar would land: the entry the blue line stands before, or the entries'
/// count when the thing goes after the last one, and where the cursor was when that was reported
/// (the line shows only while the cursor is still near it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarDrop {
    pub(crate) ix: usize,
    at: Point<gpui::Pixels>,
}

/// How near the cursor has to stay to the last report for the line to keep showing.
const BAR_REACH: f32 = 6.;

/// The blue of the line that shows where a drop on the bar lands. Blue, not the app's accent: the
/// accent is Arke orange, and this line has to read as "it lands here", as the tab strip's does.
const BAR_LINE: u32 = 0x2563eb;

/// The line itself: two pixels wide and the height of the entry it stands beside, hung in the gap
/// on that entry's side so the entries do not move while it shows.
fn bar_line(before: bool) -> AnyElement {
    div()
        .id(if before {
            "shortcut-insertion-line-before"
        } else {
            "shortcut-insertion-line-after"
        })
        .debug_selector(move || {
            if before {
                "shortcut-insertion-line-before".to_owned()
            } else {
                "shortcut-insertion-line-after".to_owned()
            }
        })
        .absolute()
        .top(gpui::px(0.))
        .bottom(gpui::px(0.))
        .w(gpui::px(2.))
        .when(before, |d| d.left(gpui::px(-3.)))
        .when(!before, |d| d.right(gpui::px(-3.)))
        .rounded(theme::R_FULL)
        .bg(gpui::rgb(BAR_LINE))
        .into_any_element()
}

/// What an import did: how many folders it added and how many were already there.
pub(crate) struct Imported {
    pub(crate) added: usize,
    pub(crate) already: usize,
}

impl Workspace {
    /// The Windows icon of each shortcut, as far as it has loaded: the same shell icon the sidebar
    /// draws for a favorite, asked of the media cache each frame the bar draws.
    pub(super) fn shortcut_icons(
        &self,
        entries: &[(PathBuf, String, Icon)],
        cx: &mut Context<Self>,
    ) -> Vec<Option<Arc<gpui::RenderImage>>> {
        use crate::media::MediaKey;
        let media = self.active_view().read(cx).media.clone();
        let px = crate::media::icon_source_px(f32::from(theme::icon()), 2.);
        let keys: Vec<Option<MediaKey>> = media.update(cx, |m, _| {
            entries
                .iter()
                .map(|(path, ..)| {
                    (path.parent().is_some() && m.media_allowed(path))
                        .then(|| MediaKey::favorite_icon(path.clone(), px))
                })
                .collect()
        });
        let workspace = cx.entity_id();
        let wanted: Vec<MediaKey> = keys.iter().flatten().cloned().collect();
        media.update(cx, |m, cx| m.want(workspace, wanted, cx));
        let store = media.read(cx);
        keys.iter()
            .map(|key| key.as_ref().and_then(|key| store.get(key)))
            .collect()
    }

    /// The strip under the tabs: nothing when Settings › Appearance turns it off. Empty, it still
    /// shows, so there is somewhere to drop the first folder.
    pub(super) fn render_shortcuts_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shortcuts = {
            let store = SettingsStore::global(cx);
            let store = store.read(cx);
            if !store.settings.shortcuts_bar {
                return None;
            }
            store.settings.shortcut_folders.clone()
        };
        // Where a drag over the bar would land, while one is over it: the line is drawn before that
        // entry, or after the last one when it would go at the end. It goes away when the cursor
        // leaves the bar, so a drag passing over it does not leave a line behind.
        let drop = self.shortcut_drop.filter(|drop| {
            let at = window.mouse_position();
            cx.has_active_drag()
                && (drop.at.x - at.x).abs() <= gpui::px(BAR_REACH)
                && (drop.at.y - at.y).abs() <= gpui::px(BAR_REACH)
        });
        let entries: Vec<(PathBuf, String, Icon)> = shortcuts
            .iter()
            .map(|path| (path.clone(), shortcut_name(path), Icon::Folder))
            .collect();
        let icons = self.shortcut_icons(&entries, cx);
        let mut bar = div()
            .id("shortcuts-bar")
            .debug_selector(|| "shortcuts-bar".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_4())
            .h(theme::h_ctl())
            .pl(theme::s_8())
            .pr(theme::s_8())
            .border_b_1()
            .border_color(theme::line())
            // A folder dropped from Explorer, or from a list, becomes a shortcut here, where the
            // line showed it would land.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.add_shortcuts_at(paths.paths().to_vec(), window, cx);
            }))
            .on_drop(cx.listener(
                |this, dragged: &crate::explorer::DraggedFiles, window, cx| {
                    let paths = crate::explorer::FileDrag::files(dragged, cx)
                        .map(|drag| drag.paths.to_vec())
                        .unwrap_or_default();
                    this.add_shortcuts_at(paths, window, cx);
                },
            ))
            // A tab dragged by itself: its folder becomes a shortcut, the tab itself stays where it
            // was. A page tab has no folder and is not taken.
            .on_drop(cx.listener(|this, _: &DraggedTab, window, cx| {
                cx.stop_propagation();
                this.drop_tab_on_shortcuts(window, cx);
            }))
            // An entry of the bar itself, moved to where the line stands.
            .on_drop(cx.listener(|this, dragged: &DraggedShortcut, _, cx| {
                cx.stop_propagation();
                let at = this.shortcut_landing(cx);
                this.move_shortcut(&dragged.path, at, cx);
            }));
        if shortcuts.is_empty() {
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_4())
                    .when(drop.is_some(), |d| d.child(bar_line(false)))
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(t!("shortcuts.empty").into_owned()),
            );
        }
        let shown = shortcuts.len().min(BAR_MAX);
        for (ix, path) in shortcuts.iter().take(shown).enumerate() {
            let name = shortcut_name(path);
            let target = path.clone();
            let dragged = DraggedShortcut {
                path: path.clone(),
                label: name.clone().into(),
            };
            let group = SharedString::from(format!("shortcut-{ix}"));
            let icon = icons.get(ix).and_then(Option::as_ref).cloned();
            let has_icon = icon.is_some();
            let remove = path.clone();
            // The line stands in the gap on the side the thing will land on, on the entry's own
            // edge so nothing shifts.
            let line_before = drop.is_some_and(|drop| drop.ix == ix);
            let line_after = ix + 1 == shown && drop.is_some_and(|drop| drop.ix >= shown);
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("shortcut-{}", path.display())))
                    .debug_selector(move || format!("shortcut-{ix}"))
                    .group(group.clone())
                    .flex()
                    .items_center()
                    .gap(theme::s_4())
                    .px(theme::s_8())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::wash_strong()))
                    .when(line_before, |d| d.child(bar_line(true)))
                    .when(line_after, |d| d.child(bar_line(false)))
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
                    // The cross that takes it off, on the entry it belongs to.
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "shortcut-remove-{}",
                                path.display()
                            )))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(theme::icon())
                            .rounded(theme::r_8())
                            .opacity(0.)
                            .group_hover(group, |d| d.opacity(1.))
                            .hover(|d| d.bg(theme::wash_strong()))
                            .child(
                                gpui::svg()
                                    .path(Icon::Close.path())
                                    .size(theme::icon())
                                    .text_color(theme::text_muted()),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.remove_shortcut(&remove, cx);
                            })),
                    )
                    // A plain click always opens a tab of its own: the one he is in stays put.
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_shortcut(target.clone(), window, cx);
                    }))
                    .on_drag(dragged, |dragged, _grab, _, cx| cx.new(|_| dragged.clone()))
                    // A drag over the entry reports the side of it the line stands on.
                    .on_drag_move(cx.listener(
                        move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                            let ok = this.dragged_tab_folder(cx).is_some();
                            this.shortcut_hover(ix, ok, e, cx);
                        },
                    ))
                    .on_drag_move(cx.listener(
                        move |this, e: &DragMoveEvent<DraggedShortcut>, _, cx| {
                            this.shortcut_hover(ix, true, e, cx);
                        },
                    ))
                    .on_drag_move(cx.listener(
                        move |this, e: &DragMoveEvent<crate::explorer::DraggedFiles>, _, cx| {
                            this.shortcut_hover(ix, true, e, cx);
                        },
                    ))
                    .on_drag_move(cx.listener(
                        move |this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                            this.shortcut_hover(ix, true, e, cx);
                        },
                    )),
            );
        }
        // The empty stretch of the bar takes a drop too, and puts the thing at the end of the
        // items, as he asked: anywhere on the bar works. It goes after the bar's own button, so
        // the button keeps its place beside the items.
        let end = shortcuts.len();
        let tail = div()
            .id("shortcuts-tail")
            .debug_selector(|| "shortcuts-tail".to_owned())
            .flex_1()
            .h_full()
            .min_w(theme::s_8())
            .on_drag_move(cx.listener(
                move |this, e: &DragMoveEvent<DraggedTab>, _, cx| {
                    let ok = this.dragged_tab_folder(cx).is_some();
                    this.shortcut_hover(end, ok, e, cx);
                },
            ))
            .on_drag_move(cx.listener(
                move |this, e: &DragMoveEvent<DraggedShortcut>, _, cx| {
                    this.shortcut_hover(end, true, e, cx);
                },
            ))
            .on_drag_move(cx.listener(
                move |this, e: &DragMoveEvent<crate::explorer::DraggedFiles>, _, cx| {
                    this.shortcut_hover(end, true, e, cx);
                },
            ))
            .on_drag_move(cx.listener(
                move |this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                    this.shortcut_hover(end, true, e, cx);
                },
            ));
        if shortcuts.len() > shown {
            let rest: Vec<(SharedString, SidebarAction)> = shortcuts
                .iter()
                .skip(shown)
                .map(|path| {
                    (
                        shortcut_name(path).into(),
                        SidebarAction::OpenShortcut(path.clone()),
                    )
                })
                .collect();
            bar = bar.child(
                div()
                    .id("shortcuts-more")
                    .debug_selector(|| "shortcuts-more".to_owned())
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(theme::icon())
                    .rounded(theme::r_8())
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::wash_strong()))
                    .child(
                        gpui::svg()
                            .path(Icon::ChevronDown.path())
                            .size(theme::icon())
                            .text_color(theme::text_muted()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let at = Point {
                                x: e.position.x,
                                y: e.position.y,
                            };
                            this.open_sidebar_menu(at, rest.clone(), cx);
                        }),
                    ),
            );
        }
        bar = bar
            .child(self.render_shortcuts_menu_button(cx))
            .child(tail);
        Some(bar.into_any_element())
    }

    /// The button at the bar's end: Export, Import and turning the bar off.
    fn render_shortcuts_menu_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows: Vec<(SharedString, SidebarAction)> = vec![
            (
                t!("shortcuts.export").to_string().into(),
                SidebarAction::ExportShortcuts,
            ),
            (
                t!("shortcuts.import").to_string().into(),
                SidebarAction::ImportShortcuts,
            ),
            (
                t!("shortcuts.hide").to_string().into(),
                SidebarAction::HideShortcutsBar,
            ),
        ];
        div()
            .id("shortcuts-menu")
            .debug_selector(|| "shortcuts-menu".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(theme::icon())
            .rounded(theme::r_8())
            .cursor_pointer()
            .hover(|d| d.bg(theme::wash_strong()))
            .child(
                gpui::svg()
                    .path(Icon::More.path())
                    .size(theme::icon())
                    .text_color(theme::text_muted()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    let at = Point {
                        x: e.position.x,
                        y: e.position.y,
                    };
                    this.open_sidebar_menu(at, rows.clone(), cx);
                }),
            )
            .into_any_element()
    }

    /// Turns the bar on or off, as the Settings switch does.
    pub(crate) fn set_shortcuts_bar(on: bool, cx: &mut Context<Self>) {
        SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(|settings| settings.shortcuts_bar = on, cx);
        });
    }

    /// Opens a shortcut's folder in a tab of its own, always in front, leaving the current tab as
    /// it was.
    pub(crate) fn open_shortcut(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.tabs.len();
        self.open_folder_tab(path, at, true, window, cx);
    }

    /// Says something in a one-row menu, so an export or import reports where it went.
    pub(crate) fn note_shortcuts(&mut self, text: String, cx: &mut Context<Self>) {
        let at = Point {
            x: gpui::px(240.),
            y: gpui::px(140.),
        };
        self.open_sidebar_menu(at, vec![(text.into(), SidebarAction::Report)], cx);
    }

    /// The index a drag over the bar would land at: the line's place, or the end when nothing was
    /// reported (a drop in a gap of the bar itself).
    fn shortcut_landing(&self, cx: &App) -> usize {
        self.shortcut_drop
            .filter(|_| cx.has_active_drag())
            .map_or(usize::MAX, |drop| drop.ix)
    }

    /// A drag reports the entry it is over: the line stands on the side the cursor is on, so
    /// letting go puts the thing before or after that entry. `ok` is false for a drag that cannot
    /// land here at all, such as a page tab, and then no line shows.
    fn shortcut_hover<T: 'static>(
        &mut self,
        ix: usize,
        ok: bool,
        e: &DragMoveEvent<T>,
        cx: &mut Context<Self>,
    ) {
        let (pos, b) = (e.event.position, e.bounds);
        if !b.contains(&pos) {
            return;
        }
        let (start, len, at): (f32, f32, f32) = (b.left().into(), b.size.width.into(), pos.x.into());
        let next = (ok && len > 0.).then(|| BarDrop {
            ix: if (at - start) / len < 0.5 { ix } else { ix + 1 },
            at: pos,
        });
        if self.shortcut_drop != next {
            self.shortcut_drop = next;
            cx.notify();
        }
    }

    /// Puts what a drag carried on the bar where the line stood, and ends the drag.
    pub(crate) fn add_shortcuts_at(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.shortcut_landing(cx);
        self.insert_shortcuts(paths, at, window, cx);
    }

    /// Adds folders to the bar at `at`, keeping the order they came in.
    pub(crate) fn insert_shortcuts(
        &mut self,
        paths: Vec<PathBuf>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            self.shortcut_drop = None;
            return;
        }
        SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(
                |settings| {
                    let mut at = at.min(settings.shortcut_folders.len());
                    for path in paths {
                        if path.is_dir() && !settings.shortcut_folders.contains(&path) {
                            settings.shortcut_folders.insert(at, path);
                            at += 1;
                        }
                    }
                },
                cx,
            );
        });
        self.shortcut_drop = None;
        window.refresh();
        cx.notify();
    }

    /// A tab let go on the bar: its folder becomes a shortcut. A page tab has none, so it stays
    /// where it was.
    pub(crate) fn drop_tab_on_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.shortcut_landing(cx);
        let folder = self.dragged_tab_folder(cx);
        self.tab_drag.tab = None;
        super::pindrop::clear(cx);
        let Some(folder) = folder else {
            self.shortcut_drop = None;
            cx.notify();
            return;
        };
        self.insert_shortcuts(vec![folder], at, window, cx);
    }

    /// Moves an entry of the bar to `to`, where the line stood, as dragging one along the bar does.
    pub(crate) fn move_shortcut(&mut self, from: &std::path::Path, to: usize, cx: &mut Context<Self>) {
        SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(
                |settings| {
                    let Some(at) = settings.shortcut_folders.iter().position(|p| p == from) else {
                        return;
                    };
                    let path = settings.shortcut_folders.remove(at);
                    // The landing index counts the entries as they stood before the take-out.
                    let to = if at < to { to - 1 } else { to };
                    let to = to.min(settings.shortcut_folders.len());
                    settings.shortcut_folders.insert(to, path);
                },
                cx,
            );
        });
        self.shortcut_drop = None;
        cx.notify();
    }

    /// Adds folders to the bar, in the order they came: what a drop on it does. Folders already
    /// there stay where they are; anything that is not a folder is left out.
    pub(crate) fn add_shortcuts(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(
                |settings| {
                    for path in paths {
                        if path.is_dir() && !settings.shortcut_folders.contains(&path) {
                            settings.shortcut_folders.push(path);
                        }
                    }
                },
                cx,
            );
        });
        window.refresh();
        cx.notify();
    }

    /// Takes one off the bar.
    pub(crate) fn remove_shortcut(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        SettingsStore::global(cx).update(cx, |store, cx| {
            store.update(
                |settings| settings.shortcut_folders.retain(|p| p != path),
                cx,
            );
        });
        cx.notify();
    }

    /// Writes the bar's folders to a plain text file in Downloads, one folder per line, and says
    /// where it went.
    pub(crate) fn export_shortcuts(&mut self, cx: &mut Context<Self>) {
        let shortcuts = SettingsStore::global(cx)
            .read(cx)
            .settings
            .shortcut_folders
            .clone();
        let (places, _shell) = {
            let explorer = self.active_view().read(cx);
            (
                Arc::clone(&explorer.places),
                Arc::clone(&explorer.services.shell),
            )
        };
        let folder = places
            .iter()
            .find(|p| {
                matches!(
                    p.kind,
                    crate::shell::PlaceKind::Folder(crate::shell::KnownFolder::Downloads)
                )
            })
            .or_else(|| {
                places.iter().find(|p| {
                    matches!(
                        p.kind,
                        crate::shell::PlaceKind::Folder(crate::shell::KnownFolder::Profile)
                    )
                })
            })
            .map(|p| p.path.clone());
        let Some(folder) = folder else {
            self.note_shortcuts(t!("shortcuts.no_folder").into_owned(), cx);
            return;
        };
        let (tx, rx) = flume::bounded::<Result<PathBuf, String>>(1);
        crate::explorer::spawn_thread("shortcuts-export", move || {
            let body = shortcuts_file(&shortcuts);
            let name =
                arke_core::path::unique_file_name("shortcuts", "txt", |n| folder.join(n).exists());
            let path = folder.join(name);
            let result = std::fs::write(&path, body)
                .map(|()| path)
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let note = match result {
                    Ok(path) => {
                        let name = path.file_name().map_or_else(
                            || path.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        t!("shortcuts.exported", name = name).into_owned()
                    }
                    Err(e) => t!("shortcuts.export_failed", error = e).into_owned(),
                };
                this.note_shortcuts(note, cx);
            });
        })
        .detach();
    }

    /// Adds the folders of a shortcuts file to the bar, skipping the ones already there, and says
    /// how many of each.
    pub(crate) fn import_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (places, shell) = {
            let explorer = self.active_view().read(cx);
            (
                Arc::clone(&explorer.places),
                Arc::clone(&explorer.services.shell),
            )
        };
        let folder = places
            .iter()
            .find(|p| {
                matches!(
                    p.kind,
                    crate::shell::PlaceKind::Folder(crate::shell::KnownFolder::Downloads)
                )
            })
            .map(|p| p.path.clone());
        let request = crate::shell::PickRequest {
            title: t!("shortcuts.import_title").into_owned(),
            filter_name: t!("shortcuts.import_filter").into_owned(),
            patterns: "*.txt".to_owned(),
            folder,
        };
        let owner = crate::explorer::Explorer::owner_from(window);
        let (tx, rx) = flume::bounded::<Result<Vec<PathBuf>, String>>(1);
        crate::explorer::spawn_thread("shortcuts-import", move || {
            let picked = shell.pick_file(&request, owner);
            let result = match picked {
                Ok(Some(path)) => std::fs::read_to_string(&path)
                    .map(|body| parse_shortcuts(&body))
                    .map_err(|e| e.to_string()),
                Ok(None) => Ok(Vec::new()),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(paths) if paths.is_empty() => {}
                Ok(paths) => {
                    let mut imported = Imported {
                        added: 0,
                        already: 0,
                    };
                    SettingsStore::global(cx).update(cx, |store, cx| {
                        store.update(
                            |settings| {
                                imported = merge_shortcuts(&mut settings.shortcut_folders, &paths);
                            },
                            cx,
                        );
                    });
                    let note = t!(
                        "shortcuts.imported",
                        added = imported.added,
                        already = imported.already
                    )
                    .into_owned();
                    this.note_shortcuts(note, cx);
                    cx.notify();
                }
                Err(e) => {
                    let note = t!("shortcuts.import_failed", error = e).into_owned();
                    this.note_shortcuts(note, cx);
                }
            });
        })
        .detach();
    }
}

/// The text a shortcuts export holds: a comment line, then one folder per line.
fn shortcuts_file(shortcuts: &[PathBuf]) -> String {
    let mut body = String::from("# Arke shortcuts: one folder per line.\n");
    for path in shortcuts {
        body.push_str(&path.display().to_string());
        body.push('\n');
    }
    body
}

/// The folders a shortcuts file names: blank lines and `#` comments are left out.
fn parse_shortcuts(body: &str) -> Vec<PathBuf> {
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(PathBuf::from)
        .collect()
}

/// Adds `paths` to `shortcuts` after the ones already there, leaving out repeats: how many were
/// added and how many the bar already had.
fn merge_shortcuts(shortcuts: &mut Vec<PathBuf>, paths: &[PathBuf]) -> Imported {
    let mut imported = Imported {
        added: 0,
        already: 0,
    };
    for path in paths {
        if shortcuts.contains(path) {
            imported.already += 1;
        } else {
            shortcuts.push(path.clone());
            imported.added += 1;
        }
    }
    imported
}

/// What the bar calls a folder: its name, or its whole path when it has none.
fn shortcut_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_then_import_round_trips() {
        let shortcuts = vec![PathBuf::from(r"C:\one"), PathBuf::from(r"D:\two")];
        let body = shortcuts_file(&shortcuts);
        assert_eq!(parse_shortcuts(&body), shortcuts);
    }

    #[test]
    fn import_keeps_what_is_already_there_once() {
        let mut shortcuts = vec![PathBuf::from(r"C:\one")];
        let imported = merge_shortcuts(
            &mut shortcuts,
            &[PathBuf::from(r"C:\one"), PathBuf::from(r"D:\two")],
        );
        assert_eq!(imported.added, 1);
        assert_eq!(imported.already, 1);
        assert_eq!(
            shortcuts,
            vec![PathBuf::from(r"C:\one"), PathBuf::from(r"D:\two")]
        );
    }
}
