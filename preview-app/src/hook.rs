//! Low-level mouse and keyboard hooks.
//!
//! The mouse hook only records the pointer position (a static), so the UI
//! thread can read the newest point without a queue growing behind it. The
//! keyboard hook swallows the keys the preview uses, and only while the preview
//! is the thing under the pointer.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::OnceLock;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const VK_LEFT: u32 = 0x25;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_PLUS: u32 = 0xBB;
pub const VK_MINUS: u32 = 0xBD;
pub const VK_ZERO: u32 = 0x30;

#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub vk: u32,
    pub ctrl: bool,
}

static PX: AtomicI32 = AtomicI32::new(0);
static PY: AtomicI32 = AtomicI32::new(0);
static HAVE_POINT: AtomicBool = AtomicBool::new(false);
static KEYS_ACTIVE: AtomicBool = AtomicBool::new(false);
static TX: OnceLock<Sender<KeyEvent>> = OnceLock::new();

pub fn last_point() -> Option<(i32, i32)> {
    if HAVE_POINT.load(Ordering::Relaxed) {
        Some((PX.load(Ordering::Relaxed), PY.load(Ordering::Relaxed)))
    } else {
        None
    }
}

/// Whether the arrow keys and Escape belong to the preview right now.
pub fn set_keys_active(on: bool) {
    KEYS_ACTIVE.store(on, Ordering::Relaxed);
}

pub fn start() -> Receiver<KeyEvent> {
    let (tx, rx) = channel();
    let _ = TX.set(tx);
    std::thread::spawn(run);
    rx
}

fn run() {
    unsafe {
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0);
        let kbd = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_proc), None, 0);
        if mouse.is_err() {
            crate::win::log("mouse hook failed");
        }
        if kbd.is_err() {
            crate::win::log("keyboard hook failed");
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            let _ = DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 == WM_MOUSEMOVE as usize {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        PX.store(info.pt.x, Ordering::Relaxed);
        PY.store(info.pt.y, Ordering::Relaxed);
        HAVE_POINT.store(true, Ordering::Relaxed);
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn kbd_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam.0 == WM_KEYDOWN as usize || wparam.0 == WM_SYSKEYDOWN as usize) {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let vk = info.vkCode;
        let ours = matches!(vk, VK_LEFT | VK_RIGHT | VK_ESCAPE | VK_PLUS | VK_MINUS | VK_ZERO);
        if ours && KEYS_ACTIVE.load(Ordering::Relaxed) {
            let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
            if let Some(tx) = TX.get() {
                let _ = tx.send(KeyEvent { vk, ctrl });
            }
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
