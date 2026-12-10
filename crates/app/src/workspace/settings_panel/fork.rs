//! His own rows, kept from before upstream rebuilt this window: the two bars above the files, the
//! icons' gap, grouping by kind, the preview on select, the PDF's single page and the classic
//! sidebar. Upstream's table drives the window now (`registry.rs`), so each of his switches is a
//! row there and draws through here.

use std::borrow::Cow;

use gpui::{AnyElement, Context};
use rust_i18n::t;

use super::rows::{card, choice, switch};
use super::{Page, SettingsPanel};
use crate::assets::Icon;
use crate::settings::IconGap;

/// The three gaps, as his own page offered them.
pub(super) fn gap_options() -> [(IconGap, Cow<'static, str>); 3] {
    [
        (IconGap::Tight, t!("settings.icon_gap_tight")),
        (IconGap::Normal, t!("settings.icon_gap_normal")),
        (IconGap::Roomy, t!("settings.icon_gap_roomy")),
    ]
}

pub(super) fn bookmarks_bar(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabsTop,
        t!("settings.bookmarks_bar"),
        None,
        switch("fork-bookmarks-bar", p.s.bookmarks_bar, |st| {
            st.bookmarks_bar = !st.bookmarks_bar;
        }),
    )
}

pub(super) fn shortcuts_bar(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Bolt,
        t!("settings.shortcuts_bar"),
        None,
        switch("fork-shortcuts-bar", p.s.shortcuts_bar, |st| {
            st.shortcuts_bar = !st.shortcuts_bar;
        }),
    )
}

pub(super) fn icon_gap(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Density,
        t!("settings.icon_gap"),
        None,
        choice(
            "fork-icon-gap",
            &gap_options(),
            p.s.icon_gap,
            |st, v| st.icon_gap = v,
            p.ui,
        ),
    )
}

pub(super) fn group_by_kind(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::ViewGrid,
        t!("settings.group_by_kind"),
        Some(t!("settings.group_by_kind_desc")),
        switch("fork-group-by-kind", p.s.group_by_kind, |st| {
            st.group_by_kind = !st.group_by_kind;
        }),
    )
}

pub(super) fn preview_on_select(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Preview,
        t!("settings.preview_on_select"),
        Some(t!("settings.preview_on_select_desc")),
        switch("fork-preview-on-select", p.s.preview_on_select, |st| {
            st.preview_on_select = !st.preview_on_select;
        }),
    )
}

pub(super) fn pdf_single_page(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::PageSingle,
        t!("settings.pdf_single_page"),
        Some(t!("settings.pdf_single_page_desc")),
        switch("fork-pdf-single-page", p.s.pdf_single_page, |st| {
            st.pdf_single_page = !st.pdf_single_page;
        }),
    )
}

pub(super) fn folder_previews(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Folder,
        t!("settings.folder_previews"),
        Some(t!("settings.folder_previews_desc")),
        switch("fork-folder-previews", p.s.folder_previews, |st| {
            st.folder_previews = !st.folder_previews;
        }),
    )
}

pub(super) fn hover_previews(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::HoverPreview,
        t!("settings.hover_previews"),
        Some(t!("settings.hover_previews_desc")),
        switch("fork-hover-previews", p.s.hover.on, |st| {
            st.hover.on = !st.hover.on;
        }),
    )
}

pub(super) fn sidebar_classic(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Sidebar,
        t!("settings.sidebar_classic"),
        None,
        switch("fork-sidebar-classic", p.s.sidebar_classic, |st| {
            st.sidebar_classic = !st.sidebar_classic;
        }),
    )
}
