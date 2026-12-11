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

pub fn path_under_point(p: POINT) -> Option<PathBuf> {
    unsafe { inner(p) }
}

unsafe fn inner(p: POINT) -> Option<PathBuf> {
    let under = WindowFromPoint(p);
    if under.is_invalid() {
        return None;
    }
    let root = win::root_window(under);
    if root.is_invalid() {
        return None;
    }
    let class = win::class_name(root);
    if !matches!(
        class.as_str(),
        "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
    ) {
        return None;
    }

    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
    let count = windows.Count().ok()?;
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
            continue;
        }
        let mut spacing = folder_view.GetDefaultSpacing().unwrap_or(POINT { x: 96, y: 96 });
        if spacing.x <= 0 {
            spacing.x = 96;
        }
        if spacing.y <= 0 {
            spacing.y = 96;
        }

        // Nearest item whose cell holds the pointer.
        let mut best: Option<*mut ITEMIDLIST> = None;
        let mut best_distance = i32::MAX;
        for index in 0..items {
            let Ok(pidl) = folder_view.Item(index) else { continue };
            if pidl.is_null() {
                continue;
            }
            let Ok(position) = folder_view.GetItemPosition(pidl) else {
                CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
                continue;
            };
            let dx = (client.x - position.x).abs();
            let dy = (client.y - position.y).abs();
            if dx <= spacing.x && dy <= spacing.y && dx + dy < best_distance {
                best_distance = dx + dy;
                if let Some(old) = best.replace(pidl) {
                    CoTaskMemFree(Some(old as *const core::ffi::c_void));
                }
            } else {
                CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
            }
        }

        let Some(pidl) = best else { continue };
        let mut result: Option<PathBuf> = None;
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
                        }
                    }
                }
            }
        }
        CoTaskMemFree(Some(pidl as *const core::ffi::c_void));
        if result.is_some() {
            return result;
        }
    }
    None
}
