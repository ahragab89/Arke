//! libmpv fallback, loaded at run time from libmpv-2.dll next to the exe.
//!
//! Used only for files Media Foundation refuses. mpv draws into a child window
//! we create inside the preview, so nothing is linked at build time and the exe
//! grows by nothing when the DLL is absent.

use std::ffi::{c_char, c_double, c_int, c_void, CString};
use std::path::{Path, PathBuf};

use libloading::Library;
use windows::Win32::Foundation::HWND;

type MpvHandle = *mut c_void;

struct Api {
    set_option_string: unsafe extern "C" fn(MpvHandle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(MpvHandle, *const *const c_char) -> c_int,
    get_property: unsafe extern "C" fn(MpvHandle, *const c_char, c_int, *mut c_void) -> c_int,
    destroy: unsafe extern "C" fn(MpvHandle),
}

const MPV_FORMAT_DOUBLE: c_int = 5;

pub struct Mpv {
    _lib: Library,
    ctx: MpvHandle,
    api: Api,
    path: PathBuf,
}

unsafe impl Send for Mpv {}

impl Mpv {
    pub fn new(dll: &Path, child: HWND) -> Option<Mpv> {
        if !dll.exists() {
            crate::win::log("libmpv not found; MF-only");
            return None;
        }
        unsafe {
            let lib = Library::new(dll).ok()?;
            let create: libloading::Symbol<unsafe extern "C" fn() -> MpvHandle> =
                lib.get(b"mpv_create\0").ok()?;
            let initialize: libloading::Symbol<unsafe extern "C" fn(MpvHandle) -> c_int> =
                lib.get(b"mpv_initialize\0").ok()?;
            let api = Api {
                set_option_string: *lib.get::<unsafe extern "C" fn(MpvHandle, *const c_char, *const c_char) -> c_int>(b"mpv_set_option_string\0").ok()?,
                command: *lib.get::<unsafe extern "C" fn(MpvHandle, *const *const c_char) -> c_int>(b"mpv_command\0").ok()?,
                get_property: *lib.get::<unsafe extern "C" fn(MpvHandle, *const c_char, c_int, *mut c_void) -> c_int>(b"mpv_get_property\0").ok()?,
                destroy: *lib.get::<unsafe extern "C" fn(MpvHandle)>(b"mpv_terminate_destroy\0").ok()?,
            };
            let ctx = create();
            if ctx.is_null() {
                return None;
            }
            let set = |name: &str, value: &str| {
                let n = CString::new(name).unwrap();
                let v = CString::new(value).unwrap();
                (api.set_option_string)(ctx, n.as_ptr(), v.as_ptr());
            };
            set("wid", &format!("{}", child.0 as isize));
            set("vo", "gpu");
            set("hwdec", "auto-safe");
            set("keepaspect", "yes");
            set("panscan", "0.0");
            set("osc", "no");
            set("osd-bar", "no");
            set("input-default-bindings", "no");
            set("input-vo-keyboard", "no");
            set("mute", "yes");
            set("volume", "0");
            set("really-quiet", "yes");
            set("loop-file", "inf");
            set("cache", "yes");
            if initialize(ctx) < 0 {
                (api.destroy)(ctx);
                return None;
            }
            Some(Mpv { _lib: lib, ctx, api, path: dll.to_path_buf() })
        }
    }

    pub fn load(&self, file: &Path) {
        if let Ok(c) = CString::new(file.to_string_lossy().as_bytes()) {
            self.run(&[CString::new("loadfile").unwrap(), c, CString::new("replace").unwrap()]);
        }
    }

    pub fn seek_relative(&self, seconds: f64) {
        self.run(&[
            CString::new("seek").unwrap(),
            CString::new(format!("{seconds}")).unwrap(),
            CString::new("relative").unwrap(),
        ]);
    }

    pub fn stop(&self) {
        self.run(&[CString::new("stop").unwrap()]);
    }

    fn run(&self, args: &[CString]) {
        let mut ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.api.command)(self.ctx, ptrs.as_ptr()); }
    }

    pub fn get_double(&self, name: &str) -> Option<f64> {
        let n = CString::new(name).ok()?;
        let mut out: c_double = 0.0;
        let rc = unsafe {
            (self.api.get_property)(
                self.ctx,
                n.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut out as *mut c_double as *mut c_void,
            )
        };
        if rc < 0 {
            None
        } else {
            Some(out)
        }
    }

    pub fn video_size(&self) -> Option<(u32, u32)> {
        let w = self.get_double("width")?;
        let h = self.get_double("height")?;
        if w > 0.0 && h > 0.0 {
            Some((w as u32, h as u32))
        } else {
            None
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.api.destroy)(self.ctx) }
    }
}
