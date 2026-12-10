//! Sort flyout, opened from the Sort button beside the view switcher (#179). Three sections, like
//! the sort menu people know from other file managers: the columns the list can be sorted by (the
//! current one checked, a `+` on the others adding that column as the next key), Ascending and
//! Descending, "Then by" with the further keys those `+` added, and where folders go. Icons and
//! Columns have no column headers, so this is how they are sorted; in Details it is the same as the
//! headers (Shift+click adds a further key there too). The background menu's "Sort by" submenu
//! offers the same choices (`explorer/menu/build.rs`).
//!
//! A choice goes through [`Explorer::set_sort`], as a header click does: the list resorts and the
//! sort is remembered for the folder. The flyout stays open, so a column and a direction can be
//! picked in a row; clicking outside or Esc closes it. It is only built while open. From the
//! keyboard it works as `explorer/toolbar.rs` says (#322).

use std::borrow::Cow;

use arke_core::{SortColumn, SortSpec};
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, MouseButton, MouseDownEvent, Window, anchored,
    deferred, div, point, prelude::*, px, svg,
};
use rust_i18n::t;

use super::Explorer;
use super::toolbar::{Choice, Mark, ToolbarStop as _, change};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::settings::FolderOrder;
use crate::theme;
use crate::workspace::TooltipBelowExt as _;

fn panel_w() -> gpui::Pixels {
    crate::theme::scaled_px(250.)
}

/// The columns offered, in the order of the sort menu: the four people sort by most, then the
/// columns of their own. Link target has nothing to sort by (see `Col::sort_column`).
pub(super) const SORT_COLUMNS: [SortColumn; 8] = [
    SortColumn::Name,
    SortColumn::Modified,
    SortColumn::Created,
    SortColumn::Type,
    SortColumn::Size,
    SortColumn::Extension,
    SortColumn::Attributes,
    SortColumn::Dimensions,
];

/// Where folders go, in the order the flyout and the menu list them.
pub(super) const FOLDER_ORDERS: [FolderOrder; 4] = [
    FolderOrder::First,
    FolderOrder::AlwaysFirst,
    FolderOrder::FilesFirst,
    FolderOrder::Mixed,
];

/// The column's name, as its Details header shows it.
pub(super) fn column_label(column: SortColumn) -> Cow<'static, str> {
    match column {
        SortColumn::Name => t!("col.name"),
        SortColumn::Modified => t!("col.modified"),
        SortColumn::Type => t!("col.type"),
        SortColumn::Size => t!("col.size"),
        SortColumn::Created => t!("col.created"),
        SortColumn::Extension => t!("col.extension"),
        SortColumn::Attributes => t!("col.attributes"),
        SortColumn::Dimensions => t!("col.dimensions"),
    }
}

/// Where folders go, as the sort menu words it: File Explorer's "before files", folders always on
/// top, files first, or the two mixed.
pub(super) fn folder_order_label(order: FolderOrder) -> Cow<'static, str> {
    match order {
        FolderOrder::First => t!("settings.folders_first"),
        FolderOrder::AlwaysFirst => t!("sort.folders_first"),
        FolderOrder::FilesFirst => t!("sort.files_first"),
        FolderOrder::Mixed => t!("sort.folders_together"),
    }
}

/// Short stable name, for test selectors.
const fn column_key(column: SortColumn) -> &'static str {
    match column {
        SortColumn::Name => "name",
        SortColumn::Modified => "modified",
        SortColumn::Type => "type",
        SortColumn::Size => "size",
        SortColumn::Created => "created",
        SortColumn::Extension => "extension",
        SortColumn::Attributes => "attributes",
        SortColumn::Dimensions => "dimensions",
    }
}

/// The flyout's choices in order, as drawn: the columns (each with its `+` when it is not the
/// primary one), the directions, the further keys, then where folders go.
pub(super) fn sort_choices(sort: &SortSpec) -> Vec<Choice> {
    let mut choices = Vec::new();
    for column in SORT_COLUMNS {
        choices.push(Choice::SortBy(column));
        if column != sort.column {
            choices.push(Choice::SortThen(column));
        }
    }
    choices.extend([Choice::SortOrder(true), Choice::SortOrder(false)]);
    choices.extend(
        sort.then
            .iter()
            .flatten()
            .map(|key| Choice::SortThenFlip(key.column)),
    );
    choices.extend(FOLDER_ORDERS.map(Choice::SortFolder));
    choices
}

/// The sort flyout's own state: whether it is open and its fade out. Only this module changes
/// it; the toolbar and tests ask whether it is open.
pub(crate) struct SortOptions {
    open: bool,
    /// Just closed and fading out.
    closing: Option<crate::motion::Leaving<()>>,
}

impl SortOptions {
    pub(super) const fn new() -> Self {
        Self {
            open: false,
            closing: None,
        }
    }

    /// The flyout is open.
    pub(crate) const fn is_open(&self) -> bool {
        self.open
    }
}

impl Explorer {
    /// The folder ordering the list on screen is in, as the setting names it.
    pub(super) fn folder_order(&self) -> FolderOrder {
        if self.sort.mixed {
            FolderOrder::Mixed
        } else if self.sort.files_first {
            FolderOrder::FilesFirst
        } else if self.sort.always_first {
            FolderOrder::AlwaysFirst
        } else {
            FolderOrder::First
        }
    }

    /// Opens or closes the flyout from the keyboard or a screen reader: open, it takes the focus
    /// on the column sorted by.
    fn toggle_sort_options_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_sort_options(cx);
        let at = SORT_COLUMNS
            .iter()
            .position(|c| *c == self.sort.column)
            .unwrap_or(0);
        self.flyout_by_key(self.sort_options.open, at, "sort-options", window, cx);
    }

    /// Opens or closes the flyout.
    pub(super) fn toggle_sort_options(&mut self, cx: &mut Context<Self>) {
        if !self.close_sort_options(cx) {
            // One flyout at a time.
            self.close_view_options(cx);
            self.sort_options.open = true;
            self.sort_options.closing = None;
            cx.notify();
        }
    }

    /// Closes the flyout (it fades out); returns whether it was open (Esc).
    pub(super) fn close_sort_options(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.sort_options.open) {
            return false;
        }
        crate::motion::Leaving::start(self, (), |this| &mut this.sort_options.closing, cx);
        cx.notify();
        true
    }

    /// A column picked in the flyout or the background menu: a plain click on its header (it
    /// starts in its own direction, further keys are dropped). The column already sorted by keeps
    /// its direction, which Ascending and Descending set.
    pub(super) fn pick_sort_column(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        if self.sort.column == column {
            return;
        }
        let sort = self.sort.toggled(column);
        self.set_sort(sort, cx);
    }

    /// Ascending or Descending picked: the primary key turns that way; any further keys stay, as
    /// with Shift+click on the primary header.
    pub(super) fn pick_sort_direction(&mut self, ascending: bool, cx: &mut Context<Self>) {
        if self.sort.ascending == ascending {
            return;
        }
        let sort = SortSpec {
            ascending,
            ..self.sort
        };
        self.set_sort(sort, cx);
    }

    /// A column's `+` in the flyout: the column becomes the next further key, or stops being one
    /// when it already is (as Shift+click on its header does).
    pub(super) fn toggle_then_key(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        if self.sort.column == column {
            return;
        }
        let sort = self.sort.then_toggled(column);
        self.set_sort(sort, cx);
    }

    /// A further key's row in the flyout: its direction turns.
    pub(super) fn flip_then_key(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        let sort = self.sort.then_flipped(column);
        if sort == self.sort {
            return;
        }
        self.set_sort(sort, cx);
    }

    /// Where folders go, from the flyout or the menu: the setting (every tab follows) and the
    /// sort of this one.
    pub(super) fn pick_folder_order(&mut self, order: FolderOrder, cx: &mut Context<Self>) {
        change(cx, |s| s.folders = order);
        let sort = order.in_sort(self.sort);
        if sort != self.sort {
            self.set_sort(sort, cx);
        }
    }

    /// The Sort button with the open flyout under it. Beside the sort icon, a small arrow shows
    /// the direction, as in the column headers.
    pub(super) fn render_sort_options(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.sort_options.open;
        // Up for ascending, as the header's arrow.
        let turn = if self.sort.ascending {
            -std::f32::consts::FRAC_PI_2
        } else {
            std::f32::consts::FRAC_PI_2
        };
        let arrow = svg()
            .path(Icon::ChevronRight.path())
            .size(theme::icon_sm())
            .flex_none()
            .text_color(if open {
                theme::text()
            } else {
                theme::text_subtle()
            })
            .with_transformation(gpui::Transformation::rotate(gpui::radians(turn)));
        let button = div()
            .id("sort-options")
            .debug_selector(|| "sort-options".to_owned())
            .a11y_button(t!("view.sort"))
            .a11y_open_close(open, cx.entity().downgrade(), |this, window, cx| {
                this.toggle_sort_options_by_key(window, cx);
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(theme::s_2())
            .h(theme::h_ctl_sm())
            .px(theme::s_6())
            .rounded(theme::r_8())
            .cursor_pointer()
            .when(open, |d| d.bg(theme::wash_strong()))
            .when(!open, |d| d.hover(|s| s.bg(theme::wash())))
            .child(
                svg()
                    .path(Icon::Sort.path())
                    .size(theme::icon())
                    .flex_none()
                    .text_color(if open {
                        theme::text()
                    } else {
                        theme::text_subtle()
                    }),
            )
            .child(arrow)
            // Opens on press, like a menu; the scrim closes it again.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_sort_options(cx);
                    this.flyout_return("sort-options", window, cx);
                }),
            )
            .toolbar_menu("sort-options", {
                let this = cx.entity().downgrade();
                move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.toggle_sort_options_by_key(window, cx));
                }
            })
            .when(!open, |d| d.tooltip_below(t!("view.sort")));
        let mut root = div().relative().flex_none().child(button);
        if open {
            let viewport = window.viewport_size();
            let scrim = deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("sort-options-scrim")
                        .w(viewport.width)
                        .h(viewport.height)
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_sort_options(cx);
                                this.flyout_return("sort-options", window, cx);
                            }),
                        ),
                ),
            )
            .with_priority(1);
            let panel = crate::motion::appear(
                div().child(self.sort_options_panel(window, cx)),
                "sort-options-appear",
                0.,
                -crate::motion::NUDGE,
            );
            root = root.child(scrim).child(Self::view_options_flyout(panel));
        } else if let Some(ghost) = &self.sort_options.closing {
            let panel = crate::motion::leave(
                div().child(self.sort_options_panel(window, cx)),
                ghost.id("sort-options-leave"),
                0.,
                -crate::motion::NUDGE,
            );
            root = root.child(Self::view_options_flyout(panel));
        }
        root.into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the panel's sections, in the order shown"
    )]
    fn sort_options_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sort = self.sort;
        let choices = sort_choices(&sort);
        let mark =
            |choice: Choice| self.flyout_mark(choices.iter().position(|c| *c == choice), window);
        let columns: Vec<AnyElement> = SORT_COLUMNS
            .into_iter()
            .map(|column| {
                let label = column_label(column).into_owned();
                let level = sort.key_of(column).map(|(ix, _)| ix + 1);
                let primary = level == Some(1);
                let (claim, ring) = mark(Choice::SortBy(column));
                // A further key's `+` takes it away again; another column's adds it.
                let further = column != sort.column;
                let (add_claim, add_ring) = mark(Choice::SortThen(column));
                let plus = further.then(|| {
                    key_button(
                        ("sort-then", column as usize).into(),
                        format!("sort-then-{}", column_key(column)),
                        if level.is_some() {
                            t!("sort.then_remove").into_owned()
                        } else {
                            t!("sort.then_add").into_owned()
                        },
                        level.is_some(),
                        (add_claim, add_ring),
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.toggle_then_key(column, cx);
                        }),
                    )
                });
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_2())
                    .child(
                        div()
                            .id(("sort-by", column as usize))
                            .debug_selector(move || format!("sort-by-{}", column_key(column)))
                            .a11y(gpui::Role::RadioButton, label.clone())
                            .aria_toggled(crate::a11y::toggled(primary))
                            .when(
                                claim,
                                gpui::StatefulInteractiveElement::aria_active_descendant,
                            )
                            .when(ring, |d| d.shadow(crate::theme::focus_ring()))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(theme::s_8())
                            .h(theme::h_ctl_md())
                            .px(theme::s_8())
                            .rounded(theme::r_8())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::wash()))
                            .child(level_marker(level))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(primary, |d| d.font_weight(theme::FW_STRONG))
                                    .child(label),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pick_sort_column(column, cx);
                            })),
                    )
                    .children(plus)
                    .into_any_element()
            })
            .collect();
        let directions: Vec<AnyElement> = [true, false]
            .into_iter()
            .map(|ascending| {
                let (key, label) = if ascending {
                    ("ascending", t!("settings.ascending"))
                } else {
                    ("descending", t!("settings.descending"))
                };
                choice_row(
                    ("sort-order", usize::from(ascending)).into(),
                    format!("sort-{key}"),
                    label,
                    (
                        sort.ascending == ascending,
                        mark(Choice::SortOrder(ascending)),
                    ),
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pick_sort_direction(ascending, cx);
                    }),
                )
            })
            .collect();
        // "Then by": the further keys the columns' + added, each with its direction and a way out.
        let further: Vec<AnyElement> = sort
            .keys()
            .skip(1)
            .enumerate()
            .map(|(i, key)| {
                let level = i + 2;
                let label = column_label(key.column).into_owned();
                let (claim, ring) = mark(Choice::SortThenFlip(key.column));
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::s_2())
                    .child(
                        div()
                            .id(("sort-then-row", level))
                            .debug_selector(move || format!("sort-then-row-{level}"))
                            .a11y(
                                gpui::Role::Button,
                                format!("{label}, {}, {}", t!("sort.then_flip"), level),
                            )
                            .when(
                                claim,
                                gpui::StatefulInteractiveElement::aria_active_descendant,
                            )
                            .when(ring, |d| d.shadow(crate::theme::focus_ring()))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(theme::s_8())
                            .h(theme::h_ctl_md())
                            .px(theme::s_8())
                            .rounded(theme::r_8())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::wash()))
                            .child(level_marker(Some(level)))
                            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                            .child(direction_arrow(key.ascending))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.flip_then_key(key.column, cx);
                            })),
                    )
                    .child(key_button(
                        ("sort-then-remove", level).into(),
                        format!("sort-then-remove-{level}"),
                        format!("{}, {}", t!("sort.then_remove"), label),
                        true,
                        (false, false),
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_then_key(key.column, cx);
                        }),
                    ))
                    .into_any_element()
            })
            .collect();
        let then_rows: Vec<AnyElement> = if further.is_empty() {
            vec![
                div()
                    .px(theme::s_8())
                    .py(theme::s_2())
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(t!("sort.then_hint").to_string())
                    .into_any_element(),
            ]
        } else {
            further
        };
        let folders: Vec<AnyElement> = FOLDER_ORDERS
            .into_iter()
            .map(|order| {
                let checked = self.folder_order() == order;
                choice_row(
                    ("sort-folder", order as usize).into(),
                    format!("sort-folder-{}", folder_order_key(order)),
                    folder_order_label(order),
                    (checked, mark(Choice::SortFolder(order))),
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pick_folder_order(order, cx);
                    }),
                )
            })
            .collect();
        div()
            .id("sort-options-panel")
            .a11y(gpui::Role::Dialog, t!("view.sort"))
            .map(|d| self.flyout_keys(self.sort_options.open, d, window, cx))
            .occlude()
            .w(panel_w())
            .p(theme::s_8())
            .flex()
            .flex_col()
            .gap(theme::s_2())
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_3())
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(super::viewopts::section_label(t!("settings.sort_by")))
            .children(columns)
            .child(divider())
            .children(directions)
            .child(divider())
            .child(super::viewopts::section_label(t!("sort.then_by")))
            .children(then_rows)
            .child(divider())
            .child(super::viewopts::section_label(t!("settings.folders")))
            .children(folders)
    }
}

/// Short stable name of a folder ordering, for test selectors.
const fn folder_order_key(order: FolderOrder) -> &'static str {
    match order {
        FolderOrder::First => "before",
        FolderOrder::AlwaysFirst => "folders",
        FolderOrder::FilesFirst => "files",
        FolderOrder::Mixed => "mixed",
    }
}

fn divider() -> impl IntoElement {
    div().my(theme::s_4()).h(px(1.)).bg(theme::line())
}

/// The column's place in the sort: a check for the one it is sorted by, its number for the
/// further keys, and the width of a check when it is not in the sort at all.
fn level_marker(level: Option<usize>) -> AnyElement {
    match level {
        None => div().flex_none().size(theme::icon()).into_any_element(),
        Some(1) => svg()
            .path(Icon::Check.path())
            .flex_none()
            .size(theme::icon())
            .text_color(theme::signal())
            .into_any_element(),
        Some(n) => div()
            .flex_none()
            .size(theme::icon())
            .flex()
            .items_center()
            .justify_center()
            .text_size(theme::fs_11())
            .text_color(theme::signal())
            .child(n.to_string())
            .into_any_element(),
    }
}

/// The direction of a further key: the header's small arrow, up for ascending.
fn direction_arrow(ascending: bool) -> AnyElement {
    svg()
        .path(Icon::ChevronRight.path())
        .size(theme::icon_sm())
        .flex_none()
        .text_color(theme::text_muted())
        .with_transformation(gpui::Transformation::rotate(gpui::radians(if ascending {
            -std::f32::consts::FRAC_PI_2
        } else {
            std::f32::consts::FRAC_PI_2
        })))
        .into_any_element()
}

/// The `+` that adds a column as a further key, the `×` that takes one away.
fn key_button(
    id: ElementId,
    selector: String,
    label: String,
    remove: bool,
    (claim, ring): Mark,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || selector)
        .a11y(gpui::Role::Button, label)
        .when(
            claim,
            gpui::StatefulInteractiveElement::aria_active_descendant,
        )
        .when(ring, |d| d.shadow(crate::theme::focus_ring()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(theme::icon_sm())
        .rounded(theme::r_4())
        .cursor_pointer()
        .text_color(theme::text_subtle())
        .hover(|s| s.bg(theme::wash_strong()).text_color(theme::text()))
        .child(
            svg()
                .path(if remove {
                    Icon::Close.path()
                } else {
                    Icon::Plus.path()
                })
                .flex_none()
                .size(theme::icon_sm()),
        )
        .on_click(on_click)
        .into_any_element()
}

/// One choice in the flyout: a check when it is the current one, then its name; `(claim, ring)`:
/// the keyboard is on it (see `explorer/toolbar.rs`).
fn choice_row(
    id: ElementId,
    selector: String,
    label: Cow<'static, str>,
    (checked, (claim, ring)): (bool, Mark),
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label = label.into_owned();
    div()
        .id(id)
        .debug_selector(move || selector)
        .a11y(gpui::Role::RadioButton, label.clone())
        .aria_toggled(crate::a11y::toggled(checked))
        .when(
            claim,
            gpui::StatefulInteractiveElement::aria_active_descendant,
        )
        .when(ring, |d| d.shadow(crate::theme::focus_ring()))
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_8())
        // A menu row's height and corners: the flyout's choices are rows of a short list.
        .h(theme::h_ctl_md())
        .px(theme::s_8())
        .rounded(theme::r_8())
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash()))
        .child(
            svg()
                .path(Icon::Check.path())
                .flex_none()
                .size(theme::icon())
                .text_color(if checked {
                    theme::signal()
                } else {
                    theme::clear()
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(checked, |d| d.font_weight(theme::FW_STRONG))
                .child(label),
        )
        .on_click(on_click)
        .into_any_element()
}
