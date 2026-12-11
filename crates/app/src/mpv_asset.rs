//! `mpv-2.dll`, the second video engine, downloaded the first time a file needs it.
//!
//! The DLL is big (its own decoders, ffmpeg and the renderers are all inside it), so the build no
//! longer carries it: it would be most of the exe. It is fetched once, from an asset on this
//! project's own release, checked against the SHA-256 pinned here, and kept under
//! `%LOCALAPPDATA%\Arke\mpv\<stamp>\` the way the PDF viewer's files are. Nothing is installed, a
//! machine that never meets a file the media engine refuses never fetches it, and nothing is
//! fetched at startup.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

/// Which DLL this is: a new one is fetched and kept beside the old.
const STAMP: &str = "mpv-20261210";
/// Where the build's copy lives: an asset on this repository's own release, so the app never
/// fetches a third party's file at runtime.
const URL: &str = "https://github.com/ahragab89/Arke/releases/download/mpv-20261210/libmpv-2.zip";
/// The asset's SHA-256. A download that does not hash to this is deleted, never loaded.
const SHA256: &str = "d5d5f189924c61f7ae063fe81852e80b48aeb201b104d2f830038f985b5f47a8";

/// Nothing has been asked for.
const IDLE: u8 = 0;
/// A fetch is running.
const FETCHING: u8 = 1;
/// The DLL is in place.
const READY: u8 = 2;
/// The fetch failed; the text says why.
const FAILED: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(IDLE);
/// Permille of the download done, or `u64::MAX` while the size is unknown.
static PROGRESS: AtomicU64 = AtomicU64::new(0);
static ERROR: Mutex<Option<String>> = Mutex::new(None);

/// What the pane shows while the second engine is on its way.
pub(crate) enum Fetch {
    /// Nothing asked for it.
    Idle,
    /// On its way: permille done, `None` while the size is unknown.
    Fetching(Option<u8>),
    /// It failed: the text to show.
    Failed(String),
}

/// Where the asset is fetched from. A test build may point this elsewhere (`ARKE_MPV_URL`) so the
/// failure the pane shows can be photographed; a release always uses the published asset.
fn url() -> String {
    #[cfg(debug_assertions)]
    if let Some(custom) = std::env::var_os("ARKE_MPV_URL") {
        return custom.to_string_lossy().into_owned();
    }
    URL.to_owned()
}

fn cache_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("Arke").join("mpv").join(STAMP))
}

/// The DLL's path, when it is already here: checked before anything is fetched.
pub(crate) fn dll_path() -> Option<PathBuf> {
    let dir = cache_dir()?;
    let file = dir.join("mpv-2.dll");
    let stamp = dir.join("stamp.txt");
    if file.is_file() && std::fs::read_to_string(&stamp).is_ok_and(|text| text.trim() == STAMP) {
        return Some(file);
    }
    None
}

/// What the fetch is doing, for the pane's line.
pub(crate) fn state() -> Fetch {
    match STATE.load(Ordering::Acquire) {
        FETCHING => {
            let done = PROGRESS.load(Ordering::Relaxed);
            Fetch::Fetching(if done == u64::MAX {
                None
            } else {
                Some(u8::try_from(done / 10).unwrap_or(100))
            })
        }
        FAILED => Fetch::Failed(
            ERROR
                .lock()
                .ok()
                .and_then(|text| text.clone())
                .unwrap_or_else(|| "the extra video component could not be downloaded".to_owned()),
        ),
        _ => Fetch::Idle,
    }
}

/// Whether the DLL is in place now.
pub(crate) fn ready() -> bool {
    STATE.load(Ordering::Acquire) == READY || dll_path().is_some()
}

fn fail(text: String) {
    if let Ok(mut slot) = ERROR.lock() {
        *slot = Some(text);
    }
    STATE.store(FAILED, Ordering::Release);
}

/// Asks for the DLL, once: a file that needs it calls this, and the work happens on a thread of
/// its own so the pane stays responsive while it arrives.
pub(crate) fn request() {
    if STATE
        .compare_exchange(IDLE, FETCHING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    PROGRESS.store(u64::MAX, Ordering::Relaxed);
    crate::platform::spawn_thread("mpv-fetch", fetch);
}

fn fetch() {
    let Some(dir) = cache_dir() else {
        fail("the extra video component has nowhere to be kept".to_owned());
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        fail("the extra video component could not be written to the disk".to_owned());
        return;
    }
    let part = dir.join("libmpv-2.zip.part");
    let mut file = match std::fs::File::create(&part) {
        Ok(file) => file,
        Err(error) => {
            fail(format!("the extra video component could not be saved: {error}"));
            return;
        }
    };
    let mut progress = |done: u64, total: Option<u64>| {
        PROGRESS.store(
            match total {
                Some(total) if total > 0 => done.saturating_mul(1000) / total,
                _ => u64::MAX,
            },
            Ordering::Relaxed,
        );
        true
    };
    let fetched = crate::platform::http::get_resumed_via(&url(), &mut file, &mut progress, None);
    drop(file);
    if let Err(error) = fetched {
        let _ = std::fs::remove_file(&part);
        fail(format!(
            "the extra video component could not be downloaded ({error})"
        ));
        return;
    }
    let bytes = match std::fs::read(&part) {
        Ok(bytes) => bytes,
        Err(error) => {
            fail(format!("the extra video component could not be read: {error}"));
            return;
        }
    };
    let hash: String = {
        use sha2::Digest as _;
        sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    if hash != SHA256 {
        let _ = std::fs::remove_file(&part);
        fail("the extra video component arrived damaged and was deleted".to_owned());
        return;
    }
    let unpacked = unpack(&bytes, &dir);
    let _ = std::fs::remove_file(&part);
    match unpacked {
        Ok(()) => STATE.store(READY, Ordering::Release),
        Err(error) => fail(format!("the extra video component could not be unpacked: {error}")),
    }
}

/// Writes the DLL out of the zip the download carried, beside the file and renamed: a half-written
/// DLL is never loaded.
fn unpack(bytes: &[u8], dir: &std::path::Path) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let mut entry = zip
        .by_name("libmpv-2.dll")
        .map_err(|error| error.to_string())?;
    let part = dir.join("mpv-2.dll.part");
    let mut sink = std::fs::File::create(&part).map_err(|error| error.to_string())?;
    std::io::copy(&mut entry, &mut sink).map_err(|error| error.to_string())?;
    drop(sink);
    std::fs::rename(&part, dir.join("mpv-2.dll")).map_err(|error| error.to_string())?;
    std::fs::write(dir.join("stamp.txt"), STAMP).map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pin_is_a_sha256() {
        // The pin is filled in from the published asset's own hash; a placeholder would make every
        // download fail its check, so the test says so rather than letting it ship.
        assert_eq!(super::SHA256.len(), 64, "the pin is 64 hex digits");
        assert!(
            super::SHA256.chars().all(|c| c.is_ascii_hexdigit()),
            "the pin is hex"
        );
        assert_ne!(
            super::SHA256,
            "0".repeat(64),
            "the pin is the published asset's hash, not the placeholder"
        );
    }
}
