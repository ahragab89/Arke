//! PDF and EPUB pages rendered by MuPDF (the `mupdf` crate), for Quick Look and for the pane
//! where WebView2 is missing.
//!
//! - Faster than Windows.Data.Pdf on a scan of a whole book: a page is drawn straight into the
//!   RGBA buffer the preview wants, with no PNG in between.
//! - It reads what Windows cannot open at all, EPUB first: a reflowable document is laid out at
//!   the size asked for, so its "pages" are the surface's pages, not the book's own.
//! - A failure here is not the end of the preview: the caller falls back to Windows' own renderer
//!   (`windows/pdf.rs`), so a file MuPDF refuses still shows if Windows can draw it.
//!
//! Background threads only, like the rest of the preview's rendering.

use std::path::Path;

use arke_core::thumbs::Thumbnail;
use mupdf::{Colorspace, Document, Matrix};

use crate::error::PlatformError;
use crate::types::PdfRender;

/// Largest side rendered, whatever the caller asks for (a 4K Quick Look at 200 % stays sane).
const MAX_SIDE: u32 = 4096;

/// Pixel size that fits a `page_w` × `page_h` page (any unit) inside `max`, keeping its aspect
/// ratio. Never 0, never past [`MAX_SIDE`].
fn fit_page(page_w: f32, page_h: f32, max: (u32, u32)) -> (u32, u32) {
    let (mw, mh) = (
        max.0.clamp(1, MAX_SIDE) as f32,
        max.1.clamp(1, MAX_SIDE) as f32,
    );
    let (pw, ph) = (page_w.max(1.), page_h.max(1.));
    let scale = (mw / pw).min(mh / ph);
    let side = |v: f32| ((v * scale).round() as u32).clamp(1, MAX_SIDE);
    (side(pw), side(ph))
}

/// A MuPDF failure, said in Arke's words.
fn failed(what: &str, err: impl std::fmt::Display) -> PlatformError {
    PlatformError::Io(std::io::Error::other(format!("mupdf {what}: {err}")))
}

/// The document at `path`, a reflowable one (EPUB, FB2, HTML) laid out at `max` first: it has no
/// pages of its own until it is given a size.
fn open(path: &Path, max: (u32, u32)) -> Result<Document, PlatformError> {
    // MuPDF takes the path as text; a Windows path always is, one lossy way or another.
    let name = path.to_string_lossy();
    let mut document = Document::open(&*name).map_err(|err| failed("cannot open", err))?;
    if document
        .is_reflowable()
        .map_err(|err| failed("cannot tell whether it reflows", err))?
    {
        document
            .layout(max.0 as f32, max.1 as f32, 11.)
            .map_err(|err| failed("cannot lay out", err))?;
    }
    Ok(document)
}

/// Renders one page of a PDF (or of a reflowable document, which is what EPUB becomes).
pub fn render_page(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    let document = open(path, max)?;
    let pages = document
        .page_count()
        .map_err(|err| failed("cannot count pages", err))?;
    if pages <= 0 {
        return Err(PlatformError::Unsupported);
    }
    let index = page.min(pages as u32 - 1);
    let pdf_page = document
        .load_page(index as i32)
        .map_err(|err| failed("cannot read the page", err))?;
    let bounds = pdf_page
        .bounds()
        .map_err(|err| failed("cannot read the page size", err))?;
    let (page_w, page_h) = (
        (bounds.x1 - bounds.x0).max(1.),
        (bounds.y1 - bounds.y0).max(1.),
    );
    let (width, height) = fit_page(page_w, page_h, max);
    let ctm = Matrix::new_scale(width as f32 / page_w, height as f32 / page_h);
    let pixmap = pdf_page
        .to_pixmap(&ctm, &Colorspace::device_rgb(), false, true)
        .map_err(|err| failed("cannot draw the page", err))?;
    let (pw, ph) = (pixmap.width() as usize, pixmap.height() as usize);
    let n = pixmap.n() as usize;
    let stride = pixmap.stride() as usize;
    let samples = pixmap.samples();
    let mut rgba = vec![0u8; pw * ph * 4];
    for y in 0..ph {
        let row = &samples[y * stride..y * stride + pw * n];
        let out = &mut rgba[y * pw * 4..(y + 1) * pw * 4];
        for x in 0..pw {
            let pixel = &row[x * n..x * n + n];
            out[x * 4] = pixel[0];
            out[x * 4 + 1] = pixel[1];
            out[x * 4 + 2] = pixel[2];
            out[x * 4 + 3] = 255;
        }
    }
    Ok(PdfRender {
        pages: pages as u32,
        image: Thumbnail {
            width: pw as u32,
            height: ph as u32,
            rgba,
        },
    })
}

/// The pages a document has, as MuPDF counts them: an EPUB's are the reflowed pages.
pub fn page_count(path: &Path, max: (u32, u32)) -> Result<u32, PlatformError> {
    let document = open(path, max)?;
    let pages = document
        .page_count()
        .map_err(|err| failed("cannot count pages", err))?;
    u32::try_from(pages).map_err(|_too_many| PlatformError::Unsupported)
}

/// One entry of a document's table of contents, with the page it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEntry {
    /// Its title, as the document gives it.
    pub title: String,
    /// The page it jumps to, when it says one.
    pub page: Option<u32>,
    /// How deep it sits: 1 for a chapter, 2 for a section of one.
    pub depth: u16,
}

/// The document's table of contents, in reading order (empty when it has none).
pub fn outline(path: &Path) -> Result<Vec<OutlineEntry>, PlatformError> {
    let document = open(path, (1000, 1400))?;
    let entries = document
        .outlines()
        .map_err(|err| failed("cannot read the contents", err))?;
    let mut out = Vec::new();
    for entry in &entries {
        push_outline(entry, 1, &mut out);
    }
    Ok(out)
}

/// Walks one outline entry and its children, depth first.
fn push_outline(entry: &mupdf::Outline, depth: u16, out: &mut Vec<OutlineEntry>) {
    out.push(OutlineEntry {
        title: entry.title.clone(),
        page: target_page(entry.uri.as_deref()),
        depth,
    });
    for child in &entry.down {
        push_outline(child, depth.saturating_add(1), out);
    }
}

/// The page an entry jumps to, as a 0-based index, from a target like `#page=12&zoom=0`.
fn target_page(uri: Option<&str>) -> Option<u32> {
    let digits: String = uri?
        .split("page=")
        .nth(1)?
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits
        .parse::<u32>()
        .ok()
        .filter(|page| *page > 0)
        .map(|page| page - 1)
}
