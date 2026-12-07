//! PDF pages for the preview pane and Quick Look, rendered by Windows itself (`Windows.Data.Pdf`,
//! built into Windows 10 and 11). No third-party PDF library: the page is rendered to PNG in an
//! in-memory stream and decoded with the `image` crate. Background threads only.

use std::path::Path;

use arke_core::thumbs::Thumbnail;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

use crate::types::PdfRender;

use crate::error::PlatformError;

/// Largest side rendered, whatever the caller asks for (a 4K Quick Look at 200 % stays sane).
const MAX_SIDE: u32 = 4096;

/// Pixel size that fits a `page_w` × `page_h` page (any unit) inside `max`, keeping its aspect
/// ratio. Never 0, never past [`MAX_SIDE`].
pub(crate) fn fit_page(page_w: f32, page_h: f32, max: (u32, u32)) -> (u32, u32) {
    let (mw, mh) = (
        max.0.clamp(1, MAX_SIDE) as f32,
        max.1.clamp(1, MAX_SIDE) as f32,
    );
    let (pw, ph) = (page_w.max(1.), page_h.max(1.));
    let scale = (mw / pw).min(mh / ph);
    let side = |v: f32| ((v * scale).round() as u32).clamp(1, MAX_SIDE);
    (side(pw), side(ph))
}

/// Renders one page. Opens the file through the Storage API, so it must be local content (the
/// caller skips cloud placeholders).
pub fn render_page(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    // SAFETY: this background thread's own COM init; CoUninitialize only on success.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let result = render(path, page, max);
    if com.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    result
}

/// The document opened last, kept so the next page of the same file does not parse it again:
/// opening is most of a page render's cost (see `render_speed`, 258 ms to open against 19 ms a
/// page), and a preview asks for one page after another.
static OPEN_DOCUMENT: std::sync::Mutex<Option<OpenDocument>> = std::sync::Mutex::new(None);

struct OpenDocument {
    path: std::path::PathBuf,
    modified: Option<std::time::SystemTime>,
    size: u64,
    document: PdfDocument,
}

/// The document for `path`, from the cache when it is the same file unchanged, opened otherwise.
fn open_cached(path: &Path) -> Result<(PdfDocument, u32), PlatformError> {
    let meta = std::fs::metadata(path).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok());
    let size = meta.as_ref().map_or(0, |m| m.len());
    if let Ok(cached) = OPEN_DOCUMENT.lock()
        && let Some(open) = cached.as_ref()
        && open.path == path
        && open.size == size
        && open.modified == modified
    {
        let pages = open.document.PageCount()?;
        return Ok((open.document.clone(), pages));
    }
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let pages = document.PageCount()?;
    if let Ok(mut cached) = OPEN_DOCUMENT.lock() {
        *cached = Some(OpenDocument {
            path: path.to_path_buf(),
            modified,
            size,
            document: document.clone(),
        });
    }
    Ok((document, pages))
}

fn render(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    let (document, pages) = open_cached(path)?;
    if pages == 0 {
        return Err(PlatformError::Unsupported);
    }
    let pdf_page = document.GetPage(page.min(pages - 1))?;
    // Size in device-independent pixels, already rotated
    let size = pdf_page.Size()?;
    let (width, height) = fit_page(size.Width, size.Height, max);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(width)?;
    options.SetDestinationHeight(height)?;
    let stream = InMemoryRandomAccessStream::new()?;
    pdf_page
        .RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    let _ = pdf_page.Close();
    let len = u32::try_from(stream.Size()?).map_err(|_too_big| PlatformError::Unsupported)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(len)?.join()?;
    let mut png = vec![0; loaded as usize];
    reader.ReadBytes(&mut png)?;
    let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|e| PlatformError::Io(std::io::Error::other(e)))?
        .into_rgba8();
    Ok(PdfRender {
        pages,
        image: Thumbnail {
            width: decoded.width(),
            height: decoded.height(),
            rgba: decoded.into_raw(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_fit_the_box() {
        // A4 portrait into a wide box: height-bound.
        assert_eq!(fit_page(595., 842., (1000, 500)), (353, 500));
        // Landscape into a tall box: width-bound.
        assert_eq!(fit_page(842., 595., (400, 1000)), (400, 283));
        // Degenerate input still gives a drawable size, capped at the max side.
        assert_eq!(fit_page(0., 0., (0, 0)), (1, 1));
        assert_eq!(fit_page(10., 20., (100_000, 100_000)), (2048, MAX_SIDE));
    }

    /// A minimal two-page PDF with a correct cross-reference table.
    fn tiny_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (ix, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", ix + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// A PDF of `pages` pages, a line of text on each: something to time the renderer on.
    fn text_pdf(pages: usize) -> Vec<u8> {
        let font = 3 + pages * 2;
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i)).collect();
        let mut objects: Vec<String> = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {pages} >>",
                kids.join(" ")
            ),
        ];
        for i in 0..pages {
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 {font} 0 R >> >> /Contents {} 0 R >>",
                3 + pages + i
            ));
        }
        for i in 0..pages {
            let text = format!(
                "BT /F1 24 Tf 72 760 Td (Page {} of the sample) Tj ET",
                i + 1
            );
            objects.push(format!(
                "<< /Length {} >>\nstream\n{text}\nendstream",
                text.len()
            ));
        }
        objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned());
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (ix, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", ix + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// Opening the document alone, the way [`render_page`] does for every page it renders.
    fn open_document(path: &Path) -> Result<u32, PlatformError> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let opened = (|| -> Result<u32, PlatformError> {
            let file =
                StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
            let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
            Ok(document.PageCount()?)
        })();
        if com.is_ok() {
            // SAFETY: pairs with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        opened
    }

    /// Not a check: how long a page render takes, and how much of that is opening the document
    /// again, so the preview's speed can be judged from a build log rather than guessed at.
    /// Prints and never fails: `cargo test -p arke-platform windows::pdf -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement: run with --ignored --nocapture"]
    fn render_speed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twenty pages.pdf");
        std::fs::write(&path, text_pdf(20)).unwrap();
        println!(
            "sample: {} bytes, 20 pages",
            std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
        );
        let started = std::time::Instant::now();
        match open_document(&path) {
            Ok(pages) => println!("open document: {:?} ({pages} pages)", started.elapsed()),
            Err(e) => println!("open document failed: {e}"),
        }
        for page in [0u32, 1, 9, 19] {
            let started = std::time::Instant::now();
            match render_page(&path, page, (760, 1000)) {
                Ok(r) => println!(
                    "page {page}: {:?} at {}x{}",
                    started.elapsed(),
                    r.image.width,
                    r.image.height
                ),
                Err(e) => println!("page {page} failed: {e}"),
            }
        }
        let started = std::time::Instant::now();
        let mut rendered = 0;
        for page in 0..10 {
            if render_page(&path, page, (760, 1000)).is_ok() {
                rendered += 1;
            }
        }
        let elapsed = started.elapsed();
        println!(
            "10 pages: {:?} total, {:?} each ({rendered} rendered)",
            elapsed,
            elapsed / 10
        );
    }

    /// The real Windows renderer, on a file in the temp folder.
    #[test]
    fn renders_pages_with_windows() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("two pages.pdf");
        std::fs::write(&path, tiny_pdf()).unwrap();
        let first = render_page(&path, 0, (400, 400)).unwrap();
        assert_eq!(first.pages, 2);
        assert_eq!((first.image.width, first.image.height), (400, 200));
        assert_eq!(first.image.rgba.len(), 400 * 200 * 4);
        // Blank page: white
        assert_eq!(&first.image.rgba[..4], &[255, 255, 255, 255]);
        let second = render_page(&path, 1, (400, 400)).unwrap();
        assert_eq!((second.image.width, second.image.height), (200, 400));
        // Past the end: the last page
        let past = render_page(&path, 9, (400, 400)).unwrap();
        assert_eq!((past.image.width, past.image.height), (200, 400));
        // Not a PDF: an error, not a panic
        std::fs::write(dir.join("bad.pdf"), b"not a pdf").unwrap();
        assert!(render_page(&dir.join("bad.pdf"), 0, (100, 100)).is_err());
    }
}
