//! Video playback through Media Foundation's Source Reader: the primary engine.
//!
//! Frames are decoded to RGB32 and handed to the UI as images, so the preview
//! window needs no Direct3D swap chain and no second surface to keep in sync.
//! Engines are created once and reused across files: the thread below stays
//! alive, only the source reader is replaced.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use windows::core::{GUID, HSTRING, PCWSTR, PROPVARIANT};
use windows::Win32::Media::MediaFoundation::*;

const FIRST_VIDEO_STREAM: u32 = 0xFFFF_FFFC;
const FIRST_AUDIO_STREAM: u32 = 0xFFFF_FFFD;

/// Widest frame we decode to. Bigger only costs memory and copy time.
const TARGET_W: u32 = 720;
const TARGET_H: u32 = 405;

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub timestamp: f64,
}

pub enum Ctl {
    Load(PathBuf),
    Seek(f64),
    Stop,
}

pub struct MfPlayer {
    ctl: Sender<Ctl>,
    frames: Receiver<Frame>,
}

impl MfPlayer {
    pub fn new() -> Option<MfPlayer> {
        unsafe {
            if MFStartup(MF_VERSION, 0).is_err() {
                crate::win::log("MFStartup failed");
                return None;
            }
        }
        let (ctltx, ctlrx) = channel::<Ctl>();
        let (ftx, frx) = channel::<Frame>();
        std::thread::spawn(move || run(ctlrx, ftx));
        Some(MfPlayer { ctl: ctltx, frames: frx })
    }

    pub fn load(&self, path: &Path) {
        let _ = self.ctl.send(Ctl::Load(path.to_path_buf()));
    }

    pub fn seek(&self, seconds: f64) {
        let _ = self.ctl.send(Ctl::Seek(seconds));
    }

    pub fn stop(&self) {
        let _ = self.ctl.send(Ctl::Stop);
    }

    /// Newest frame since the last call; older ones are dropped on purpose.
    pub fn newest(&self) -> Option<Frame> {
        let mut last = None;
        while let Ok(f) = self.frames.try_recv() {
            last = Some(f);
        }
        last
    }

    pub fn pending(&self) -> bool {
        !matches!(self.frames.try_recv(), Err(TryRecvError::Empty))
    }
}

struct Open {
    reader: IMFSourceReader,
    width: u32,
    height: u32,
    stride: i32,
}

fn run(ctl: Receiver<Ctl>, frames: Sender<Frame>) {
    let mut open: Option<Open> = None;
    let mut clock = Instant::now();
    let mut first_ts = 0.0f64;
    let mut seek_at: Option<f64> = None;

    loop {
        // Control first, so a seek or a new file is never stuck behind frames.
        loop {
            match ctl.try_recv() {
                Ok(Ctl::Load(path)) => {
                    open = unsafe { open_file(&path) };
                    clock = Instant::now();
                    first_ts = 0.0;
                    seek_at = None;
                }
                Ok(Ctl::Seek(secs)) => seek_at = Some(secs),
                Ok(Ctl::Stop) => open = None,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        if let Some(secs) = seek_at.take() {
            if let Some(o) = &open {
                let position = PROPVARIANT::from((secs * 10_000_000.0) as i64);
                unsafe { let _ = o.reader.SetCurrentPosition(&GUID::zeroed(), &position); }
                clock = Instant::now();
                first_ts = secs;
            }
        }

        let Some(o) = open.as_ref() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };

        match unsafe { read_frame(o) } {
            Some(mut frame) => {
                if first_ts == 0.0 {
                    first_ts = frame.timestamp;
                }
                // Pace to the sample clock, capped so a preview never spins.
                let due = (frame.timestamp - first_ts).max(0.0);
                let elapsed = clock.elapsed().as_secs_f64();
                if due > elapsed {
                    let wait = (due - elapsed).min(0.05);
                    if wait > 0.001 {
                        std::thread::sleep(Duration::from_secs_f64(wait));
                    }
                }
                frame.timestamp = frame.timestamp.max(0.0);
                if frames.send(frame).is_err() {
                    return;
                }
            }
            None => {
                open = None;
            }
        }
    }
}

unsafe fn open_file(path: &Path) -> Option<Open> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 3).ok()?;
    let attrs = attrs?;
    let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
    let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1);

    let url = HSTRING::from(path.as_os_str());
    let reader = MFCreateSourceReaderFromURL(PCWSTR(url.as_ptr()), &attrs).ok()?;

    let _ = reader.SetStreamSelection(FIRST_AUDIO_STREAM, false);
    let _ = reader.SetStreamSelection(FIRST_VIDEO_STREAM, true);

    // Ask for a capped RGB32 frame; if the file cannot be scaled on the way
    // out, ask for its native size instead.
    let mut wanted = false;
    if let Ok(mt) = make_output_type(TARGET_W, TARGET_H) {
        if reader.SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &mt).is_ok() {
            wanted = true;
        }
    }
    if !wanted {
        let mt = make_output_type(0, 0).ok()?;
        reader.SetCurrentMediaType(FIRST_VIDEO_STREAM, None, &mt).ok()?;
    }

    let current = reader.GetCurrentMediaType(FIRST_VIDEO_STREAM).ok()?;
    let packed = current.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
    let width = (packed >> 32) as u32;
    let height = (packed & 0xFFFF_FFFF) as u32;
    if width == 0 || height == 0 {
        return None;
    }
    let stride = current
        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
        .map(|s| s as i32)
        .unwrap_or((width * 4) as i32);

    Some(Open { reader, width, height, stride })
}

unsafe fn make_output_type(w: u32, h: u32) -> windows::core::Result<IMFMediaType> {
    let mt = MFCreateMediaType()?;
    mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    if w > 0 && h > 0 {
        let packed = ((w as u64) << 32) | (h as u64);
        let _ = mt.SetUINT64(&MF_MT_FRAME_SIZE, packed);
    }
    Ok(mt)
}

unsafe fn read_frame(o: &Open) -> Option<Frame> {
    let mut stream = 0u32;
    let mut flags = 0u32;
    let mut ts = 0i64;
    let mut sample: Option<IMFSample> = None;
    o.reader
        .ReadSample(
            FIRST_VIDEO_STREAM,
            0,
            Some(&mut stream),
            Some(&mut flags),
            Some(&mut ts),
            Some(&mut sample),
        )
        .ok()?;
    if flags & 0x2 != 0 {
        return None;
    }
    let sample = sample?;
    let buffer = sample.ConvertToContiguousBuffer().ok()?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    buffer.Lock(&mut ptr, None, Some(&mut len)).ok()?;

    let w = o.width as usize;
    let h = o.height as usize;
    let mut rgba = vec![0u8; w * h * 4];
    let stride = o.stride as isize;
    let row_bytes = w * 4;
    for y in 0..h {
        let src_y = if stride < 0 { h - 1 - y } else { y };
        let src_off = src_y as isize * stride.abs() as isize;
        let src = std::slice::from_raw_parts(ptr.offset(src_off), row_bytes);
        let dst = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
        dst.copy_from_slice(src);
    }
    let _ = buffer.Unlock();
    // MF RGB32 is BGRA in memory.
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(Frame {
        width: o.width,
        height: o.height,
        rgba,
        timestamp: ts as f64 / 10_000_000.0,
    })
}
