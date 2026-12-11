//! PDF rendering behind a swappable engine.
//!
//! `PdfEngine` is the seam. The implementation here is PDFium (BSD licensed,
//! ships as pdfium.dll next to the exe). MuPDF would slot in behind the same
//! three calls, and its licence is the reason it is not the default: MuPDF is
//! AGPL or commercial, PDFium is BSD.

use std::path::{Path, PathBuf};

use pdfium_render::prelude::{PdfRenderConfig, Pdfium};

pub struct PdfEngine {
    pdfium: Pdfium,
    dll: PathBuf,
}

pub struct Page {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub page_count: usize,
    pub page_index: usize,
}

impl PdfEngine {
    pub fn new(dll: &Path) -> Option<PdfEngine> {
        if !dll.exists() {
            crate::win::log(&format!("pdfium not found at {}", dll.display()));
            return None;
        }
        let bindings = Pdfium::bind_to_library(dll).ok()?;
        Some(PdfEngine {
            pdfium: Pdfium::new(bindings),
            dll: dll.to_path_buf(),
        })
    }

    pub fn dll(&self) -> &Path {
        &self.dll
    }

    pub fn page_count(&self, path: &Path) -> Option<usize> {
        let doc = self.pdfium.load_pdf_from_file(path, None).ok()?;
        Some(doc.pages().len() as usize)
    }

    /// Render one page at `target_w` pixels wide, keeping the page's aspect.
    pub fn render(&self, path: &Path, index: usize, target_w: u32) -> Option<Page> {
        let doc = self.pdfium.load_pdf_from_file(path, None).ok()?;
        let pages = doc.pages();
        let count = pages.len() as usize;
        if count == 0 {
            return None;
        }
        let index = index.min(count - 1);
        let page = pages.get(index as u16).ok()?;
        let cfg = PdfRenderConfig::new()
            .set_target_width(target_w as i32)
            .set_maximum_height(4000);
        let bitmap = page.render_with_config(&cfg).ok()?;
        let w = bitmap.width() as u32;
        let h = bitmap.height() as u32;
        let rgba = bitmap.as_rgba_bytes();
        if rgba.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        Some(Page {
            width: w,
            height: h,
            rgba,
            page_count: count,
            page_index: index,
        })
    }
}
