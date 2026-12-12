//! A video's own shape: the width and height of its picture, read from the file's own header. An
//! MP4 or QuickTime file keeps it in its track header (`tkhd`), a few kilobytes into the file, so
//! a folder can be sorted or grouped by which films are tall (a reel) and which are wide without
//! decoding a single frame. What can't be read is `None`.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Bytes looked through: a file written for streaming keeps its track header at the front, and one
/// written by a phone often keeps it at the end, so both ends are read.
const WINDOW: u64 = 64 * 1024;

/// The picture's size, with a quarter-turn turned back so a film held upright reads as tall.
pub fn frame_size(fs: &dyn crate::Fs, path: &Path) -> Option<(u32, u32)> {
    let mut file = fs.open(path).ok()?;
    let len = file.seek(SeekFrom::End(0)).ok()?;
    let window = WINDOW.min(len);
    for from in [0, len.saturating_sub(window)] {
        if file.seek(SeekFrom::Start(from)).is_err() {
            continue;
        }
        let mut buf = vec![0u8; window as usize];
        if file.read_exact(&mut buf).is_err() {
            continue;
        }
        if let Some(size) = scan(&buf) {
            return Some(size);
        }
    }
    None
}

/// The first `tkhd` box in `buf`, as its picture's width and height. The box ends with both as
/// 16.16 fixed point, after a 3x3 matrix that says whether the picture is turned.
fn scan(buf: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0usize;
    while at + 8 <= buf.len() {
        if &buf[at + 4..at + 8] == b"tkhd" {
            let version = *buf.get(at + 8)?;
            // The fields after the version and flags, then the 36-byte matrix.
            let fields = if version == 1 { 32 } else { 20 };
            let matrix = at + 8 + fields + 8 + 2 + 2 + 2 + 2;
            if matrix + 44 > buf.len() {
                return None;
            }
            let fixed = |at: usize| -> i64 {
                let v = u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]);
                i64::from(v) >> 16
            };
            let (a, b, c, d) = (
                fixed(matrix),
                fixed(matrix + 4),
                fixed(matrix + 12),
                fixed(matrix + 16),
            );
            let width = u32::try_from(fixed(matrix + 36)).unwrap_or(0);
            let height = u32::try_from(fixed(matrix + 40)).unwrap_or(0);
            if width == 0 || height == 0 {
                return None;
            }
            // A quarter turn: the picture is stored one way and shown turned, as a phone holds it.
            let quarter = a == 0 && d == 0 && (b != 0 || c != 0);
            return Some(if quarter {
                (height, width)
            } else {
                (width, height)
            });
        }
        at += 1;
    }
    None
}
