//! Filesystem cache.
//!
//! One file per cached render, named by a hash of the source path, its
//! modification time and size, plus a tag for what was rendered (an image
//! thumbnail, a video frame, a PDF page at a given width). A stale entry can
//! never be hit, because the modified time is part of the name.

use std::path::{Path, PathBuf};

pub struct Cache {
    dir: PathBuf,
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

impl Cache {
    pub fn new(dir: PathBuf) -> Cache {
        let _ = std::fs::create_dir_all(&dir);
        Cache { dir }
    }

    fn key(&self, path: &Path, tag: &str) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let raw = format!("{}|{}|{}|{}", tag, path.display(), mtime, meta.len());
        Some(format!("{:016x}", fnv(&raw)))
    }

    /// Cached render as (width, height, rgba bytes).
    pub fn get(&self, path: &Path, tag: &str) -> Option<(u32, u32, Vec<u8>)> {
        let key = self.key(path, tag)?;
        let data = std::fs::read(self.dir.join(key)).ok()?;
        if data.len() < 8 {
            return None;
        }
        let w = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        let h = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
        let pixels = data[8..].to_vec();
        if pixels.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        Some((w, h, pixels))
    }

    pub fn put(&self, path: &Path, tag: &str, w: u32, h: u32, rgba: &[u8]) {
        let Some(key) = self.key(path, tag) else { return };
        let mut out = Vec::with_capacity(rgba.len() + 8);
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(rgba);
        let _ = std::fs::write(self.dir.join(key), out);
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}
