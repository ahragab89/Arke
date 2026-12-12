//! Proves the one thing our own PDF road depends on and cannot test without Windows: that the
//! shipped `pdfium.dll` loads, that PDFium parses a real document through it, and that a page's
//! size can be read back.
//!
//! It is a separate example rather than a test because the library it binds is a file next to the
//! program, not a crate: there is nothing for `cargo test` to link against until the workflow has
//! put the dll there, so the workflow is what runs it.
//!
//! Only the five calls a viewer cannot do without are bound here, by name, through the loader
//! this app already binds its other native calls with (`Win32_System_LibraryLoader`). That keeps
//! the road free of a binding crate whose surface is far larger than the part we use, and it
//! keeps the failure legible: a missing symbol says which one, at startup, instead of at the
//! first page.
//!
//! What it does not prove: that a page *draws*. Rasterising is the viewer's own work and its
//! proof is a picture of the window, not a line of output.

use std::ffi::{c_char, c_int, c_void, CString};
use std::path::Path;

use windows::core::PCSTR;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type FpdfInitLibrary = unsafe extern "C" fn();
type FpdfDestroyLibrary = unsafe extern "C" fn();
type FpdfLoadDocument = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void) -> *mut c_void;
type FpdfGetPageCount = unsafe extern "C" fn(*mut c_void) -> c_int;
type FpdfGetPageSizeByIndex = unsafe extern "C" fn(*mut c_void, c_int, *mut f64, *mut f64) -> c_int;
type FpdfCloseDocument = unsafe extern "C" fn(*mut c_void);
type FpdfLoadPage = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
type FpdfClosePage = unsafe extern "C" fn(*mut c_void);
type FpdfBitmapCreateEx =
    unsafe extern "C" fn(c_int, c_int, c_int, *mut c_void, c_int) -> *mut c_void;
type FpdfBitmapFillRect =
    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int, u32);
type FpdfRenderPageBitmap =
    unsafe extern "C" fn(*mut c_void, *mut c_void, c_int, c_int, c_int, c_int, c_int, c_int);
type FpdfBitmapBuffer = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FpdfBitmapDestroy = unsafe extern "C" fn(*mut c_void);

/// The same rectangle the viewer draws a page into, at the size a pin's band is: the probe renders
/// at a real size rather than at a page's own points, because scaling is where a raster goes wrong.
const SHEET_WIDTH: c_int = 300;
const SHEET_HEIGHT: c_int = 388;

/// One page of Letter, written by hand, with a black square drawn on it.
///
/// The square is the point: a page with no content stream parses, measures and renders perfectly
/// well, and renders as nothing at all. The first version of this probe had exactly that page and
/// duly reported a blank sheet, which is a fact about the fixture rather than about the library.
fn one_page_pdf() -> Vec<u8> {
    let content = "0 0 0 rg 100 100 300 300 re f\n";
    let mut pdf = String::from("%PDF-1.4\n");
    pdf.push_str("1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n");
    pdf.push_str("2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n");
    pdf.push_str("3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R>>endobj\n");
    pdf.push_str(&format!(
        "4 0 obj<</Length {}>>stream\n{}endstream\nendobj\n",
        content.len(),
        content
    ));
    pdf.push_str("trailer<</Root 1 0 R>>\n%%EOF\n");
    pdf.into_bytes()
}

unsafe fn symbol<T>(library: windows::Win32::Foundation::HMODULE, name: &str) -> Result<T, String> {
    let spelling = CString::new(name).expect("a symbol name has no NUL in it");
    let address = unsafe { GetProcAddress(library, PCSTR(spelling.as_ptr() as *const u8)) }
        .ok_or_else(|| format!("pdfium.dll has no {name}"))?;
    Ok(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&address) })
}

fn main() -> Result<(), String> {
    let dll = std::env::args()
        .nth(1)
        .ok_or_else(|| "usage: pdfium_smoke <path to pdfium.dll>".to_string())?;
    let dll = Path::new(&dll);
    let wide: Vec<u16> = dll
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let library = unsafe { LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())) }
        .map_err(|error| format!("{} did not load: {error}", dll.display()))?;
    println!("loaded {}", dll.display());

    unsafe {
        let init: FpdfInitLibrary = symbol(library, "FPDF_InitLibrary")?;
        let destroy: FpdfDestroyLibrary = symbol(library, "FPDF_DestroyLibrary")?;
        let load: FpdfLoadDocument = symbol(library, "FPDF_LoadDocument")?;
        let page_count: FpdfGetPageCount = symbol(library, "FPDF_GetPageCount")?;
        let page_size: FpdfGetPageSizeByIndex = symbol(library, "FPDF_GetPageSizeByIndex")?;
        let close: FpdfCloseDocument = symbol(library, "FPDF_CloseDocument")?;
        let load_page: FpdfLoadPage = symbol(library, "FPDF_LoadPage")?;
        let close_page: FpdfClosePage = symbol(library, "FPDF_ClosePage")?;
        let bitmap_create: FpdfBitmapCreateEx = symbol(library, "FPDFBitmap_CreateEx")?;
        let bitmap_fill: FpdfBitmapFillRect = symbol(library, "FPDFBitmap_FillRect")?;
        let render: FpdfRenderPageBitmap = symbol(library, "FPDF_RenderPageBitmap")?;
        let bitmap_buffer: FpdfBitmapBuffer = symbol(library, "FPDFBitmap_GetBuffer")?;
        let bitmap_destroy: FpdfBitmapDestroy = symbol(library, "FPDFBitmap_Destroy")?;
        println!("thirteen symbols bound");

        init();
        let sample = std::env::temp_dir().join("rhp-pdfium-smoke.pdf");
        std::fs::write(&sample, one_page_pdf()).map_err(|error| format!("sample: {error}"))?;
        let path = CString::new(sample.to_string_lossy().as_bytes())
            .map_err(|error| format!("sample path: {error}"))?;
        let document = load(path.as_ptr(), std::ptr::null(), std::ptr::null_mut());
        if document.is_null() {
            destroy();
            return Err("pdfium refused a one-page document".to_string());
        }
        let pages = page_count(document);
        let (mut width, mut height) = (0f64, 0f64);
        let sized = page_size(document, 0, &mut width, &mut height);
        println!("pages {pages}, page one {width} x {height} points (sized {sized})");
        if pages != 1 || sized == 0 || width <= 0.0 || height <= 0.0 {
            close(document);
            destroy();
            return Err("pdfium read the document but not its geometry".to_string());
        }

        // The page itself, drawn into a sheet of the viewer's own shape. A page that parses but
        // draws nothing is the failure this is looking for, so what is counted is ink: the sheet is
        // laid down white, the page is rendered over it, and the bytes are read back.
        let mut sheet = vec![0u8; (SHEET_WIDTH * SHEET_HEIGHT * 4) as usize];
        let bitmap = bitmap_create(
            SHEET_WIDTH,
            SHEET_HEIGHT,
            4, // FPDFBitmap_BGRA
            sheet.as_mut_ptr() as *mut c_void,
            SHEET_WIDTH * 4,
        );
        if bitmap.is_null() {
            close(document);
            destroy();
            return Err("pdfium would not make a bitmap".to_string());
        }
        bitmap_fill(bitmap, 0, 0, SHEET_WIDTH, SHEET_HEIGHT, 0xFFFF_FFFF);
        let page = load_page(document, 0);
        if page.is_null() {
            bitmap_destroy(bitmap);
            close(document);
            destroy();
            return Err("pdfium would not load page one".to_string());
        }
        render(
            bitmap,
            page,
            0,
            0,
            SHEET_WIDTH,
            SHEET_HEIGHT,
            0,
            1 | 2, // FPDF_ANNOT | FPDF_LCD_TEXT, the flags the viewer draws a page with
        );
        close_page(page);
        let drawn = bitmap_buffer(bitmap) as *const u8;
        let mut inked = 0usize;
        for pixel in 0..(SHEET_WIDTH * SHEET_HEIGHT) as usize {
            let at = drawn.add(pixel * 4);
            let (b, g, r) = (*at, *at.add(1), *at.add(2));
            if r != 255 || g != 255 || b != 255 {
                inked += 1;
            }
        }
        bitmap_destroy(bitmap);
        close(document);
        destroy();
        println!(
            "page drawn at {SHEET_WIDTH} x {SHEET_HEIGHT}: {inked} pixels inked of {}",
            SHEET_WIDTH * SHEET_HEIGHT
        );
        if inked == 0 {
            return Err("the page rendered as a blank sheet".to_string());
        }
    }

    println!("PDFIUM ROAD OK");
    Ok(())
}
