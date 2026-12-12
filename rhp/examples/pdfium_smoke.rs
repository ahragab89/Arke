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

/// One page of Letter, written by hand, so the probe carries its document inside itself: a
/// checked-in sample file could go missing or be replaced and the probe would still pass on an
/// empty library.
const ONE_PAGE_PDF: &[u8] = b"%PDF-1.4\n\
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>endobj\n\
trailer<</Root 1 0 R>>\n%%EOF\n";

/// One exported function, found by name. `FARPROC` is the loader's own spelling of a function
/// address, and it is copied into the shape the caller declared: on this target every one of them
/// is the same call, so what is checked is the name, not the type.
unsafe fn symbol<T>(library: windows::Win32::Foundation::HMODULE, name: &str) -> Result<T, String> {
    let spelling = CString::new(name).expect("a symbol name has no NUL in it");
    let address = unsafe { GetProcAddress(library, PCSTR(spelling.as_ptr() as *const u8)) }
        .flatten()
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
        println!("six symbols bound");

        init();
        let sample = std::env::temp_dir().join("rhp-pdfium-smoke.pdf");
        std::fs::write(&sample, ONE_PAGE_PDF).map_err(|error| format!("sample: {error}"))?;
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
        close(document);
        destroy();
        println!("pages {pages}, page one {width} x {height} points (sized {sized})");
        if pages != 1 || sized == 0 || width <= 0.0 || height <= 0.0 {
            return Err("pdfium read the document but not its geometry".to_string());
        }
    }

    println!("PDFIUM ROAD OK");
    Ok(())
}
