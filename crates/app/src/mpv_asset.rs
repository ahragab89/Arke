//! `mpv-2.dll`, the second video engine, carried inside the exe.
//!
//! The DLL is big (its own decoders, ffmpeg and the renderers are all inside it), so the build
//! stores it compressed and it is written out of the exe on first use, the way the PDF viewer's
//! files are: `%LOCALAPPDATA%\Arke\mpv\<stamp>\mpv-2.dll`. Nothing is installed, and a machine
//! that never meets a file the media engine refuses never pays for it.

use std::io::Cursor;
use std::path::PathBuf;

/// The DLL, deflated as the build shipped it (the Windows workflow fetches it before compiling).
const PACK: &[u8] = include_bytes!("../assets/mpv/libmpv-2.zip");
/// Which DLL this is: a new one in the exe is written out again, beside the old.
const STAMP: &str = "mpv-20261210";

/// The DLL's path, written out of the exe the first time it is asked for.
pub(crate) fn dll_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let dir = PathBuf::from(local).join("Arke").join("mpv").join(STAMP);
    let file = dir.join("mpv-2.dll");
    let stamp = dir.join("stamp.txt");
    if file.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|text| text.trim() == STAMP) {
        return Some(file);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let mut zip = zip::ZipArchive::new(Cursor::new(PACK)).ok()?;
    let mut entry = zip.by_name("libmpv-2.dll").ok()?;
    // Written beside and renamed: a half-written DLL is never loaded.
    let part = dir.join("mpv-2.dll.part");
    let mut sink = std::fs::File::create(&part).ok()?;
    std::io::copy(&mut entry, &mut sink).ok()?;
    drop(sink);
    std::fs::rename(&part, &file).ok()?;
    std::fs::write(&stamp, STAMP).ok()?;
    Some(file)
}
