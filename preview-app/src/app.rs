//! The preview itself: what is under the pointer, what it becomes, where it
//! sits, and what the keys and the pin do.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hook::{self, KeyEvent, VK_ESCAPE, VK_LEFT, VK_MINUS, VK_PLUS, VK_RIGHT, VK_ZERO};
use crate::prefetch::{Job, Kind, Worker};
use crate::shell;
use crate::video::mf::{Frame, MfPlayer};
use crate::video::mpv::Mpv;
use crate::win;

slint::include_modules!();

/// Height of the slim top bar that carries the pin.
const BAR: i32 = 28;
/// How often the pointer is asked what it is over.
const PROBE: Duration = Duration::from_millis(90);
/// How long the preview waits after the pointer leaves the item.
const HIDE_AFTER: Duration = Duration::from_millis(320);
/// If Media Foundation has not produced a frame by then, fall back to libmpv.
const MF_PATIENCE: Duration = Duration::from_millis(1200);

pub fn classify(p: &Path) -> Kind {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "ico" | "heic"
        | "heif" | "avif" | "jxl" => Kind::Image,
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" | "flv"
        | "3gp" => Kind::Video,
        "pdf" => Kind::Pdf,
        _ => Kind::Other,
    }
}

struct Settings {
    seek_plain: f64,
    seek_ctrl: f64,
    width: u32,
}

impl Settings {
    fn load() -> Settings {
        let mut s = Settings { seek_plain: 2.0, seek_ctrl: 5.0, width: 720 };
        let path = win::data_dir().join("settings.ini");
        if !path.exists() {
            let _ = std::fs::write(
                &path,
                "# HoverPeek settings\n\
                 # arrow seek step in a video, seconds\n\
                 seek_plain=2.0\n\
                 # arrow seek step while Ctrl is held, seconds\n\
                 seek_ctrl=5.0\n\
                 # preview width in pixels\n\
                 width=720\n",
            );
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else { continue };
                match k.trim() {
                    "seek_plain" => {
                        if let Ok(x) = v.trim().parse() {
                            s.seek_plain = x;
                        }
                    }
                    "seek_ctrl" => {
                        if let Ok(x) = v.trim().parse() {
                            s.seek_ctrl = x;
                        }
                    }
                    "width" => {
                        if let Ok(x) = v.trim().parse::<u32>() {
                            s.width = x.clamp(240, 1600);
                        }
                    }
                    _ => {}
                }
            }
        }
        s
    }
}

struct App {
    ui: AppWindow,
    hwnd: HWND,
    child: Option<HWND>,
    mpv: Option<Mpv>,
    mf: Option<MfPlayer>,
    worker: Worker,
    keys: Receiver<KeyEvent>,
    settings: Settings,
    current: Option<PathBuf>,
    kind: Kind,
    gen: u64,
    pinned: bool,
    shown: bool,
    by_mpv: bool,
    mf_seen: bool,
    engine_failed: bool,
    video_started: Instant,
    size: (i32, i32),
    page: usize,
    pages: usize,
    zoom: f32,
    last_probe: Instant,
    last_seen: Instant,
    /// What the last probe made of the pointer. Logged only when it changes, so the log says why
    /// no card came up without a line for every probe.
    note: String,
    prefetch_target: Option<PathBuf>,
    seek_text_until: Option<Instant>,
    mpv_dll: PathBuf,
    pdfium_dll: PathBuf,
}

impl App {
    fn new(
        ui: AppWindow,
        hwnd: HWND,
        worker: Worker,
        keys: Receiver<KeyEvent>,
        mpv_dll: PathBuf,
        pdfium_dll: PathBuf,
    ) -> App {
        App {
            ui,
            hwnd,
            child: None,
            mpv: None,
            mf: None,
            worker,
            keys,
            settings: Settings::load(),
            current: None,
            kind: Kind::Other,
            gen: 0,
            pinned: false,
            shown: false,
            by_mpv: false,
            mf_seen: false,
            engine_failed: false,
            video_started: Instant::now(),
            size: (720, 432),
            page: 0,
            pages: 0,
            zoom: 1.0,
            last_probe: Instant::now() - PROBE,
            last_seen: Instant::now(),
            note: String::new(),
            prefetch_target: None,
            seek_text_until: None,
            mpv_dll,
            pdfium_dll,
        }
    }

    fn tick(&mut self) {
        while let Ok(k) = self.keys.try_recv() {
            self.on_key(k);
        }

        while let Some(d) = self.worker.poll() {
            if d.gen == self.gen {
                self.pages = d.pages;
                self.page = d.page;
                let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(d.width, d.height);
                buffer.make_mut_bytes().copy_from_slice(&d.rgba);
                self.ui.set_page_image(Image::from_rgba8(buffer));
                self.ui.set_has_image(true);
                self.resize(d.width as i32, d.height as i32);
            }
        }

        if self.kind == Kind::Video {
            let frame: Option<Frame> = self.mf.as_ref().and_then(|m| m.newest());
            if let Some(f) = frame {
                self.mf_seen = true;
                let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(f.width, f.height);
                buffer.make_mut_bytes().copy_from_slice(&f.rgba);
                self.ui.set_page_image(Image::from_rgba8(buffer));
                self.ui.set_has_image(true);
                self.resize(f.width as i32, f.height as i32);
            }
            if !self.mf_seen
                && !self.by_mpv
                && !self.engine_failed
                && self.video_started.elapsed() > MF_PATIENCE
                && self.current.is_some()
            {
                // Media Foundation will not play this one. Hand it to libmpv if
                // that DLL is on disk; if it is not, say so in the pane instead
                // of leaving an empty rectangle.
                win::log("MF produced no frame; trying libmpv");
                self.start_mpv();
                if !self.by_mpv {
                    self.engine_failed = true;
                    if let Some(mf) = &self.mf {
                        mf.stop();
                    }
                    self.ui.set_message(
                        "Media Foundation cannot play this file. libmpv-2.dll is not in the app folder, so the fallback engine is not available."
                            .into(),
                    );
                }
            }
            if self.by_mpv {
                if let Some((w, h)) = self.mpv.as_ref().and_then(|m| m.video_size()) {
                    if (w as i32, h as i32) != self.size {
                        self.resize(w as i32, h as i32);
                        self.move_child();
                    }
                }
            }
        }

        if let Some(until) = self.seek_text_until {
            if Instant::now() > until {
                self.ui.set_seek_text("".into());
                self.seek_text_until = None;
            }
        }

        let Some((px, py)) = hook::last_point() else {
            self.note("the mouse hook has not reported a pointer yet".to_string());
            return;
        };
        let point = windows::Win32::Foundation::POINT { x: px, y: py };
        let rect = win::window_rect(self.hwnd);
        let over = self.shown && win::in_rect(&rect, point);
        hook::set_keys_active(over);

        if over {
            // The pointer is on the preview: it stays exactly as it is.
            self.last_seen = Instant::now();
            return;
        }

        if self.last_probe.elapsed() < PROBE {
            return;
        }
        self.last_probe = Instant::now();

        match shell::probe(point) {
            Ok(path) => {
                self.last_seen = Instant::now();
                if Some(&path) == self.current.as_ref() {
                    self.note(format!("showing {} already", path.display()));
                } else if self.pinned {
                    // Pinned keeps what it has; only warm the next one.
                    self.note(format!("pinned: warming {}", path.display()));
                    self.prefetch(&path);
                } else if classify(&path) == Kind::Other {
                    self.note(format!("not a kind this previews: {}", path.display()));
                } else {
                    self.note(format!("pointer on {}", path.display()));
                    self.show_for(path);
                }
            }
            Err(why) => {
                self.note(why.describe());
                if !self.pinned && self.shown && self.last_seen.elapsed() > HIDE_AFTER {
                    win::log("hide: the pointer left the item");
                    self.hide();
                }
            }
        }
    }

    /// Says what the probe made of the pointer: once per change, so a run that raises no card
    /// carries the step that said no without a line per probe.
    fn note(&mut self, why: String) {
        if self.note == why {
            return;
        }
        win::log(&format!("probe: {why}"));
        self.note = why;
    }

    /// Prepare a file while the pointer is still moving onto it.
    fn prefetch(&mut self, path: &Path) {
        if self.prefetch_target.as_deref() == Some(path) {
            return;
        }
        self.prefetch_target = Some(path.to_path_buf());
        let kind = classify(path);
        if matches!(kind, Kind::Image | Kind::Pdf) {
            self.worker.submit(Job {
                gen: u64::MAX,
                path: path.to_path_buf(),
                kind,
                width: (self.settings.width as f32 * self.zoom) as u32,
                page: 0,
                prefetch: true,
            });
        }
    }

    fn show_for(&mut self, path: PathBuf) {
        let kind = classify(&path);
        if kind == Kind::Other {
            return;
        }
        win::log(&format!("show: {} as {kind:?}", path.display()));
        self.current = Some(path.clone());
        self.kind = kind;
        self.gen = self.gen.wrapping_add(1);
        self.page = 0;
        self.pages = 0;
        self.zoom = 1.0;
        self.prefetch_target = None;
        self.ui.set_seek_text("".into());
        self.ui.set_message("".into());
        self.seek_text_until = None;
        self.engine_failed = false;

        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        self.ui.set_info_text(name.into());

        match kind {
            Kind::Image => {
                self.stop_video();
                self.ui.set_video_mode(false);
                self.ui.set_has_image(false);
                self.resize(self.settings.width as i32, (self.settings.width as f64 * 0.72) as i32);
                self.worker.submit(Job {
                    gen: self.gen,
                    path,
                    kind,
                    width: self.settings.width,
                    page: 0,
                    prefetch: false,
                });
            }
            Kind::Pdf => {
                self.stop_video();
                self.ui.set_video_mode(false);
                self.ui.set_has_image(false);
                // A4 portrait by default: 210 x 297 mm.
                let w = self.settings.width as i32;
                self.resize(w, (w as f64 * 297.0 / 210.0) as i32);
                self.worker.submit(Job {
                    gen: self.gen,
                    path,
                    kind,
                    width: self.settings.width,
                    page: 0,
                    prefetch: false,
                });
            }
            Kind::Video => {
                self.ui.set_video_mode(false);
                self.ui.set_has_image(false);
                self.resize(720, 405);
                self.mf_seen = false;
                self.by_mpv = false;
                self.video_started = Instant::now();
                if self.mf.is_none() {
                    self.mf = MfPlayer::new();
                }
                if let Some(mf) = &self.mf {
                    mf.load(&path);
                } else {
                    self.start_mpv_for(path);
                }
            }
            Kind::Other => {}
        }
        self.shown = true;
        self.show_window();
    }

    fn start_mpv(&mut self) {
        let Some(path) = self.current.clone() else { return };
        self.start_mpv_for(path);
    }

    fn start_mpv_for(&mut self, path: PathBuf) {
        let child = self.ensure_child();
        if self.mpv.is_none() {
            self.mpv = Mpv::new(&self.mpv_dll, child);
        }
        self.by_mpv = self.mpv.is_some();
        self.ui.set_video_mode(self.by_mpv);
        self.ui.set_has_image(false);
        unsafe {
            let _ = ShowWindow(child, SW_SHOW);
        }
        self.move_child();
        if let Some(mpv) = &self.mpv {
            mpv.load(&path);
        }
    }

    fn stop_video(&mut self) {
        if let Some(mf) = &self.mf {
            mf.stop();
        }
        if let Some(mpv) = &self.mpv {
            mpv.stop();
        }
        if let Some(child) = self.child {
            unsafe {
                let _ = ShowWindow(child, SW_HIDE);
            }
        }
        self.by_mpv = false;
        self.ui.set_video_mode(false);
    }

    fn ensure_child(&mut self) -> HWND {
        if let Some(c) = self.child {
            return c;
        }
        unsafe {
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                windows::core::w!("hoverpeek-video"),
                WS_CHILD | WS_VISIBLE,
                0,
                BAR,
                640,
                360,
                self.hwnd,
                HMENU(std::ptr::null_mut()),
                HINSTANCE(std::ptr::null_mut()),
                None,
            )
            .unwrap_or_default();
            self.child = Some(h);
            h
        }
    }

    fn move_child(&mut self) {
        if let Some(child) = self.child {
            let (w, h) = self.size;
            unsafe {
                let _ = MoveWindow(child, 0, BAR, w, h, true);
            }
        }
    }

    fn set_seek_text(&mut self, text: &str, hold: Duration) {
        self.ui.set_seek_text(text.into());
        self.seek_text_until = Some(Instant::now() + hold);
    }

    fn on_key(&mut self, k: KeyEvent) {
        match k.vk {
            VK_ESCAPE => {
                if self.pinned {
                    self.pinned = false;
                    self.ui.set_pinned(false);
                }
                self.hide();
            }
            VK_LEFT | VK_RIGHT => {
                let forward = k.vk == VK_RIGHT;
                match self.kind {
                    Kind::Video => {
                        let step = if k.ctrl { self.settings.seek_ctrl } else { self.settings.seek_plain };
                        let delta = if forward { step } else { -step };
                        if self.by_mpv {
                            if let Some(mpv) = &self.mpv {
                                mpv.seek_relative(delta);
                            }
                        } else if let Some(mf) = &self.mf {
                            let now = self.current_time().unwrap_or(0.0);
                            mf.seek((now + delta).max(0.0));
                        }
                        let label = if forward {
                            format!("+{step:.0}s")
                        } else {
                            format!("-{step:.0}s")
                        };
                        self.set_seek_text(&label, Duration::from_millis(900));
                    }
                    Kind::Pdf => {
                        if self.pages > 0 {
                            let next = if forward {
                                (self.page + 1).min(self.pages - 1)
                            } else {
                                self.page.saturating_sub(1)
                            };
                            if next != self.page {
                                self.page = next;
                                self.rerender_page();
                            }
                        }
                    }
                    _ => {}
                }
            }
            VK_PLUS | VK_MINUS | VK_ZERO => {
                if self.kind == Kind::Pdf {
                    self.zoom = match k.vk {
                        VK_PLUS => (self.zoom * 1.15).min(3.0),
                        VK_MINUS => (self.zoom / 1.15).max(0.35),
                        _ => 1.0,
                    };
                    self.rerender_page();
                }
            }
            _ => {}
        }
    }

    fn current_time(&self) -> Option<f64> {
        if self.by_mpv {
            self.mpv.as_ref().and_then(|m| m.get_double("time-pos"))
        } else {
            None
        }
    }

    fn rerender_page(&mut self) {
        let Some(path) = self.current.clone() else { return };
        self.gen = self.gen.wrapping_add(1);
        self.ui.set_has_image(false);
        self.worker.submit(Job {
            gen: self.gen,
            path,
            kind: Kind::Pdf,
            width: (self.settings.width as f32 * self.zoom) as u32,
            page: self.page,
            prefetch: false,
        });
    }

    fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        self.ui.set_pinned(self.pinned);
        if self.pinned {
            self.show_window();
        }
    }

    fn resize(&mut self, w: i32, h: i32) {
        let (w, h) = (w.max(120), h.max(90));
        if (w, h) == self.size && self.shown {
            return;
        }
        self.size = (w, h);
        let mut total_h = h + BAR;
        let work = win::work_area();
        let max_w = (work.right - work.left) * 8 / 10;
        let max_h = (work.bottom - work.top) * 8 / 10;
        if w > max_w {
            total_h = total_h * max_w / w;
            self.size = (max_w, total_h - BAR);
        }
        if total_h > max_h {
            let scaled_w = w * max_h / total_h;
            self.size = (scaled_w, max_h - BAR);
            total_h = max_h;
        }
        let (fw, fh) = (self.size.0, self.size.1 + BAR);
        self.ui
            .window()
            .set_size(slint::PhysicalSize::new(fw as u32, fh as u32));
        self.place_near_cursor(fw, fh);
        self.move_child();
    }

    fn place_near_cursor(&self, w: i32, h: i32) {
        let work = win::work_area();
        let p = win::cursor();
        let mut x = p.x + 22;
        let mut y = p.y + 22;
        if x + w > work.right {
            x = p.x - w - 22;
        }
        if y + h > work.bottom {
            y = work.bottom - h;
        }
        let x = x.max(work.left);
        let y = y.max(work.top);
        self.ui
            .window()
            .set_position(slint::PhysicalPosition::new(x, y));
        // No SetWindowPos here: Slint's size and position are the window's, and a second writer
        // would leave the pointer test reading a rectangle that is not the one on screen.
        let _ = (w, h);
    }

    fn show_window(&mut self) {
        // Slint owns size and position, so the rectangle the pointer test reads is the one on
        // screen; Win32 owns whether it is visible, because Slint's own hide() ends its event loop
        // and its show() cannot bring back a window it still believes is up.
        let (w, h) = (self.size.0, self.size.1 + BAR);
        self.place_near_cursor(w, h);
        win::show_window(self.hwnd);
        self.ui.window().request_redraw();
        // Where the window really ended up: a card that is up but empty, or one that sits off the
        // screen, looks the same as no card at all in a screenshot.
        let r = win::window_rect(self.hwnd);
        win::log(&format!(
            "show: window {}x{} at {},{} (asked {w}x{h})",
            r.right - r.left,
            r.bottom - r.top,
            r.left,
            r.top
        ));
        if self.by_mpv {
            if let Some(child) = self.child {
                unsafe {
                    let _ = ShowWindow(child, SW_SHOW);
                }
            }
        }
    }

    fn hide(&mut self) {
        self.shown = false;
        self.stop_video();
        win::hide_window(self.hwnd);
        self.current = None;
        self.kind = Kind::Other;
        self.ui.set_has_image(false);
        self.ui.set_video_mode(false);
        self.ui.set_message("".into());
        self.engine_failed = false;
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    win::log("run: making the window");
    let ui = AppWindow::new()?;
    ui.show()?;
    win::log("run: window shown, entering the loop");

    // Slint's window exists only once the event loop runs, so everything that needs its handle
    // waits for the first turn of the loop. One window, one loop, and the handle taken from Slint
    // itself rather than searched for by title (which was a guess at a handle we already had).
    let boot = Timer::default();
    let boot_ui = ui.clone_strong();
    let once = std::rc::Rc::new(std::cell::Cell::new(false));
    boot.start(TimerMode::SingleShot, Duration::from_millis(1), move || {
        if once.replace(true) {
            return;
        }
        win::log("run: first turn of the loop");
        if let Err(error) = start(boot_ui.clone_strong()) {
            win::log(&format!("fatal: {error}"));
            let _ = slint::quit_event_loop();
        }
    });

    ui.run()?;
    win::log("run: the loop returned");
    Ok(())
}

/// The window's handle, from Slint: it is the window the loop just made.
fn window_handle(ui: &AppWindow) -> Result<HWND, Box<dyn std::error::Error>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = ui.window().window_handle();
    // Slint's WindowHandle is the raw-window-handle 0.6 HasWindowHandle itself.
    let raw = HasWindowHandle::window_handle(&handle)?;
    match raw.as_raw() {
        RawWindowHandle::Win32(win32) => Ok(HWND(win32.hwnd.get() as *mut _)),
        _ => Err("the window is not a Windows one".into()),
    }
}

/// Everything that needs the window to exist: its handle, the overlay style, the worker, the keys
/// and the tick that does the work.
fn start(ui: AppWindow) -> Result<(), Box<dyn std::error::Error>> {
    let hwnd = window_handle(&ui)?;
    win::log(&format!("start: handle {:?}", hwnd.0));
    // Once, when the handle first exists: the overlay style never has to be re-applied.
    win::make_overlay(hwnd);
    win::log("start: overlay made");
    win::hide_window(hwnd);
    win::log("start: window hidden");

    let dir = win::data_dir();
    let cache_dir = dir.join("cache");
    let exe = win::exe_dir();
    let pdfium = exe.join("pdfium.dll");
    let mpv = exe.join("libmpv-2.dll");

    let worker = Worker::new(cache_dir, pdfium.clone());
    let keys = hook::start();
    let app = std::rc::Rc::new(std::cell::RefCell::new(App::new(
        ui.clone_strong(),
        hwnd,
        worker,
        keys,
        mpv,
        pdfium,
    )));

    let pin_app = app.clone();
    ui.on_pin_clicked(move || match pin_app.try_borrow_mut() {
        Ok(mut app) => app.toggle_pin(),
        // Slint fired this while the tick had the state: the next tick does it.
        Err(_) => win::log("pin: the tick was mid-flight, ignored"),
    });

    let timer = Timer::default();
    let tick_app = app.clone();
    timer.start(TimerMode::Repeated, Duration::from_millis(45), move || {
        if let Ok(mut app) = tick_app.try_borrow_mut() {
            app.tick();
        }
    });
    // The tick has to outlive this function, and it should live exactly as long as the loop it
    // drives: leaked on purpose, it is released when the process is.
    std::mem::forget(timer);
    win::log("start: tick running");
    Ok(())
}
