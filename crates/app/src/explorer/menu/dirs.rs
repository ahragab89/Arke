//! Arke's own cascading folder menu (QTTabBar's): a folder's subfolders, read when the submenu is
//! opened, and each of those the same, so a folder a few levels down is two hovers away.
//!
//! The read runs on a background thread, as a listing does: the submenu opens at once with
//! "Loading…" and its rows go in when the subfolders are there. Only folders are listed (hidden
//! ones left out), up to [`DIRS_MAX`] a level, in the same case-insensitive natural order as the
//! file list.
//!
//! A level starts with the "Open" row of the folder it belongs to, so a folder picked from a
//! cascade opens in the active pane; the folder the menu was opened on is the menu's own Open row,
//! at the top.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::Context;
use rust_i18n::t;

use super::{DirMenu, MenuCommand, MenuEntry, placeholder, text_row};
use crate::assets::Icon;
use crate::explorer::Explorer;

/// How many subfolders one level lists. Past that the level stops, rather than a menu taller than
/// the screen; the folder itself is one Open away.
const DIRS_MAX: usize = 40;

impl Explorer {
    /// The submenu about to open is one of Arke's own folder cascades: read its folder once, on a
    /// background thread. Returns whether it was one, so the Windows lazy submenus are left alone.
    pub(super) fn fill_dir_submenu(
        &mut self,
        level: usize,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        // Cloned before the menu is borrowed: the read needs it, the borrow lasts past it.
        let fs = Arc::clone(&self.services.fs);
        let Some(menu) = self.context_menu.open.as_mut() else {
            return false;
        };
        let Some(MenuEntry::Submenu { dir: Some(dir), .. }) = menu
            .level_mut(level)
            .and_then(|entries| entries.get_mut(ix))
        else {
            return false;
        };
        if dir.filled {
            return true;
        }
        dir.filled = true;
        let path = dir.path.clone();
        let (tx, rx) = flume::bounded::<Vec<PathBuf>>(1);
        let spawned = std::thread::Builder::new()
            .name("menu-dirs".into())
            .spawn(move || {
                let _ = tx.send(list_folders(fs.as_ref(), &path));
            });
        if spawned.is_err() {
            return true;
        }
        cx.spawn(async move |this, cx| {
            if let Ok(dirs) = rx.recv_async().await {
                let _ = this.update(cx, |this, cx| this.dir_rows_listed(level, ix, dirs, cx));
            }
        })
        .detach();
        true
    }

    /// A folder cascade's subfolders arrived: its rows go in, each folder one more cascade.
    fn dir_rows_listed(
        &mut self,
        level: usize,
        ix: usize,
        dirs: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.context_menu.open.as_mut() else {
            return;
        };
        // A level keeps its "Open" row on top; the placeholder it had goes.
        let mut rows: Vec<MenuEntry> = match menu.level_mut(level).and_then(|e| e.get(ix)) {
            Some(MenuEntry::Submenu { children, .. }) => children
                .iter()
                .take_while(|c| {
                    matches!(c, MenuEntry::Item(i) if matches!(i.command, MenuCommand::CascadeOpen(_)))
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        if dirs.is_empty() {
            rows.push(placeholder(t!("menu.no_subfolders")));
        }
        // The paths the rows open, by index, for `MenuCommand::CascadeOpen`.
        let base = menu.cascade_paths.len();
        for (k, dir) in dirs.iter().enumerate() {
            rows.push(folder_row(dir, base + k));
        }
        menu.cascade_paths.extend(dirs);
        if let Some(MenuEntry::Submenu { children, .. }) = menu
            .level_mut(level)
            .and_then(|entries| entries.get_mut(ix))
        {
            *children = rows;
        }
        cx.notify();
    }
}

/// One subfolder of a cascade: a submenu of its own, whose first row opens it.
fn folder_row(dir: &Path, index: usize) -> MenuEntry {
    let name = dir.file_name().map_or_else(
        || dir.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut open = text_row(
        name.clone().into(),
        None,
        MenuCommand::CascadeOpen(index),
        true,
    );
    open.glyph = Some(Icon::Folder);
    MenuEntry::Submenu {
        label: name.into(),
        access: None,
        enabled: true,
        icon: None,
        glyph: Some(Icon::Folder),
        children: vec![
            MenuEntry::Item(open),
            MenuEntry::Separator,
            placeholder(t!("menu.loading")),
        ],
        shell: false,
        lazy: None,
        key: None,
        pin: None,
        dir: Some(DirMenu {
            path: dir.to_path_buf(),
            filled: false,
        }),
    }
}

/// `dir`'s subfolders, hidden ones left out, in the file list's case-insensitive natural order.
/// Runs on a background thread.
fn list_folders(fs: &dyn arke_core::Fs, dir: &Path) -> Vec<PathBuf> {
    let Ok(iter) = fs.read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = iter
        .filter_map(Result::ok)
        .filter(|e| e.is_dir_like() && !e.is_hidden())
        .map(|e| arke_core::remote::canonical(dir.join(&*e.name)))
        .take(DIRS_MAX)
        .collect();
    dirs.sort_by(|a, b| {
        arke_core::sort::natural_cmp(
            &display_name(a).to_lowercase(),
            &display_name(b).to_lowercase(),
        )
    });
    dirs
}

/// A folder's name for sorting, as the sidebar does it.
fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}
