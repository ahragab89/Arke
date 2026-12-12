//! Our own road for a pinned PDF: a window of ours that draws the pages with PDFium, beside the
//! one their project already has.
//!
//! The road they ship a pinned document on is Chromium's own viewer (see `engines::pdf_viewer`),
//! and it stays the default: it scrolls, searches, selects and zooms, and none of that is what
//! this file is for. What Chromium's viewer cannot do is read a document the way this user reads
//! one — right to left, two facing pages at a time — because the reading order inside a browser's
//! viewer is the browser's, not the page's. So this window is ours from the bar down: the page
//! order, which page a wheel notch takes you to, and which arrow means forward are all decided
//! here, and nothing of a browser is in the path.
//!
//! What it deliberately does not do yet, so that what it does is legible: no text selection, no
//! search, no zoom, no links, no annotation. A page is a picture of a page. That is the whole of
//! the difference the setting offers the user, and the setting says so.
//!
//! **The bar.** Close, pin (keep this window above the others), refresh (read the file again), the
//! reading direction, one page or two facing pages, and the two steps back and forward, with the
//! pages in view named between them. The bar is always laid out left to right even in a right to
//! left reading: it is chrome, and a bar that mirrors is a bar whose buttons move under the hand.
//!
//! **Reading order.** Right to left is on by default, because that is how this user reads. In two
//! facing pages the earlier page stands on the right and the later one on the left, and a forward
//! step moves the pair leftward through the document: the wheel down, the left arrow and the page
//! down key all take the next pair. In a left to right reading the same three take the next pair
//! the other way round. One page is one page, and the same keys walk it in reading order.
//!
//! **What is drawn.** Each page is fitted into the half of the window it owns, keeping its shape,
//! on a white sheet over a dark desk. The raster is PDFium's, scaled by it to the rectangle it is
//! given, and the whole client area is one bitmap that is painted straight to the window.
//!
//! The dll it binds is `pdfium.dll` beside the program (see the `rhp build` workflow, which puts
//! it there); there is no Rust build of PDFium, and this road is the reason it is shipped.

use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, EndPaint, FillRect, GetStockObject, InvalidateRect, SelectObject,
    SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DEFAULT_GUI_FONT,
    DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, HBITMAP, HDC, HFONT, HGDIOBJ, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetTimer,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CREATESTRUCTW, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA,
    HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_SHOW, WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONUP,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::engines::webview_host::Area;

/// The band at the top of the window that is ours rather than the document's.
const BAR: i32 = 34;
/// The sheet a page is drawn on, and the desk it lies on.
const SHEET: COLORREF = COLORREF(0x00FF_FFFF);
const DESK: COLORREF = COLORREF(0x0020_2020);
const BAR_FACE: COLORREF = COLORREF(0x002B_2B2B);
const BAR_TEXT: COLORREF = COLORREF(0x00E6_E6E6);
const BAR_QUIET: COLORREF = COLORREF(0x0099_9999);
const BUTTON_ON: COLORREF = COLORREF(0x004A_4A4A);

/// One PDFium document's function table, found by name in the dll beside the program.
///
/// Only what this window calls is bound, and each is bound once: a missing export is answered
/// here, before a window exists, rather than at the first page that would have drawn.
struct Pdfium {
    library: HMODULE,
    init: FpdfInitLibrary,
    destroy: FpdfDestroyLibrary,
    load_document: FpdfLoadDocument,
    get_page_count: FpdfGetPageCount,
    load_page: FpdfLoadPage,
    page_width: FpdfPageWidth,
    page_height: FpdfPageHeight,
    render_bitmap: FpdfRenderBitmap,
    bitmap_create_ex: FpdfBitmapCreateEx,
    bitmap_destroy: FpdfBitmapDestroy,
    close_page: FpdfClosePage,
    close_document: FpdfCloseDocument,
}

type FpdfInitLibrary = unsafe extern "C" fn();
type FpdfDestroyLibrary = unsafe extern "C" fn();
type FpdfLoadDocument = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_void;
type FpdfGetPageCount = unsafe extern "C" fn(*mut c_void) -> c_int;
type FpdfLoadPage = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
type FpdfPageWidth = unsafe extern "C" fn(*mut c_void) -> f32;
type FpdfPageHeight = unsafe extern "C" fn(*mut c_void) -> f32;
type FpdfRenderBitmap = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
);
type FpdfBitmapCreateEx =
    unsafe extern "C" fn(c_int, c_int, c_int, *mut c_void, c_int) -> *mut c_void;
type FpdfBitmapDestroy = unsafe extern "C" fn(*mut c_void);
type FpdfClosePage = unsafe extern "C" fn(*mut c_void);
type FpdfCloseDocument = unsafe extern "C" fn(*mut c_void);

/// `FPDFBitmap_BGRA`: the order PDFium writes when asked for four bytes a pixel, which is the
/// order a 32-bit `BI_RGB` bitmap keeps them in, so the raster needs no conversion on the way out.
const BITMAP_BGRA: c_int = 4;
/// `FPDF_ANNOT | FPDF_LCD_TEXT`: a page is drawn with its annotations on and its text as the
/// screen would draw it, which is what the hover card already shows of a page.
const RENDER_FLAGS: c_int = 1 | 2;

impl Pdfium {
    fn load() -> Option<Self> {
        let dll = beside_the_program()?;
        let wide: Vec<u16> = dll
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let library = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }.ok()?;
        unsafe {
            let init = symbol::<FpdfInitLibrary>(library, "FPDF_InitLibrary")?;
            let destroy = symbol::<FpdfDestroyLibrary>(library, "FPDF_DestroyLibrary")?;
            let load_document = symbol::<FpdfLoadDocument>(library, "FPDF_LoadDocument")?;
            let get_page_count = symbol::<FpdfGetPageCount>(library, "FPDF_GetPageCount")?;
            let load_page = symbol::<FpdfLoadPage>(library, "FPDF_LoadPage")?;
            let page_width = symbol::<FpdfPageWidth>(library, "FPDF_GetPageWidthF")?;
            let page_height = symbol::<FpdfPageHeight>(library, "FPDF_GetPageHeightF")?;
            let render_bitmap = symbol::<FpdfRenderBitmap>(library, "FPDF_RenderPageBitmap")?;
            let bitmap_create_ex = symbol::<FpdfBitmapCreateEx>(library, "FPDFBitmap_CreateEx")?;
            let bitmap_destroy = symbol::<FpdfBitmapDestroy>(library, "FPDFBitmap_Destroy")?;
            let close_page = symbol::<FpdfClosePage>(library, "FPDF_ClosePage")?;
            let close_document = symbol::<FpdfCloseDocument>(library, "FPDF_CloseDocument")?;
            init();
            Some(Self {
                library,
                init,
                destroy,
                load_document,
                get_page_count,
                load_page,
                page_width,
                page_height,
                render_bitmap,
                bitmap_create_ex,
                bitmap_destroy,
                close_page,
                close_document,
            })
        }
    }
}

/// One exported function, found by name. `FARPROC` is the loader's own spelling of a function
/// address and it is copied into the shape the caller declared: on this target every one of them
/// is the same call, so what is checked is the name.
unsafe fn symbol<T>(library: HMODULE, name: &str) -> Option<T> {
    let spelling = CString::new(name).ok()?;
    let address = unsafe { GetProcAddress(library, PCSTR(spelling.as_ptr() as *const u8)) }?;
    Some(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&address) })
}

/// Where the dll is: beside this program, which is where the workflow puts it.
fn beside_the_program() -> Option<PathBuf> {
    let mut path = vec![0u16; 32768];
    let length = unsafe {
        windows::Win32::System::LibraryLoader::GetModuleFileNameW(None, &mut path)
    } as usize;
    if length == 0 {
        return None;
    }
    let program = PathBuf::from(String::from_utf16_lossy(&path[..length]));
    program.parent().map(|folder| folder.join("pdfium.dll"))
}

/// What the window is told to do by whoever placed it: where to stand, and when to go.
enum Command {
    Move(Area),
    Refresh,
    Close,
}

struct Seat {
    id: u64,
    owner: isize,
    path: PathBuf,
    commands: Sender<Command>,
}

/// Which window the seat holds, so a window on its way out can tell its own seat from the one that
/// replaced it: a document opened over another is the ordinary case, and the first window's
/// goodbye must not take the second one's seat with it.
static SEAT_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The one window this road keeps. A pin shows one document at a time, so a second ask replaces
/// the first rather than standing beside it; that is also what keeps the wheel, the arrows and the
/// pin's own band talking about one window.
static SEAT: Mutex<Option<Seat>> = Mutex::new(None);
static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

fn seat_cleared(id: u64) {
    if let Ok(mut seat) = SEAT.lock() {
        let mine = seat.as_ref().map(|s| s.id == id).unwrap_or(false);
        if mine {
            *seat = None;
        }
    }
}

/// How many pages our own viewer stands side by side, as the configuration has it: one, which is
/// where the user asked it to start (see `DEFAULT_PDF_PAGES`).
fn two_pages_wanted() -> bool {
    crate::CONFIG
        .lock()
        .map(|config| config.pdf_pages == crate::config::config::PdfPages::Two)
        .unwrap_or(false)
}

/// Remember the count a hand has just asked for, so the next document opens the way this one was
/// left. Written under the configuration's lock and saved, the way every setting this app's own
/// controls write is.
fn remember_two_pages(two: bool) {
    if let Ok(mut config) = crate::CONFIG.lock() {
        config.pdf_pages = if two {
            crate::config::config::PdfPages::Two
        } else {
            crate::config::config::PdfPages::One
        };
        config.save();
    }
}

/// Open our window over `path` for a photograph, and nothing else: no pin, no tray, no hook.
///
/// This is how the window is seen at all on a machine with nobody in front of it, which is where
/// every claim about the bar, the facing pages and the reading order has to be proved before a
/// user is shown it. `RHP_SHOTS_TWO` opens it as two facing pages rather than one; the reading is
/// right to left either way, which is the default a user gets.
pub(crate) fn run_for_shots(path: &Path) {
    let two_page = std::env::var_os("RHP_SHOTS_TWO").is_some();
    // A window bigger than the screen is a window the desktop clamps, and a picture of it is a
    // picture with a black edge where the screen ended: this size and this corner fit even a
    // runner's smallest desktop.
    let area = Area {
        x: 0,
        y: 0,
        width: 900,
        height: 680,
    };
    let (commands, receiving) = channel();
    let id = SEAT_IDS.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut seat) = SEAT.lock() {
        *seat = Some(Seat {
            id,
            owner: 0,
            path: path.to_path_buf(),
            commands,
        });
    }
    viewer_thread(path.to_path_buf(), 0, area, id, two_page, receiving);
}

/// Stand a window over `area` showing `path`, as the road this pin opens a document on.
pub(crate) fn open(path: &Path, owner: isize, area: Area, _full: bool) -> bool {
    close_all();
    let (commands, receiving) = channel();
    let id = SEAT_IDS.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut seat) = SEAT.lock() {
        *seat = Some(Seat {
            id,
            owner,
            path: path.to_path_buf(),
            commands,
        });
    } else {
        return false;
    }
    let path = path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("pdfium-viewer".to_string())
        .spawn(move || viewer_thread(path, owner, area, id, two_pages_wanted(), receiving));
    if spawned.is_err() {
        seat_cleared(id);
        return false;
    }
    true
}

/// Move the window the pin owns to the band it now stands in.
pub(crate) fn place(owner: isize, area: Area) {
    if let Ok(seat) = SEAT.lock() {
        if let Some(seat) = seat.as_ref() {
            if seat.owner == owner {
                let _ = seat.commands.send(Command::Move(area));
            }
        }
    }
}

/// Read the file again, which is what the bar's refresh button asks for and what a document
/// changed on disk needs.
pub(crate) fn refresh(owner: isize) {
    if let Ok(seat) = SEAT.lock() {
        if let Some(seat) = seat.as_ref() {
            if seat.owner == owner {
                let _ = seat.commands.send(Command::Refresh);
            }
        }
    }
}

/// Take the window down, if it is showing this document for this pin.
pub(crate) fn close(path: &Path, owner: isize) {
    if let Ok(seat) = SEAT.lock() {
        if let Some(seat) = seat.as_ref() {
            if seat.owner == owner && seat.path == path {
                let _ = seat.commands.send(Command::Close);
            }
        }
    }
}

/// Take down whatever window this pin has of this road, whichever document is in it: what the pin
/// asks when it closes, and when the row that chose the road is turned back.
pub(crate) fn close_for(owner: isize) {
    if let Ok(seat) = SEAT.lock() {
        if let Some(seat) = seat.as_ref() {
            if seat.owner == owner {
                let _ = seat.commands.send(Command::Close);
            }
        }
    }
}

/// Take every window of this road down, which is what a pin letting go of a document does.
pub(crate) fn close_all() {
    if let Ok(seat) = SEAT.lock() {
        if let Some(seat) = seat.as_ref() {
            let _ = seat.commands.send(Command::Close);
        }
    }
}

/// Whether this pin has a window of this road up.
pub(crate) fn is_up_for(owner: isize) -> bool {
    SEAT
        .lock()
        .map(|seat| seat.as_ref().map(|s| s.owner == owner).unwrap_or(false))
        .unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Close,
    Pin,
    Refresh,
    Prev,
    Next,
    Direction,
    Facing,
}

/// One window's own state: the document, where it is being read, and the sheet it was last drawn
/// on. Everything here is touched on the window's own thread and nowhere else.
struct Viewer {
    hwnd: HWND,
    pdfium: Pdfium,
    document: *mut c_void,
    pages: i32,
    /// The first page of what is in view, zero based.
    first: i32,
    two_page: bool,
    rtl: bool,
    pinned: bool,
    font: HFONT,
    sheet: Option<Sheet>,
    buttons: Vec<(RECT, Button)>,
    commands: Receiver<Command>,
    path: PathBuf,
    owner: isize,
}

/// A drawn client area: the bitmap the pages were rasterised into, and what it was rasterised for,
/// so a repaint that changes none of it costs nothing.
struct Sheet {
    dib: HBITMAP,
    dc: HDC,
    width: i32,
    height: i32,
    first: i32,
    two_page: bool,
    rtl: bool,
}

impl Viewer {
    fn load_document(&mut self) -> bool {
        unsafe {
            if !self.document.is_null() {
                (self.pdfium.close_document)(self.document);
                self.document = std::ptr::null_mut();
            }
            let Ok(path) = CString::new(self.path.to_string_lossy().as_bytes()) else {
                return false;
            };
            let document = (self.pdfium.load_document)(path.as_ptr(), std::ptr::null());
            if document.is_null() {
                self.pages = 0;
                return false;
            }
            self.document = document;
            self.pages = (self.pdfium.get_page_count)(document);
            self.first = 0;
            self.pages > 0
        }
    }

    /// How many pages stand side by side, and which one is on the right when there are two.
    fn step(&self) -> i32 {
        if self.two_page {
            2
        } else {
            1
        }
    }

    /// One forward step in reading order. Forward is the later pages: in a right to left reading
    /// they are the ones that came from the right of the pair, and the pair itself moves left.
    fn advance(&mut self, forward: bool) {
        let step = self.step();
        let last = ((self.pages - 1).max(0)) / step * step;
        let next = if forward {
            self.first + step
        } else {
            self.first - step
        };
        self.first = next.clamp(0, last);
    }

    fn first_page(&mut self) {
        self.first = 0;
    }

    fn last_page(&mut self) {
        let step = self.step();
        self.first = ((self.pages - 1).max(0)) / step * step;
    }

    /// What the bar says of the pages in view: `3-4 / 12`, or `3 / 12` for one page.
    fn indicator(&self) -> Vec<u16> {
        let step = self.step();
        let first = self.first + 1;
        let last = (self.first + step).min(self.pages).max(first);
        let spelling = if step > 1 && last > first {
            format!("{first}-{last} / {}", self.pages)
        } else {
            format!("{first} / {}", self.pages)
        };
        spelling.encode_utf16().collect()
    }

    /// The rectangles the pages are drawn in, in reading order, as (page index, rect).
    ///
    /// The sheet is the client area under the bar, and each page keeps its own shape inside the
    /// half it owns: a document whose pages are landscape does not stretch a portrait half, and a
    /// two page spread of unequal pages does not make them equal.
    fn page_slots(&self, client: RECT) -> Vec<(i32, RECT)> {
        let area = RECT {
            left: client.left,
            top: client.top + BAR,
            right: client.right,
            bottom: client.bottom,
        };
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        if width <= 0 || height <= 0 || self.pages == 0 {
            return Vec::new();
        }
        let wanted: Vec<i32> = if self.two_page {
            (self.first..(self.first + 2).min(self.pages)).collect()
        } else {
            vec![self.first.min(self.pages - 1)]
        };
        let slots = if self.two_page { 2 } else { 1 };
        let slot_width = width / slots;
        let mut placed = Vec::new();
        for (index, page) in wanted.iter().enumerate() {
            // The earlier page stands on the right of a right to left reading.
            let slot = if self.rtl && self.two_page {
                slots - 1 - index as i32
            } else {
                index as i32
            };
            let left = area.left + slot * slot_width;
            let page_handle = unsafe { (self.pdfium.load_page)(self.document, *page) };
            if page_handle.is_null() {
                continue;
            }
            let (page_width, page_height) = unsafe {
                (
                    (self.pdfium.page_width)(page_handle) as f64,
                    (self.pdfium.page_height)(page_handle) as f64,
                )
            };
            unsafe { (self.pdfium.close_page)(page_handle) };
            if page_width <= 0.0 || page_height <= 0.0 {
                continue;
            }
            let scale = (slot_width as f64 / page_width).min(height as f64 / page_height);
            let drawn_width = (page_width * scale).round() as i32;
            let drawn_height = (page_height * scale).round() as i32;
            let drawn_width = drawn_width.min(slot_width);
            let drawn_height = drawn_height.min(height);
            let left = left + (slot_width - drawn_width) / 2;
            let top = area.top + (height - drawn_height) / 2;
            placed.push((
                *page,
                RECT {
                    left,
                    top,
                    right: left + drawn_width,
                    bottom: top + drawn_height,
                },
            ));
        }
        placed
    }

    /// Rasterise what is in view into the sheet, if the sheet does not already hold it.
    ///
    /// One bitmap covers the whole client area under the bar, and every page is rendered into the
    /// rectangle it was given inside that bitmap: the pages of a spread are one raster, not two
    /// pasted together, so a seam cannot show between them.
    fn draw_sheet(&mut self, client: RECT) {
        let width = (client.right - client.left).max(1);
        let height = ((client.bottom - client.top) - BAR).max(1);
        let current = self
            .sheet
            .as_ref()
            .map(|sheet| {
                sheet.width == width
                    && sheet.height == height
                    && sheet.first == self.first
                    && sheet.two_page == self.two_page
                    && sheet.rtl == self.rtl
            })
            .unwrap_or(false);
        if current {
            return;
        }
        self.let_go_of_sheet();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) = (unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            return;
        };
        if bits.is_null() {
            let _ = unsafe { DeleteObject(HGDIOBJ(dib.0)) };
            return;
        }
        let dc = unsafe { CreateCompatibleDC(None) };
        let was = unsafe { SelectObject(dc, HGDIOBJ(dib.0)) };
        let desk = unsafe { CreateSolidBrush(DESK) };
        let whole = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        unsafe { FillRect(dc, &whole, desk) };
        let _ = unsafe { DeleteObject(HGDIOBJ(desk.0)) };

        // A page is drawn on a white sheet of its own: a page whose own background is transparent
        // would otherwise be drawn on the dark desk, and a scanned page would read as a negative.
        let sheet_brush = unsafe { CreateSolidBrush(SHEET) };
        let bitmap =
            unsafe { (self.pdfium.bitmap_create_ex)(width, height, BITMAP_BGRA, bits, width * 4) };
        for (page, slot) in self.page_slots(client) {
            let local = RECT {
                left: slot.left - client.left,
                top: slot.top - (client.top + BAR),
                right: slot.right - client.left,
                bottom: slot.bottom - (client.top + BAR),
            };
            unsafe { FillRect(dc, &local, sheet_brush) };
            if bitmap.is_null() {
                continue;
            }
            let page_handle = unsafe { (self.pdfium.load_page)(self.document, page) };
            if page_handle.is_null() {
                continue;
            }
            unsafe {
                (self.pdfium.render_bitmap)(
                    bitmap,
                    page_handle,
                    local.left,
                    local.top,
                    local.right - local.left,
                    local.bottom - local.top,
                    0,
                    RENDER_FLAGS,
                );
                (self.pdfium.close_page)(page_handle);
            }
        }
        if !bitmap.is_null() {
            unsafe { (self.pdfium.bitmap_destroy)(bitmap) };
        }
        let _ = unsafe { DeleteObject(HGDIOBJ(sheet_brush.0)) };
        let _ = was;
        self.sheet = Some(Sheet {
            dib,
            dc,
            width,
            height,
            first: self.first,
            two_page: self.two_page,
            rtl: self.rtl,
        });
    }

    fn let_go_of_sheet(&mut self) {
        if let Some(sheet) = self.sheet.take() {
            let _ = unsafe { DeleteDC(sheet.dc) };
            let _ = unsafe { DeleteObject(HGDIOBJ(sheet.dib.0)) };
        }
    }
}

fn register_class() {
    if CLASS_REGISTERED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        hInstance: module.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: w!("RustHoverPreviewPdfiumViewer"),
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };
}

fn viewer_thread(
    path: PathBuf,
    owner: isize,
    area: Area,
    id: u64,
    two_page: bool,
    commands: Receiver<Command>,
) {
    let Some(pdfium) = Pdfium::load() else {
        seat_cleared(id);
        return;
    };
    register_class();
    let mut viewer = Box::new(Viewer {
        hwnd: HWND::default(),
        pdfium,
        document: std::ptr::null_mut(),
        pages: 0,
        first: 0,
        two_page,
        rtl: true,
        pinned: false,
        font: HFONT(unsafe { GetStockObject(DEFAULT_GUI_FONT) }.0),
        sheet: None,
        buttons: Vec::new(),
        commands,
        path,
        owner,
    });
    if !viewer.load_document() {
        seat_cleared(id);
        return;
    }
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        seat_cleared(id);
        return;
    };
    let title: Vec<u16> = "Rust Hover Preview - document"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let state: *mut Viewer = &mut *viewer;
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
            w!("RustHoverPreviewPdfiumViewer"),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            area.x,
            area.y,
            area.width,
            area.height,
            None,
            None,
            HINSTANCE(module.0),
            Some(state as *const c_void),
        )
    }) else {
        seat_cleared(id);
        return;
    };
    viewer.hwnd = hwnd;
    unsafe {
        SetTimer(hwnd, 1, 30, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, None, false);
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    // The window has gone: let go of the document and of the dll, and stop being the pin's window.
    unsafe {
        if !viewer.document.is_null() {
            (viewer.pdfium.close_document)(viewer.document);
            viewer.document = std::ptr::null_mut();
        }
        (viewer.pdfium.destroy)();
        let _ = windows::Win32::Foundation::FreeLibrary(viewer.pdfium.library);
    }
    viewer.let_go_of_sheet();
    seat_cleared(id);
}

extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // The state travels in with the window that was asked for: `CreateWindowExW` hands it to the
    // first message the window gets, and from then on it is the window's own to find.
    if msg == WM_NCCREATE {
        let create = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Viewer;
    if state.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let viewer = unsafe { &mut *state };
    match msg {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
            viewer.paint(hdc);
            unsafe { EndPaint(hwnd, &paint) };
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            viewer.pressed(x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if delta < 0 {
                viewer.advance(true);
            } else if delta > 0 {
                viewer.advance(false);
            }
            viewer.repaint();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            viewer.key(wparam.0 as u32);
            LRESULT(0)
        }
        // The bar and the sheet are both laid out from the client rect, so a window that has
        // changed size is a window with a strip nothing has drawn: the first paint of a window
        // made at one size and shown at another leaves exactly that (see `paint`).
        WM_SIZE => {
            viewer.let_go_of_sheet();
            viewer.repaint();
            LRESULT(0)
        }
        WM_TIMER => {
            viewer.drain_commands();
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                KillTimer(hwnd, 1);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl Viewer {
    fn drain_commands(&mut self) {
        loop {
            match self.commands.try_recv() {
                Ok(Command::Move(area)) => {
                    unsafe {
                        let _ = SetWindowPos(
                            self.hwnd,
                            HWND::default(),
                            area.x,
                            area.y,
                            area.width,
                            area.height,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                    self.repaint();
                }
                Ok(Command::Refresh) => {
                    if self.load_document() {
                        self.let_go_of_sheet();
                        self.repaint();
                    }
                }
                Ok(Command::Close) => {
                    unsafe { DestroyWindow(self.hwnd) };
                    return;
                }
                Err(_) => return,
            }
        }
    }

    fn repaint(&mut self) {
        let _ = unsafe { InvalidateRect(self.hwnd, None, false) };
    }

    fn key(&mut self, key: u32) {
        // Which arrow is forward follows the reading: in a right to left document the next pages
        // are the ones to the left, so the left arrow is the forward step and the right one back.
        let (forward, back) = if self.rtl {
            (VK_LEFT.0 as u32, VK_RIGHT.0 as u32)
        } else {
            (VK_RIGHT.0 as u32, VK_LEFT.0 as u32)
        };
        match key {
            key if key == forward => self.advance(true),
            key if key == back => self.advance(false),
            key if key == VK_NEXT.0 as u32 => self.advance(true),
            key if key == VK_PRIOR.0 as u32 => self.advance(false),
            key if key == VK_HOME.0 as u32 => self.first_page(),
            key if key == VK_END.0 as u32 => self.last_page(),
            key if key == VK_SPACE.0 as u32 => self.advance(true),
            key if key == VK_ESCAPE.0 as u32 => {
                unsafe { DestroyWindow(self.hwnd) };
                return;
            }
            key if key == b'R' as u32 => self.rtl = !self.rtl,
            key if key == b'1' as u32 => {
                self.two_page = false;
                remember_two_pages(false);
            }
            key if key == b'2' as u32 => {
                self.two_page = true;
                remember_two_pages(true);
            }
            _ => return,
        }
        if self.first > ((self.pages - 1).max(0)) {
            self.first = ((self.pages - 1).max(0)) / self.step() * self.step();
        }
        self.repaint();
    }

    fn pressed(&mut self, x: i32, y: i32) {
        let hit = self
            .buttons
            .iter()
            .find(|(rect, _)| {
                x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
            })
            .map(|(_, button)| *button);
        match hit {
            Some(Button::Close) => {
                unsafe { DestroyWindow(self.hwnd) };
                return;
            }
            Some(Button::Refresh) => {
                if self.load_document() {
                    self.let_go_of_sheet();
                }
            }
            Some(Button::Prev) => self.advance(false),
            Some(Button::Next) => self.advance(true),
            Some(Button::Direction) => self.rtl = !self.rtl,
            Some(Button::Facing) => {
                self.two_page = !self.two_page;
                remember_two_pages(self.two_page);
            }
            Some(Button::Pin) => {
                self.pinned = !self.pinned;
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        if self.pinned { HWND_TOPMOST } else { HWND_NOTOPMOST },
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            None => {}
        }
        self.repaint();
    }

    /// One control, drawn from the right edge leftward, and remembered where it was drawn so a
    /// click is answered by the rectangle the eye saw rather than by a second layout.
    fn place_button(
        &mut self,
        hdc: HDC,
        client: RECT,
        right: &mut i32,
        button: Button,
        label: &str,
        width: i32,
    ) {
        let rect = RECT {
            left: *right - width,
            top: client.top + 5,
            right: *right,
            bottom: client.top + BAR - 5,
        };
        *right = rect.left - 4;
        let mut spelling: Vec<u16> = label.encode_utf16().collect();
        let mut local = rect;
        let on = match button {
            Button::Direction => self.rtl,
            Button::Facing => self.two_page,
            Button::Pin => self.pinned,
            _ => false,
        };
        if on {
            let brush = unsafe { CreateSolidBrush(BUTTON_ON) };
            unsafe { FillRect(hdc, &local, brush) };
            let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };
        }
        unsafe {
            DrawTextW(
                hdc,
                &mut spelling,
                &mut local,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
        self.buttons.push((rect, button));
    }

    /// The bar: what the document is, what is in view, and the controls, laid out left to right
    /// whatever the reading is.
    fn paint_bar(&mut self, hdc: HDC, client: RECT) {
        let bar = RECT {
            left: client.left,
            top: client.top,
            right: client.right,
            bottom: client.top + BAR,
        };
        let face = unsafe { CreateSolidBrush(BAR_FACE) };
        unsafe { FillRect(hdc, &bar, face) };
        let _ = unsafe { DeleteObject(HGDIOBJ(face.0)) };

        let old_font = unsafe { SelectObject(hdc, HGDIOBJ(self.font.0)) };
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, BAR_TEXT);
        }

        // The controls, right to left from the window's own right edge.
        self.buttons.clear();
        let mut right = client.right - 6;
        self.place_button(hdc, client, &mut right, Button::Close, "X", 26);
        self.place_button(hdc, client, &mut right, Button::Pin, "Pin", 34);
        self.place_button(hdc, client, &mut right, Button::Refresh, "Refresh", 58);
        self.place_button(hdc, client, &mut right, Button::Facing, "2 pages", 58);
        self.place_button(hdc, client, &mut right, Button::Direction, "RTL", 40);
        self.place_button(hdc, client, &mut right, Button::Next, ">", 26);
        self.place_button(hdc, client, &mut right, Button::Prev, "<", 26);

        // What is in view, between the controls and the file's name.
        let mut indicator = self.indicator();
        let mut middle = RECT {
            left: right - 120,
            top: client.top,
            right,
            bottom: client.top + BAR,
        };
        unsafe {
            SetTextColor(hdc, BAR_QUIET);
            DrawTextW(
                hdc,
                &mut indicator,
                &mut middle,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }

        // The file's own name, given whatever room is left.
        let name = self
            .path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut spelling: Vec<u16> = name.encode_utf16().collect();
        let mut title = RECT {
            left: client.left + 10,
            top: client.top,
            right: right - 130,
            bottom: client.top + BAR,
        };
        unsafe {
            SetTextColor(hdc, BAR_TEXT);
            DrawTextW(
                hdc,
                &mut spelling,
                &mut title,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
        let _ = old_font;
    }

    fn paint(&mut self, hdc: HDC) {
        let mut client = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut client) }.is_err() {
            return;
        }
        self.paint_bar(hdc, client);
        self.draw_sheet(client);
        if let Some(sheet) = self.sheet.as_ref() {
            unsafe {
                let _ = BitBlt(
                    hdc,
                    client.left,
                    client.top + BAR,
                    sheet.width,
                    sheet.height,
                    sheet.dc,
                    0,
                    0,
                    SRCCOPY,
                );
            }
        }
    }
}
