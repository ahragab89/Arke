//! What file is under the pointer, asked of the Explorer window itself.
//!
//! We find the shell window whose root matches the window under the pointer,
//! ask its folder view for the items it is showing, and pick the one whose cell
//! holds the pointer. The path comes from that item's parsing name, so nothing
//! here walks the filesystem or guesses from a window title.

use std::path::PathBuf;

use windows::core::{Interface, VARIANT};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, IServiceProvider};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::{
    IFolderView, IShellBrowser, IShellFolder, IShellWindows, SHGDN_FORPARSING, SID_STopLevelBrowser,
    SVGIO_ALLVIEW, ShellWindows, StrRetToBufW,
};
use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;

use crate::win;

/// Why the pointer is not over a file. Every step that says no names itself, so a run that raises
/// no card says which one refused instead of leaving it to be guessed at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    NoWindow,
    NotShell(String),
    NoView,
    NoItems(i32),
    NoCell {
        items: i32,
        spacing: (i32, i32),
        client: (i32, i32),
        nearest: (i32, i32),
        /// The first failure from asking an item where it sits, 0 when they all answered.
        position_error: i32,
    },
    NoName,
    Gone(PathBuf),
}

impl Probe {
    pub fn describe(&self) -> String {
        match self {
            Probe::NoWindow => "no window under the pointer".to_string(),
            Probe::NotShell(class) => {
                format!("the window under the pointer is not a shell window: class {class:?}")
            }
            Probe::NoView => {
                "the shell window list has no view for the window under the pointer".to_string()
            }
            Probe::NoItems(n) => format!("the view under the pointer lists {n} items"),
            Probe::NoCell {
                items,
                spacing,
                client,
                nearest,
                position_error,
            } => {
                let why = if *position_error != 0 {
                    format!("; asking an item where it sits failed with 0x{position_error:08X}")
                } else {
                    String::new()
                };
                format!(
                    "no item cell under the pointer: {items} items, spacing {}x{}, pointer at {},{} in the view, nearest item {},{}{why}",
                    spacing.0, spacing.1, client.0, client.1, nearest.0, nearest.1
                )
            }
            Probe::NoName => "the item under the pointer has no path".to_string(),
            Probe::Gone(path) => {
                format!("the item under the pointer is not on disk: {}", path.display())
            }
        }
    }
}

pub fn probe(p: POINT) -> Result<PathBuf, Probe> {
    unsafe { inner(p) }
}

pub fn path_under_point(p: POINT) -> Option<PathBuf> {
    probe(p).ok()
}

unsafe fn inner(p: POINT) -> Result<PathBuf, Probe> {
    let under = WindowFromPoint(p);
    if under.is_invalid() {
        return Err(Probe::NoWindow);
    }
    let root = win::root_window(under);
    if root.is_invalid() {
        return Err(Probe::NoWindow);
    }
    let class = win::class_name(root);
    if !matches!(
        class.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    ) {
        return Err(Probe::NotShell(class));
    }

    let windows: IShellWindows =
        CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).map_err(|_| Probe::NoView)?;
    let count = windows.Count().map_err(|_| Probe::NoView)?;
    // The most useful refusal seen so far: a view that matched the window and had nothing under
    // the pointer says more than a window with no view at all.
    let mut reason = Probe::NoView;
    for i in 0..count {
        let index = VARIANT::from(i);
        let Ok(dispatch) = windows.Item(&index) else { continue };
        let Ok(provider) = dispatch.cast::<IServiceProvider>() else { continue };
        let Ok(browser) = provider.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) else {
            continue;
        };
        let Ok(view) = browser.QueryActiveShellView() else { continue };
        let Ok(view_hwnd) = view.GetWindow() else { continue };
        if win::root_window(view_hwnd) != root {
            continue;
        }
        let Ok(folder_view) = view.cast::<IFolderView>() else { continue };

        let mut client = p;
        let _ = ScreenToClient(view_hwnd, &mut client);

        let Ok(items) = folder_view.ItemCount(SVGIO_ALLVIEW) else { continue };
        if items <= 0 {
            reason = Probe::NoItems(items);
            continue;
        }
        let mut spacing = folder_view.GetDefaultSpacing().unwrap_or(POINT { x: 96, y: 96 });
        if spacing.x <= 0 {
            spacing.x = 96;
        }
        if spacing.y <= 0 {
            spacing.y = 96;
        }

        // Nearest item whose cell holds the pointer, and the nearest item of all, so a miss can
        // say how far off the pointer was instead of only that it missed.
        let mut best: Option<*mut ITEMIDLIST> = None;
        let mut best_distance = i32::MAX;
        let mut nearest = (i32::MAX, i32::MAX);
        let mut nearest_distance = i32::MAX;
        let mut position_error = 0i32;
        for index in 0..items {
            let Ok(pidl) = folder_view.Item(index) else { continue };
            if pidl.is_null() {
                continue;
            }
            let position = match folder_view.GetItemPosition(pidl) {
                Ok(position) => position,
                Err(error) => {
                    if position_error == 0 {
                        position_error = error.code().0;
                    }
                    CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
                    continue;
                }
            };
            let dx = (client.x - position.x).abs();
            let dy = (client.y - position.y).abs();
            if dx + dy < nearest_distance {
                nearest_distance = dx + dy;
                nearest = (position.x, position.y);
            }
            if dx <= spacing.x && dy <= spacing.y && dx + dy < best_distance {
                best_distance = dx + dy;
                if let Some(old) = best.replace(pidl) {
                    CoTaskMemFree(Some(old as *const core::ffi::c_void));
                }
            } else {
                CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
            }
        }

        let Some(pidl) = best else {
            reason = Probe::NoCell {
                items,
                spacing: (spacing.x, spacing.y),
                client: (client.x, client.y),
                nearest,
                position_error,
            };
            continue;
        };
        let mut result: Option<PathBuf> = None;
        let mut failure = Probe::NoName;
        if let Ok(folder) = folder_view.GetFolder::<IShellFolder>() {
            let mut strret: STRRET = std::mem::zeroed();
            if folder
                .GetDisplayNameOf(pidl, SHGDN_FORPARSING, &mut strret)
                .is_ok()
            {
                let mut buf = [0u16; 1024];
                if StrRetToBufW(&mut strret, Some(pidl), &mut buf).is_ok() {
                    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                    let text = String::from_utf16_lossy(&buf[..len]);
                    if !text.is_empty() {
                        let path = PathBuf::from(text);
                        if path.exists() {
                            result = Some(path);
                        } else {
                            failure = Probe::Gone(path);
                        }
                    }
                }
            }
        }
        CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
        match result {
            Some(path) => return Ok(path),
            None => {
                reason = failure;
                continue;
            }
        }
    }
    Err(reason)
}
