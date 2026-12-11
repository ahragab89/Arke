# HoverPeek

A standalone hover preview for Windows 10/11. It has no window and no tray icon
until the pointer rests on a file in File Explorer; then a preview appears next
to the pointer, sized to the file, and goes away when the pointer leaves.

Nothing else is involved: it does not need Arke or any other app, and it does
not touch the file you are hovering.

## What it does

- Hover an image: shown at full preview width, no letterboxing.
- Hover a PDF: the page is drawn at A4 proportions and can be paged and zoomed.
- Hover a video: it plays, muted, in a pane whose size is the video's own
  aspect, so there are never black side bars.
- Move the pointer onto the preview: it stays, and stops changing. It does not
  disappear when the pointer crosses it.
- Arrow keys seek inside the video (2 s, or 5 s with Ctrl). The steps are in
  `%LOCALAPPDATA%\HoverPeek\settings.ini`.
- Escape closes the preview. The Pin button keeps it up with no second window.
- For a PDF: Left/Right change page, Ctrl+Plus / Ctrl+Minus zoom, Ctrl+0 resets.

## Engines

| job | engine | why |
|---|---|---|
| video | Media Foundation Source Reader | ships with Windows, hardware decode, first frame straight out |
| video fallback | libmpv (`libmpv-2.dll`) | optional, not shipped: only used for files Media Foundation refuses, loaded at run time, and the preview says so in the pane when the DLL is absent |
| images | WIC | ships with Windows, no size cost |
| PDF | PDFium (`pdfium.dll`) behind a `PdfEngine` seam | BSD licensed; MuPDF would slot in behind the same seam but is AGPL or commercial |
| cache | plain files under `%LOCALAPPDATA%\HoverPeek\cache` | one file per rendered page or thumbnail, keyed by path + modified time + size |
| settings | `%LOCALAPPDATA%\HoverPeek\settings.ini` | human editable |
| log | `%LOCALAPPDATA%\HoverPeek\hoverpeek.log` | rewritten each run |

## Where the speed comes from

Not from the engines alone, from the system around them:

- Engines are created once and reused. One Media Foundation player thread, one
  PDF engine, one WIC factory for the life of the process.
- A file the pointer merely crosses is prepared while the hover is still
  settling: its thumbnail or first page is decoded into the cache before the
  preview is asked for, so the preview that follows is a read.
- Every render is cached by file identity (path + modified time + size), so
  coming back to a file is instant and a changed file can never serve a stale
  picture.
- Frames are decoded at a capped width, not at 4K, because a preview is 720 px
  wide.

## Layout

```
src/main.rs        entry point, --bench mode
src/app.rs         the preview: hover, show, pin, keys, placement
src/shell.rs       what file is under the pointer, asked of the Explorer view
src/hook.rs        low-level mouse and keyboard hooks
src/video/mf.rs    Media Foundation player (thread, frames as images)
src/video/mpv.rs   libmpv fallback (child window, loaded at run time)
src/images.rs      WIC decode
src/pdf.rs         PDFium behind the PdfEngine seam
src/prefetch.rs    warm worker: cache + decode ahead of the hover
src/cache.rs       filesystem cache
src/bench.rs       benchmark harness (--bench)
ui/app.slint       the preview surface
scripts/test-hoverpeek.ps1   unattended test: samples, hovers, screenshots
```

## Build

See `BUILD-AND-TEST.md`.
