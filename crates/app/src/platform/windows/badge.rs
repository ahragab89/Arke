//! The green dot on this copy's taskbar button.
//!
//! Two Arkes can be open at once (this one beside the upstream one), and the icons are the same
//! shape, so the dot is what tells them apart. It sits in the corner of the icon and pulses while
//! this window is not the one being used: about a second on, a second off. Once the window is
//! focused it stays on, still, until the window loses the focus again.
//!
//! The dot is drawn here rather than carried as a picture: it has to be an `HICON` for the
//! taskbar's overlay slot, and one drawn from a circle is sharp at every scale the taskbar picks.

use std::sync::Once;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS, DeleteObject,
    HGDIOBJ,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetForegroundWindow, ICONINFO,
};

/// The dot's green, and the darker ring that keeps it readable on a light taskbar.
const GREEN: (u8, u8, u8) = (34, 197, 94);
const RING: (u8, u8, u8) = (12, 74, 40);
/// How long it stays on, and off, while the window is not the one in use.
const PULSE: std::time::Duration = std::time::Duration::from_millis(900);

static STARTED: Once = Once::new();

/// Starts the dot on `hwnd`, once for the process: the first window is the one the taskbar shows.
pub(crate) fn start(hwnd: HWND) {
    STARTED.call_once(move || {
        crate::platform::spawn_thread("taskbar-badge", move || run(hwnd));
    });
}

fn run(hwnd: HWND) {
    // SAFETY: the thread is this process's own; COM is uninitialised here and released on return.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if com.is_err() {
        log::info!("badge: no COM on this thread: {com:?}");
        return;
    }
    // SAFETY: a plain in-process shell object; the pointer is released with the thread.
    let taskbar: windows::core::Result<ITaskbarList3> = unsafe {
        CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
    };
    let taskbar = match taskbar {
        Ok(taskbar) => taskbar,
        Err(error) => {
            log::info!("badge: no taskbar to put a dot on: {error}");
            // SAFETY: pairs with the CoInitializeEx above.
            unsafe { CoUninitialize() };
            return;
        }
    };
    // SAFETY: the call only initialises the object.
    if let Err(error) = unsafe { taskbar.HrInit() } {
        log::info!("badge: the taskbar refused to start: {error}");
        unsafe { CoUninitialize() };
        return;
    }
    let dot = make_icon(16);
    let mut on = true;
    // SAFETY: the dot is an icon this thread made, and the window belongs to this process.
    let shown = |taskbar: &ITaskbarList3, icon: Option<windows::Win32::UI::WindowsAndMessaging::HICON>| {
        let text: Vec<u16> = "Arke\0".encode_utf16().collect();
        // SAFETY: the window outlives the call; the icon is owned by this thread.
        unsafe { taskbar.SetOverlayIcon(hwnd, icon, windows::core::PCWSTR(text.as_ptr())) };
    };
    loop {
        // SAFETY: no arguments; returns the window the user is working in, if any.
        let focused = unsafe { GetForegroundWindow() } == hwnd;
        if focused {
            if !on {
                shown(&taskbar, dot);
                on = true;
            }
        } else {
            on = !on;
            shown(&taskbar, if on { dot } else { None });
        }
        std::thread::sleep(PULSE);
    }
}

/// A dot of `size` pixels, as the taskbar's overlay wants it: a colour bitmap with its alpha, and
/// a mask of zeros (the alpha decides what shows).
fn make_icon(size: i32) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 / 2.;
    let radius = size as f32 * 0.42;
    let ring = radius + (size as f32 * 0.08).max(0.5);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let d = (dx * dx + dy * dy).sqrt();
            let at = ((y * size + x) * 4) as usize;
            let (r, g, b, a) = if d <= radius {
                (GREEN.0, GREEN.1, GREEN.2, 255)
            } else if d <= ring {
                (RING.0, RING.1, RING.2, 255)
            } else {
                (0, 0, 0, 0)
            };
            pixels[at] = b;
            pixels[at + 1] = g;
            pixels[at + 2] = r;
            pixels[at + 3] = a;
        }
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            // A top-down DIB: the rows are written from the top, as the loop above does.
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    // SAFETY: a 32-bit DIB with no palette; the bits pointer is written by the call.
    let colour = match unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) } {
        Ok(bitmap) => bitmap,
        Err(error) => {
            log::info!("badge: no bitmap for the dot: {error}");
            return None;
        }
    };
    // SAFETY: the call just made a bitmap of this size with its own buffer.
    unsafe {
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
    }
    // SAFETY: a 1-bit mask of the same size, all zeros: the colour bitmap's alpha decides.
    let mask = unsafe { CreateBitmap(size, size, 1, 1, None) };
    let icon_info = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: colour,
    };
    // SAFETY: both bitmaps are ours and outlive the call.
    let icon = unsafe { CreateIconIndirect(&icon_info) }.ok();
    // SAFETY: the icon copied what it needs; the bitmaps are not needed any more.
    unsafe {
        let _ = DeleteObject(HGDIOBJ(mask.0));
        let _ = DeleteObject(HGDIOBJ(colour.0));
    }
    if icon.is_none() {
        log::info!("badge: the icon could not be made");
    }
    icon
}

/// Drops the dot: the window is going.
#[expect(dead_code, reason = "kept beside the dot it removes")]
pub(crate) fn clear(hwnd: HWND) {
    // SAFETY: best effort on a window that may already be gone.
    unsafe {
        if let Ok(taskbar) = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
        {
            let _ = taskbar.SetOverlayIcon(hwnd, None, windows::core::PCWSTR::null());
        }
    }
}

/// Keeps the icon handle alive for the life of the process: the taskbar keeps using it.
#[expect(dead_code, reason = "documents what the overlay holds on to")]
fn keep(_icon: windows::Win32::UI::WindowsAndMessaging::HICON) {
    let _ = DestroyIcon;
}
