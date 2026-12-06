//! Archive folders: a `.zip` opened like a folder, so `C:\photos.zip\2024\beach.jpg` lists, sorts
//! and previews as if it were a folder on disk.
//!
//! [`ArchiveFs`] wraps the real file system. A path that goes through an archive file is answered
//! from the archive's own directory: its listing, the size and name of each item, and the bytes of
//! one item when a preview or an "open with" asks for them. Everything else goes straight through
//! to the wrapped file system, so the cost of this layer is one name check per path component
//! (an archive extension) and, only for those, one stat.
//!
//! Only zip is read as a folder. Other kinds (7z, rar, tar) stay plain files that preview as they
//! do today: a folder that opens and then refuses its own contents would be worse than a file that
//! never claimed to be one.

use std::collections::HashMap;
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::archive::{self, ArchiveKind};
use crate::entry::{Entry, EntryKind};
use crate::fs::{DirIter, Fs, WatchCallback};

/// Most items one archive folder lists. Past that the folder stops, as an archive's own preview
/// does, rather than reading a huge archive into memory for a folder nobody scrolls to the end of.
const LIST_MAX: usize = 20_000;

/// Archive folders over another file system: the local one, under [`crate::RealFs`].
pub struct ArchiveFs<F> {
    inner: F,
    /// Whether a path with an archive's name is really an archive file. Asked once per path, so a
    /// folder of a thousand zips stats each once, not on every listing.
    kinds: Mutex<HashMap<PathBuf, Option<ArchiveKind>>>,
    /// Each archive's items, kept while the archive file is the same size and modified time.
    listings: Mutex<HashMap<PathBuf, Cached>>,
}

/// One archive's items as last read, and what the archive looked like then.
#[derive(Clone)]
struct Cached {
    /// The archive's size and modified time when its items were read.
    stamp: (u64, Option<std::time::SystemTime>),
    items: Arc<Vec<crate::archive::ArchiveItem>>,
}

impl<F> ArchiveFs<F> {
    /// Wraps `inner`: archive paths are answered from the archive, everything else by `inner`.
    pub fn new(inner: F) -> Self {
        Self {
            inner,
            kinds: Mutex::new(HashMap::new()),
            listings: Mutex::new(HashMap::new()),
        }
    }
}

/// A path that goes into an archive: the archive file, the path inside it (`/`-separated, empty
/// for the archive itself) and the kind.
struct Inside {
    archive: PathBuf,
    inner: String,
    kind: ArchiveKind,
}

impl<F: Fs> ArchiveFs<F> {
    /// Where `path` goes into an archive, when it does. A component counts only if its name has an
    /// archive's extension and the file system says a file is there, so a folder that merely ends
    /// in `.zip` is left alone.
    fn inside(&self, path: &Path) -> Option<Inside> {
        let parts: Vec<Component<'_>> = path.components().collect();
        let mut prefix = PathBuf::new();
        for (ix, part) in parts.iter().enumerate() {
            prefix.push(part.as_os_str());
            let Some(name) = prefix.file_name() else {
                continue;
            };
            if archive::archive_kind(&name.to_string_lossy()).is_none() {
                continue;
            }
            let Some(kind) = self.archive_kind(&prefix) else {
                continue;
            };
            let mut inner = String::new();
            for part in &parts[ix + 1..] {
                let Component::Normal(part) = part else {
                    return None;
                };
                if !inner.is_empty() {
                    inner.push('/');
                }
                inner.push_str(&part.to_string_lossy());
            }
            return Some(Inside {
                archive: prefix,
                inner,
                kind,
            });
        }
        None
    }

    /// The archive kind of `path`, when a file is there and its name says so. Cached. Only zip:
    /// the other kinds list, but their members cannot be read yet, and a folder that opens and
    /// then refuses its own contents is worse than a file that never claimed to be one.
    fn archive_kind(&self, path: &Path) -> Option<ArchiveKind> {
        if let Some(known) = self.kinds.lock().ok().and_then(|k| k.get(path).copied()) {
            return known;
        }
        let name = path.file_name()?.to_string_lossy().into_owned();
        let kind = archive::archive_kind(&name)
            .filter(|kind| *kind == ArchiveKind::Zip)
            .filter(|_| {
                self.inner
                    .stat(path)
                    .is_ok_and(|entry| entry.kind == EntryKind::File)
            });
        if let Ok(mut kinds) = self.kinds.lock() {
            kinds.insert(path.to_path_buf(), kind);
        }
        kind
    }

    /// The archive's items in tree order, from the cache while the archive file is the same size
    /// and modified time. Reading a zip's directory is cheap, but a folder is listed, sorted and
    /// re-listed as it changes, and a big archive's directory is not free.
    fn items(&self, inside: &Inside) -> io::Result<Arc<Vec<crate::archive::ArchiveItem>>> {
        let file = self.inner.stat(&inside.archive)?;
        let stamp = (file.size, file.modified);
        if let Some(cached) = self
            .listings
            .lock()
            .ok()
            .and_then(|l| l.get(&inside.archive).cloned())
            && cached.stamp == stamp
        {
            return Ok(cached.items);
        }
        let listing = archive::list_path(inside.kind, &inside.archive, LIST_MAX, &legacy_name)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?
            .into_tree_order();
        let items = Arc::new(listing.items);
        if let Ok(mut listings) = self.listings.lock() {
            listings.insert(
                inside.archive.clone(),
                Cached {
                    stamp,
                    items: Arc::clone(&items),
                },
            );
        }
        Ok(items)
    }

    /// The archive's items directly inside `inner`, as entries of that folder.
    fn listing(&self, inside: &Inside) -> io::Result<Vec<Entry>> {
        let items = self.items(inside)?;
        let mut seen: Vec<Entry> = Vec::new();
        for item in items.iter() {
            let Some(name) = direct_child(&item.path, &inside.inner) else {
                continue;
            };
            if seen.iter().any(|e| &*e.name == name) {
                continue;
            }
            let kind = if item.is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            seen.push(Entry::new(name.to_owned(), kind, item.size, None, 0));
        }
        Ok(seen)
    }

    /// One item of the archive, by its path inside it.
    fn item(&self, inside: &Inside) -> Option<Entry> {
        let items = self.items(inside).ok()?;
        let item = items.iter().find(|item| item.path == inside.inner)?;
        let name = inside.inner.rsplit('/').next().unwrap_or(&inside.inner);
        Some(Entry::new(
            name.to_owned(),
            if item.is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            item.size,
            None,
            0,
        ))
    }

    /// The bytes of one item in the archive.
    fn member(&self, inside: &Inside, max: u64) -> io::Result<Vec<u8>> {
        match inside.kind {
            ArchiveKind::Zip => {
                let file = std::fs::File::open(&inside.archive)?;
                let mut zip = zip::ZipArchive::new(BufReader::new(file))
                    .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
                let mut entry = zip
                    .by_name(&inside.inner)
                    .map_err(|err| io::Error::new(io::ErrorKind::NotFound, err.to_string()))?;
                let size = entry.size();
                if size > max {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{} is {size} bytes, over the {max} read", inside.inner),
                    ));
                }
                let mut bytes = Vec::with_capacity(size as usize);
                entry.read_to_end(&mut bytes)?;
                Ok(bytes)
            }
            other => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("{other:?} archives cannot be opened as folders yet"),
            )),
        }
    }
}

/// Where `path` goes into an archive, by its name alone: the archive file and the path inside it
/// (`/`-separated, empty for the archive itself). `None` when no component is named like an
/// archive. The app uses this to open or extract an item without asking the file system first;
/// [`ArchiveFs`] itself also checks that a file is really there.
pub fn split(path: &Path) -> Option<(PathBuf, String)> {
    let parts: Vec<Component<'_>> = path.components().collect();
    let mut prefix = PathBuf::new();
    for (ix, part) in parts.iter().enumerate() {
        prefix.push(part.as_os_str());
        // The root of an absolute path has no name; only a named component can be an archive.
        let Some(name) = prefix.file_name() else {
            continue;
        };
        if archive::archive_kind(&name.to_string_lossy()).is_none() {
            continue;
        }
        let mut inner = String::new();
        for part in &parts[ix + 1..] {
            let Component::Normal(part) = part else {
                return None;
            };
            if !inner.is_empty() {
                inner.push('/');
            }
            inner.push_str(&part.to_string_lossy());
        }
        return Some((prefix, inner));
    }
    None
}

/// Writes one item of an archive into `dest` (a file the caller owns), returning how many bytes it
/// wrote. Used to open an item with its own program, which needs a real file on disk.
pub fn extract_member(archive: &Path, inner: &str, dest: &Path) -> io::Result<u64> {
    let kind = archive::archive_kind(&archive.file_name().unwrap_or_default().to_string_lossy())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not an archive"))?;
    match kind {
        ArchiveKind::Zip => {
            let file = std::fs::File::open(archive)?;
            let mut zip = zip::ZipArchive::new(BufReader::new(file))
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
            let mut entry = zip
                .by_name(inner)
                .map_err(|err| io::Error::new(io::ErrorKind::NotFound, err.to_string()))?;
            if let Some(parent) = dest.parent() {
                make_room(dest);
                std::fs::create_dir_all(parent)?;
            }
            let mut out = std::fs::File::create(dest)?;
            io::copy(&mut entry, &mut out)
        }
        other => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{other:?} archives cannot be opened as folders yet"),
        )),
    }
}

/// A folder under the temp directory where items picked inside archives are written out, for the
/// shell: the clipboard and a drag to another program both take real files, not archive paths.
/// Named after the archive and what it looked like when its items were written, so a changed
/// archive gets a fresh folder and an unchanged one is written once.
pub fn out_folder(archive: &Path) -> PathBuf {
    let stamp = std::fs::metadata(archive).ok().map_or(0, |meta| {
        meta.modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs())
    });
    let name = archive.file_stem().map_or_else(
        || "archive".into(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    std::env::temp_dir()
        .join("arke-archive-out")
        .join(format!("{name}-{stamp}"))
}

/// Real files for items picked inside an archive, so a program can take them: copying to the
/// clipboard and dragging out both hand over paths. Each comes back under [`out_folder`] keeping
/// the path it had inside the archive. One file is read on its own; a folder, or a name the archive
/// does not hold as a file, writes the whole archive out once however many of its items are wanted.
/// Paths that are not inside an archive come back as they are.
pub fn materialize(paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::with_capacity(paths.len());
    let mut whole: HashMap<PathBuf, PathBuf> = HashMap::new();
    for path in paths {
        let Some((archive, inner)) = split(path) else {
            out.push(path.clone());
            continue;
        };
        if inner.is_empty() {
            out.push(path.clone());
            continue;
        }
        if let Some(root) = whole.get(&archive) {
            out.push(root.join(&inner));
            continue;
        }
        let root = out_folder(&archive);
        let single = root.join(&inner);
        if is_folder(&archive, &inner) {
            make_room(&root.join(&inner));
            extract_whole(&archive, &root)?;
            let target = root.join(&inner);
            if !target.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{inner} is not in {}", archive.display()),
                ));
            }
            whole.insert(archive, root);
            out.push(target);
            continue;
        }
        match extract_member(&archive, &inner, &single) {
            Ok(_) => out.push(single),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                extract_whole(&archive, &root)?;
                let target = root.join(&inner);
                if !target.exists() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("{inner} is not in {}", archive.display()),
                    ));
                }
                whole.insert(archive, root);
                out.push(target);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(out)
}

/// Makes room for `dest`: a file left where one of its folders has to go is removed, so an item
/// that used to be written as a file and is now a folder (or the other way round) still comes out.
fn make_room(dest: &Path) {
    if dest.exists() && !dest.is_dir() {
        let _ = std::fs::remove_file(dest);
    }
    let mut at = dest.parent();
    while let Some(dir) = at {
        if dir.exists() && !dir.is_dir() {
            let _ = std::fs::remove_file(dir);
        }
        at = dir.parent();
    }
}

/// Whether `inner` is a folder in the archive. A zip may hold a folder's own entry, or only the
/// items under it, so a name that no entry has is not a folder here unless a folder entry says so.
fn is_folder(archive: &Path, inner: &str) -> bool {
    let Ok(file) = std::fs::File::open(archive) else {
        return false;
    };
    let Ok(mut zip) = zip::ZipArchive::new(BufReader::new(file)) else {
        return false;
    };
    zip.by_name(inner).is_ok_and(|entry| entry.is_dir())
}

/// Every item of an archive into `root`, on this thread and with no progress: a program is waiting
/// for the files. The archive's own extractor does it, so names are made safe the same way.
fn extract_whole(archive: &Path, root: &Path) -> io::Result<()> {
    let cancel = AtomicBool::new(false);
    let progress = |_: archive::ExtractProgress| {};
    archive::extract(
        archive,
        root,
        ArchiveKind::Zip,
        &archive::ExtractOptions {
            cancel: &cancel,
            progress: &progress,
            decode_legacy: &legacy_name,
            password: None,
            workers: 1,
        },
    )
    .map(|_| ())
    .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))
}

/// The name of `path` when it is directly inside `inner` (an archive path, `/`-separated, empty
/// for the archive's own folder).
fn direct_child<'a>(path: &'a str, inner: &str) -> Option<&'a str> {
    let rest = if inner.is_empty() {
        path
    } else {
        path.strip_prefix(inner)?.strip_prefix('/')?
    };
    (!rest.is_empty() && !rest.contains('/')).then_some(rest)
}

/// Archive names are stored in the archive's own encoding; the ones that are not UTF-8 are read
/// as bytes, as the archive preview does.
fn legacy_name(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).into_owned()
}

impl<F: Fs> Fs for ArchiveFs<F> {
    fn read_dir(&self, path: &Path) -> io::Result<DirIter> {
        match self.inside(path) {
            Some(inside) => {
                let entries = self.listing(&inside)?;
                Ok(Box::new(entries.into_iter().map(Ok)))
            }
            None => self.inner.read_dir(path),
        }
    }

    fn stat(&self, path: &Path) -> io::Result<Entry> {
        // The archive itself is a file, with its own size and icon: only what is inside it is
        // answered from the archive.
        match self.inside(path).filter(|inside| !inside.inner.is_empty()) {
            Some(inside) => self
                .item(&inside)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, path.display().to_string())),
            None => self.inner.stat(path),
        }
    }

    fn watch(&self, path: &Path, on_event: WatchCallback) -> io::Result<Box<dyn Send>> {
        match self.inside(path).filter(|inside| !inside.inner.is_empty()) {
            // Nothing to watch: the archive is one file, and its contents change only when it is
            // written whole. Relisting on F5 shows what is there.
            Some(_) => Ok(Box::new(())),
            None => self.inner.watch(path, on_event),
        }
    }

    fn read(&self, path: &Path, max_len: u64) -> io::Result<Vec<u8>> {
        match self.inside(path).filter(|inside| !inside.inner.is_empty()) {
            Some(inside) => self.member(&inside, max_len),
            None => self.inner.read(path, max_len),
        }
    }

    fn read_head(&self, path: &Path, len: u64) -> io::Result<Vec<u8>> {
        match self.inside(path).filter(|inside| !inside.inner.is_empty()) {
            Some(inside) => {
                let mut bytes = self.member(&inside, u64::MAX)?;
                bytes.truncate(len as usize);
                Ok(bytes)
            }
            None => self.inner.read_head(path, len),
        }
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn crate::fs::ReadSeek>> {
        match self.inside(path).filter(|inside| !inside.inner.is_empty()) {
            Some(inside) => {
                let bytes = self.member(&inside, crate::fs::OPEN_IN_MEMORY_MAX)?;
                Ok(Box::new(io::Cursor::new(bytes)))
            }
            None => self.inner.open(path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::RealFs;
    use std::io::Write as _;

    /// A zip with `photos/` holding one picture and one file at its root.
    fn make_zip(dir: &Path) -> PathBuf {
        let path = dir.join("album.zip");
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let stored = zip::write::SimpleFileOptions::default();
        zip.add_directory("photos/", stored).unwrap();
        zip.start_file("photos/beach.jpg", stored).unwrap();
        zip.write_all(b"jpeg bytes").unwrap();
        zip.start_file("photos/2024/", stored).unwrap();
        zip.start_file("notes.txt", stored).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.finish().unwrap();
        path
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arke-archive-fs-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_zip_lists_its_items_like_a_folder() {
        let dir = scratch("list");
        let zip = make_zip(&dir);
        let fs = ArchiveFs::new(RealFs);

        let names: Vec<String> = fs
            .read_dir(&zip)
            .unwrap()
            .map(|e| e.unwrap().name.to_string())
            .collect();
        assert_eq!(names, ["photos", "notes.txt"]);

        let inside = zip.join("photos");
        let names: Vec<String> = fs
            .read_dir(&inside)
            .unwrap()
            .map(|e| e.unwrap().name.to_string())
            .collect();
        assert!(names.contains(&"beach.jpg".to_owned()));
        assert!(names.contains(&"2024".to_owned()));
    }

    #[test]
    fn the_archive_itself_is_still_a_file() {
        let dir = scratch("file");
        let zip = make_zip(&dir);
        let fs = ArchiveFs::new(RealFs);
        let entry = fs.stat(&zip).unwrap();
        assert_eq!(entry.kind, EntryKind::File);
        assert!(entry.size > 0);
    }

    #[test]
    fn an_item_inside_reads_and_stats() {
        let dir = scratch("read");
        let zip = make_zip(&dir);
        let fs = ArchiveFs::new(RealFs);
        let picture = zip.join("photos").join("beach.jpg");
        assert_eq!(fs.read(&picture, 1024).unwrap(), b"jpeg bytes");
        assert_eq!(fs.stat(&picture).unwrap().kind, EntryKind::File);
        assert_eq!(fs.stat(&picture).unwrap().size, 10);
        assert_eq!(fs.stat(&zip.join("photos")).unwrap().kind, EntryKind::Dir);
        assert!(fs.stat(&zip.join("missing.txt")).is_err());
    }

    #[test]
    fn split_finds_the_archive_and_what_is_inside() {
        let path = Path::new("C:\\photos.zip").join("2024").join("beach.jpg");
        let (archive, inner) = split(&path).unwrap();
        assert_eq!(archive, Path::new("C:\\photos.zip"));
        assert_eq!(inner, "2024/beach.jpg");
        let (archive, inner) = split(Path::new("C:\\photos.zip")).unwrap();
        assert_eq!(archive, Path::new("C:\\photos.zip"));
        assert!(inner.is_empty());
        assert!(split(&Path::new("C:\\photos").join("a.jpg")).is_none());
    }

    #[test]
    fn split_reads_an_absolute_path() {
        // The app's paths start at the root, which has no name of its own.
        let path = std::env::temp_dir()
            .join("photos.zip")
            .join("2024")
            .join("beach.jpg");
        let (archive, inner) = split(&path).unwrap();
        assert_eq!(archive, std::env::temp_dir().join("photos.zip"));
        assert_eq!(inner, "2024/beach.jpg");
    }

    #[test]
    fn an_item_extracts_to_a_real_file() {
        let dir = scratch("extract");
        let zip = make_zip(&dir);
        let out = dir.join("out").join("beach.jpg");
        let written = extract_member(&zip, "photos/beach.jpg", &out).unwrap();
        assert_eq!(written, 10);
        assert_eq!(std::fs::read(&out).unwrap(), b"jpeg bytes");
        assert!(extract_member(&zip, "photos/missing.jpg", &out).is_err());
    }

    #[test]
    fn items_picked_inside_come_out_as_real_files() {
        let dir = scratch("materialize");
        let zip = make_zip(&dir);
        // One file: read on its own, under the path it has in the archive.
        let one = materialize(&[zip.join("photos").join("beach.jpg")]).unwrap();
        assert_eq!(std::fs::read(&one[0]).unwrap(), b"jpeg bytes");
        assert!(one[0].ends_with(Path::new("photos").join("beach.jpg")));
        // A folder: the archive is written out, and the folder is there with what is under it.
        let folder = materialize(&[zip.join("photos")]).unwrap();
        assert!(folder[0].is_dir());
        assert_eq!(
            std::fs::read(folder[0].join("beach.jpg")).unwrap(),
            b"jpeg bytes"
        );
        assert!(folder[0].join("2024").is_dir());
        // A path outside any archive is handed back untouched.
        let plain = dir.join("plain.txt");
        assert_eq!(materialize(&[plain.clone()]).unwrap(), [plain]);
    }

    #[test]
    fn only_zip_opens_as_a_folder() {
        let dir = scratch("only-zip");
        let tar = dir.join("bundle.tar");
        std::fs::write(&tar, b"not really a tar").unwrap();
        let fs = ArchiveFs::new(RealFs);
        // A plain file: the listing fails the way it would for any file, and it stats as a file.
        assert!(fs.read_dir(&tar).is_err());
        assert_eq!(fs.stat(&tar).unwrap().kind, EntryKind::File);
    }

    #[test]
    fn a_plain_folder_is_left_alone() {
        let dir = scratch("plain");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let fs = ArchiveFs::new(RealFs);
        let names: Vec<String> = fs
            .read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().name.to_string())
            .collect();
        assert_eq!(names, ["a.txt"]);
    }

    #[test]
    fn a_folder_named_like_a_zip_is_a_folder() {
        let dir = scratch("lookalike");
        std::fs::create_dir_all(dir.join("notreally.zip")).unwrap();
        let fs = ArchiveFs::new(RealFs);
        assert!(
            fs.read_dir(&dir.join("notreally.zip"))
                .unwrap()
                .next()
                .is_none()
        );
    }
}
