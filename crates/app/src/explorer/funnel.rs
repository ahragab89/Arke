//! The funnel: the toolbar's filter button, beside Sort. It opens a panel of the folder's own
//! values, so a folder can be narrowed without typing: the extensions it holds (with how many
//! files each has, at most [`MAX_VALUES`] of them), the Size and Date modified presets, and the
//! Contents switch.
//!
//! Every row writes the term the search panel's filters write, through the same
//! [`Explorer::set_facet`] (`arke_core::index_query::set_facet`): `ext:png;jpg` for the checked
//! extensions, `size:>1mb`, `dm:thisweek`, `content:`. The rows read their checks back from the
//! box text, so typing a term in the box checks the row, and the search panel's dropdowns and
//! this panel always agree.
//!
//! Like the Sort flyout, it is only built while open, closes on the scrim or Esc, and works from
//! the keyboard as `explorer/toolbar.rs` says (#322).

use std::borrow::Cow;

use arke_core::EntryKind;
use arke_core::index_query::{self as iq, DatePreset, Facet, FacetState, SizePreset};
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, MouseButton, MouseDownEvent, Window, anchored,
    deferred, div, point, prelude::*, px, svg,
};
use rust_i18n::t;

use super::Explorer;
use super::toolbar::{Choice, Mark, ToolbarStop as _};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::theme;
use crate::workspace::TooltipBelowExt as _;

/// Most extension values the panel lists: a folder with a hundred extensions is narrowed by
/// typing the one term instead of scanning a list.
pub(super) const MAX_VALUES: usize = 24;

/// The extensions the Video row filters on: one click for the kinds a folder of clips holds,
/// rather than ticking them one at a time.
pub(super) const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "avi", "webm", "m4v", "wmv", "flv", "mpg", "mpeg", "3gp", "ogv",
];

fn panel_w() -> gpui::Pixels {
    crate::theme::scaled_px(230.)
}

/// The funnel's own state: whether it is open and its fade out. Only this module changes it; the
/// toolbar and tests ask whether it is open.
pub(crate) struct Funnel {
    open: bool,
    /// Just closed and fading out.
    closing: Option<crate::motion::Leaving<()>>,
}

impl Funnel {
    pub(super) const fn new() -> Self {
        Self {
            open: false,
            closing: None,
        }
    }

    /// The panel is open.
    pub(crate) const fn is_open(&self) -> bool {
        self.open
    }
}

/// The extension of a file name, without its dot; `None` for a name that has none (or only a
/// leading dot, as `.gitignore` has).
fn extension(name: &str) -> Option<&str> {
    let dot = name.rfind('.')?;
    let ext = &name[dot + 1..];
    (dot > 0 && !ext.is_empty()).then_some(ext)
}

impl Explorer {
    /// The folder's extensions, most files first (then by name), at most [`MAX_VALUES`] of them.
    pub(super) fn funnel_exts(&self) -> Vec<(String, usize)> {
        let Some(model) = &self.model else {
            return Vec::new();
        };
        let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for entry in model.entries.iter() {
            if !matches!(entry.kind, EntryKind::File) {
                continue;
            }
            if let Some(ext) = extension(entry.name.as_ref()) {
                *counts.entry(ext.to_ascii_lowercase()).or_default() += 1;
            }
        }
        let mut out: Vec<(String, usize)> = counts.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out.truncate(MAX_VALUES);
        // A type the box filters on that this folder holds none of keeps its row, so a type the
        // reader added by typing it is there to see and to uncheck.
        for ext in self.funnel_chosen() {
            if !out.iter().any(|(name, _)| name.eq_ignore_ascii_case(&ext)) {
                out.push((ext, 0));
            }
        }
        out
    }

    /// The extensions the box text filters on.
    fn funnel_chosen(&self) -> Vec<String> {
        iq::Query::parse(&self.query, crate::platform::sys::clock()).ext
    }

    /// The panel's choices in order, as drawn: the Video row, the extensions, the sizes, the dates,
    /// then Contents.
    pub(super) fn funnel_choices(&self) -> Vec<Choice> {
        let mut out: Vec<Choice> = vec![Choice::FunnelVideo];
        out.extend((0..self.funnel_exts().len()).map(Choice::FunnelExt));
        out.push(Choice::FunnelSize(None));
        out.extend(SizePreset::ALL.map(|p| Choice::FunnelSize(Some(p))));
        out.push(Choice::FunnelDate(None));
        out.extend(DatePreset::ALL.map(|p| Choice::FunnelDate(Some(p))));
        out.push(Choice::FunnelContents);
        out
    }

    /// Opens or closes the panel from the keyboard or a screen reader.
    fn toggle_funnel_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_funnel(cx);
        self.flyout_by_key(self.funnel.open, 0, "funnel", window, cx);
    }

    /// Opens or closes the panel.
    pub(super) fn toggle_funnel(&mut self, cx: &mut Context<Self>) {
        if !self.close_funnel(cx) {
            // One flyout at a time.
            self.close_view_options(cx);
            self.close_sort_options(cx);
            self.funnel.open = true;
            self.funnel.closing = None;
            cx.notify();
        }
    }

    /// Closes the panel (it fades out); returns whether it was open (Esc).
    pub(super) fn close_funnel(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.funnel.open) {
            return false;
        }
        crate::motion::Leaving::start(self, (), |this| &mut this.funnel.closing, cx);
        cx.notify();
        true
    }

    /// One of the panel's terms, written the way the search panel writes it.
    fn set_funnel_term(&mut self, facet: Facet, term: Option<&str>, cx: &mut Context<Self>) {
        let text = iq::set_facet(&self.query, facet, term);
        self.write_query_quiet(text, cx);
    }

    /// An extension row: it joins the box's `ext:` term, or leaves it.
    pub(super) fn toggle_funnel_ext(&mut self, ext: &str, cx: &mut Context<Self>) {
        let mut exts = self.funnel_chosen();
        if let Some(at) = exts.iter().position(|e| e.eq_ignore_ascii_case(ext)) {
            exts.remove(at);
        } else {
            exts.push(ext.to_owned());
        }
        let term = (!exts.is_empty()).then(|| format!("ext:{}", exts.join(";")));
        self.set_funnel_term(Facet::Type, term.as_deref(), cx);
    }

    /// A Video row: every video extension at once, or none of them.
    pub(super) fn toggle_funnel_video(&mut self, cx: &mut Context<Self>) {
        let mut exts = self.funnel_chosen();
        let all = VIDEO_EXTS
            .iter()
            .all(|video| exts.iter().any(|chosen| chosen.eq_ignore_ascii_case(video)));
        if all {
            exts.retain(|chosen| !VIDEO_EXTS.iter().any(|video| video.eq_ignore_ascii_case(chosen)));
        } else {
            for video in VIDEO_EXTS {
                if !exts.iter().any(|chosen| chosen.eq_ignore_ascii_case(video)) {
                    exts.push((*video).to_owned());
                }
            }
        }
        let term = (!exts.is_empty()).then(|| format!("ext:{}", exts.join(";")));
        self.set_funnel_term(Facet::Type, term.as_deref(), cx);
    }

    /// A Size row (`None`: any size).
    pub(super) fn pick_funnel_size(&mut self, preset: Option<SizePreset>, cx: &mut Context<Self>) {
        self.set_funnel_term(Facet::Size, preset.map(SizePreset::term), cx);
    }

    /// A Date modified row (`None`: any date).
    pub(super) fn pick_funnel_date(&mut self, preset: Option<DatePreset>, cx: &mut Context<Self>) {
        self.set_funnel_term(Facet::Date, preset.map(DatePreset::term), cx);
    }

    /// The Contents row: the search panel's content search, on or off.
    pub(super) fn toggle_funnel_contents(&mut self, cx: &mut Context<Self>) {
        let on = !iq::has_content_term(&self.query);
        let text = iq::set_content_search(&self.query, on);
        self.write_query_quiet(text, cx);
    }

    /// The funnel button, with the open panel under it.
    pub(super) fn render_funnel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let open = self.funnel.open;
        let filtered = self.any_filter();
        let button = div()
            .id("funnel")
            .debug_selector(|| "funnel".to_owned())
            .a11y_button(t!("filter.funnel"))
            .a11y_open_close(open, cx.entity().downgrade(), |this, window, cx| {
                this.toggle_funnel_by_key(window, cx);
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(theme::h_ctl_sm())
            .px(theme::s_6())
            .rounded(theme::r_8())
            .cursor_pointer()
            .when(open, |d| d.bg(theme::wash_strong()))
            .when(!open, |d| d.hover(|s| s.bg(theme::wash())))
            .child(
                svg()
                    .path(Icon::Filter.path())
                    .size(theme::icon())
                    .flex_none()
                    .text_color(if open || filtered {
                        theme::text()
                    } else {
                        theme::text_subtle()
                    }),
            )
            // Opens on press, like a menu; the scrim closes it again.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_funnel(cx);
                    this.flyout_return("funnel", window, cx);
                }),
            )
            .toolbar_menu("funnel", {
                let this = cx.entity().downgrade();
                move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.toggle_funnel_by_key(window, cx));
                }
            })
            .when(!open, |d| d.tooltip_below(t!("filter.funnel")));
        let mut root = div().relative().flex_none().child(button);
        if open {
            let viewport = window.viewport_size();
            let scrim = deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("funnel-scrim")
                        .w(viewport.width)
                        .h(viewport.height)
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_funnel(cx);
                                this.flyout_return("funnel", window, cx);
                            }),
                        ),
                ),
            )
            .with_priority(1);
            let panel = crate::motion::appear(
                div().child(self.funnel_panel(window, cx)),
                "funnel-appear",
                0.,
                -crate::motion::NUDGE,
            );
            root = root.child(scrim).child(Self::view_options_flyout(panel));
        } else if let Some(ghost) = &self.funnel.closing {
            let panel = crate::motion::leave(
                div().child(self.funnel_panel(window, cx)),
                ghost.id("funnel-leave"),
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
    fn funnel_panel(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let choices = self.funnel_choices();
        let mark =
            |choice: Choice| self.flyout_mark(choices.iter().position(|c| *c == choice), window);
        let chosen = self.funnel_chosen();
        let exts = self.funnel_exts();
        let ext_rows: Vec<AnyElement> = if exts.is_empty() {
            vec![
                div()
                    .px(theme::s_8())
                    .py(theme::s_2())
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(t!("filter.no_values").to_string())
                    .into_any_element(),
            ]
        } else {
            exts.into_iter()
                .enumerate()
                .map(|(ix, (ext, count))| {
                    let checked = chosen.iter().any(|c| c.eq_ignore_ascii_case(&ext));
                    let selector = format!("funnel-ext-{ext}");
                    let label = format!(".{ext}");
                    let picked = ext.clone();
                    check_row(
                        ("funnel-ext", ix).into(),
                        selector,
                        label.into(),
                        (count > 0).then(|| count.to_string()),
                        checked,
                        mark(Choice::FunnelExt(ix)),
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_funnel_ext(&picked, cx);
                        }),
                    )
                })
                .collect()
        };
        let size_state = iq::size_state(&self.query);
        let mut size_rows: Vec<AnyElement> = vec![check_row(
            ("funnel-size", 0usize).into(),
            "funnel-size-any".to_owned(),
            t!("filter.any_size"),
            None,
            size_state == FacetState::Off,
            mark(Choice::FunnelSize(None)),
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pick_funnel_size(None, cx);
            }),
        )];
        size_rows.extend(SizePreset::ALL.into_iter().enumerate().map(|(ix, preset)| {
            check_row(
                ("funnel-size", ix + 1).into(),
                format!("funnel-size-{}", ix + 1),
                super::filters::size_label(preset),
                None,
                size_state == FacetState::Preset(preset),
                mark(Choice::FunnelSize(Some(preset))),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_funnel_size(Some(preset), cx);
                }),
            )
        }));
        let date_state = iq::date_state(&self.query, crate::platform::sys::clock());
        let mut date_rows: Vec<AnyElement> = vec![check_row(
            ("funnel-date", 0usize).into(),
            "funnel-date-any".to_owned(),
            t!("filter.any_date"),
            None,
            date_state == FacetState::Off,
            mark(Choice::FunnelDate(None)),
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pick_funnel_date(None, cx);
            }),
        )];
        date_rows.extend(DatePreset::ALL.into_iter().enumerate().map(|(ix, preset)| {
            check_row(
                ("funnel-date", ix + 1).into(),
                format!("funnel-date-{}", ix + 1),
                super::filters::date_label(preset),
                None,
                date_state == FacetState::Preset(preset),
                mark(Choice::FunnelDate(Some(preset))),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_funnel_date(Some(preset), cx);
                }),
            )
        }));
        let video_on = VIDEO_EXTS
            .iter()
            .all(|video| chosen.iter().any(|c| c.eq_ignore_ascii_case(video)));
        let video_row = check_row(
            ("funnel-video", 0usize).into(),
            "funnel-video".to_owned(),
            t!("filter.video"),
            None,
            video_on,
            mark(Choice::FunnelVideo),
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_funnel_video(cx);
            }),
        );
        let add_hint = div()
            .px(theme::s_8())
            .py(theme::s_2())
            .text_size(theme::fs_11())
            .text_color(theme::text_subtle())
            .child(t!("filter.add_type_hint").to_string());
        let contents = check_row(
            "funnel-contents".into(),
            "funnel-contents".to_owned(),
            t!("filter.contents"),
            None,
            iq::has_content_term(&self.query),
            mark(Choice::FunnelContents),
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_funnel_contents(cx);
            }),
        );
        div()
            .id("funnel-panel")
            .a11y(gpui::Role::Dialog, t!("filter.funnel"))
            .map(|d| self.flyout_keys(self.funnel.open, d, window, cx))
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
            .child(super::viewopts::section_label(super::filters::facet_name(
                Facet::Type,
            )))
            .child(video_row)
            .children(ext_rows)
            .child(add_hint)
            .child(divider())
            .child(super::viewopts::section_label(super::filters::facet_name(
                Facet::Size,
            )))
            .children(size_rows)
            .child(divider())
            .child(super::viewopts::section_label(super::filters::facet_name(
                Facet::Date,
            )))
            .children(date_rows)
            .child(divider())
            .child(contents)
    }
}

fn divider() -> impl IntoElement {
    div().my(theme::s_4()).h(px(1.)).bg(theme::line())
}

/// One row of the panel: a check when it is on, its name, and how many files it covers.
fn check_row(
    id: ElementId,
    selector: String,
    label: Cow<'static, str>,
    count: Option<String>,
    checked: bool,
    (claim, ring): Mark,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label = label.into_owned();
    div()
        .id(id)
        .debug_selector(move || selector)
        .a11y(gpui::Role::CheckBox, label.clone())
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
        .children(count.map(|count| {
            div()
                .flex_none()
                .text_size(theme::fs_11())
                .text_color(theme::text_subtle())
                .child(count)
        }))
        .on_click(on_click)
        .into_any_element()
}
