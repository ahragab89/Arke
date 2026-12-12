//! The one place that answers "which window is the pin's document in", so the rest of the app can
//! ask once.
//!
//! There are two roads a pinned document can be read on — Chromium's own viewer, which their
//! project ships and which stays the default, and ours over PDFium (see `engines::pdfium_viewer`) —
//! and everything outside them treats them as one window: the pin places it when its band moves,
//! lets go of it when the pin closes, and asks whether a document is standing in it before it
//! paints the raster it took the document up with.
//!
//! Two rules keep that honest. **Placing and letting go are sent to both roads**, because the
//! setting can change under a document that is already up and the window that is standing must
//! still follow its pin and still go when the pin does; each road ignores an owner it does not
//! have. **Asking is answered by either**, because "is a document standing in this pin's band" is
//! the same question whichever window answers it.

use std::path::Path;

use crate::engines::pdfium_viewer;
use crate::engines::pdf_viewer;
use crate::engines::webview_host::Area;

/// Whether a document in this pin's band is one our own window is drawing.
pub(crate) fn ours_is_up(owner: isize) -> bool {
    pdfium_viewer::is_up_for(owner)
}

/// Whether a document is standing in this pin's band, on either road.
pub(crate) fn is_up_for(owner: isize) -> bool {
    pdf_viewer::is_up_for(owner) || pdfium_viewer::is_up_for(owner)
}

/// Move the document's window to the band the pin now stands in.
pub(crate) fn place(owner: isize, area: Area) {
    pdf_viewer::place(owner, area);
    pdfium_viewer::place(owner, area);
}

/// Let go of the document this pin is showing.
pub(crate) fn close(path: &Path, owner: isize) {
    pdf_viewer::close(path, owner);
    pdfium_viewer::close(path, owner);
}

/// Let go of every document either road is showing.
pub(crate) fn close_all() {
    pdf_viewer::close_all();
    pdfium_viewer::close_all();
}

/// Let go of this pin's document, whichever road it is on.
pub(crate) fn close_the_pin(owner: isize) {
    pdf_viewer::close_the_pin(owner);
    pdfium_viewer::close_for(owner);
}

/// Let go of every pin's document, whichever road each one is on.
pub(crate) fn close_the_pins() {
    pdf_viewer::close_the_pins();
    pdfium_viewer::close_all();
}
