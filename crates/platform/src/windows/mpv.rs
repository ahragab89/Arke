//! libmpv as the video engine's second decoder, for the files Media Foundation refuses.
//!
//! mpv is loaded from the `mpv-2.dll` Arke carries (written out of the exe on first use, the way
//! the PDF viewer's files are), so nothing is installed and no codec pack is needed. Its render API
//! draws straight into the textures the host already shares with Arke
//! (`MPV_RENDER_PARAM_D3D11_FBO`), on the same device and the same keyed mutex as Media
//! Foundation's frames: Arke cannot tell which engine drew a frame, so the picture, the letterbox
//! and the controls are the same either way.
//!
//! Only the client API is used, through function pointers taken from the DLL: no headers, no build
//! step, and a file the engine cannot open costs nothing until it is tried.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIKeyedMutex, IDXGIResource1,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};
use windows::core::{PCWSTR, Interface};

use super::video::{OpenRequest, Opened, PlayerEvent, RING, VideoError, acquire, device_on};

/// How long an open may take before the file counts as unplayable.
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a frame waits for Arke to be done with the texture it wants.
const WRITE_WAIT_MS: u32 = 20;

/// A bare `mpv_handle`, an `mpv_render_context`, and the node a command answers with: libmpv's
/// own types, which nothing here needs to look inside.
type Handle = *mut c_void;
type Render = *mut c_void;

/// One `mpv_render_param`.
#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

/// `mpv_render_param_type`'s values this module uses.
const RENDER_PARAM_INVALID: c_int = 0;
const RENDER_PARAM_API_TYPE: c_int = 1;
const RENDER_PARAM_D3D11_INIT_PARAMS: c_int = 21;
const RENDER_PARAM_D3D11_FBO: c_int = 22;
/// `MPV_RENDER_API_TYPE_D3D11`.
const API_TYPE_D3D11: &[u8] = b"d3d11\0";
/// `MPV_RENDER_UPDATE_FRAME`: the renderer has a frame to draw.
const RENDER_UPDATE_FRAME: u64 = 1;

/// `mpv_format`'s values this module uses.
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;

/// `mpv_event_id`'s values this module uses.
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;

/// `mpv_d3d11_init_params`.
#[repr(C)]
struct D3d11Init {
    device: *mut c_void,
}

/// `mpv_d3d11_fbo`.
#[repr(C)]
struct D3d11Fbo {
    tex: *mut c_void,
}

/// `mpv_event`, as far as this module reads it.
#[repr(C)]
struct Event {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

/// The functions taken from the DLL.
struct Fns {
    create: unsafe extern "C" fn() -> Handle,
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, f64) -> *mut Event,
    terminate_destroy: unsafe extern "C" fn(Handle),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    render_create:
        unsafe extern "C" fn(*mut Render, Handle, *mut RenderParam) -> c_int,
    render_set_update: unsafe extern "C" fn(Render, Option<UpdateFn>, *mut c_void),
    render_update: unsafe extern "C" fn(Render) -> u64,
    render: unsafe extern "C" fn(Render, *mut RenderParam) -> c_int,
    render_report_swap: unsafe extern "C" fn(Render),
    render_free: unsafe extern "C" fn(Render),
}

/// The callback libmpv calls when it has a frame to draw.
type UpdateFn = unsafe extern "C" fn(*mut c_void);

/// The DLL, held for as long as the player lives.
struct Lib {
    module: libloading::Library,
    fns: Fns,
}

impl Lib {
    /// Loads `path` and takes the functions this module calls.
    fn load(path: &Path) -> Result<Self, VideoError> {
        // SAFETY: loading a DLL runs its initializers in this process, which is why the file is
        // Arke's own, written out of the exe.
        let module = unsafe { libloading::Library::new(path) }
            .map_err(|e| VideoError::Media(format!("mpv-2.dll: {e}")))?;
        Ok(Self {
            fns: Fns {
                create: symbol(&module, b"mpv_create\0")?,
                set_option_string: symbol(&module, b"mpv_set_option_string\0")?,
                initialize: symbol(&module, b"mpv_initialize\0")?,
                command: symbol(&module, b"mpv_command\0")?,
                get_property: symbol(&module, b"mpv_get_property\0")?,
                wait_event: symbol(&module, b"mpv_wait_event\0")?,
                terminate_destroy: symbol(&module, b"mpv_terminate_destroy\0")?,
                error_string: symbol(&module, b"mpv_error_string\0")?,
                render_create: symbol(&module, b"mpv_render_context_create\0")?,
                render_set_update: symbol(&module, b"mpv_render_context_set_update_callback\0")?,
                render_update: symbol(&module, b"mpv_render_context_update\0")?,
                render: symbol(&module, b"mpv_render_context_render\0")?,
                render_report_swap: symbol(&module, b"mpv_render_context_report_swap\0")?,
                render_free: symbol(&module, b"mpv_render_context_free\0")?,
            },
            module,
        })
    }
}

/// One function of the DLL, by name.
fn symbol<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Result<T, VideoError> {
    // SAFETY: the caller names a function the DLL exports, with the signature it has.
    let found = unsafe { lib.get::<T>(name) }.map_err(|e| {
        let name = String::from_utf8_lossy(name).trim_end_matches('\0').to_owned();
        VideoError::Media(format!("mpv-2.dll has no {name}: {e}"))
    })?;
    Ok(*found)
}

/// One texture of the ring, as the host shares it with Arke.
struct Slot {
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
}

/// A video played by libmpv. Dropping it stops playback and unloads everything it made.
pub struct MpvPlayer {
    lib: Lib,
    handle: Handle,
    render: Render,
    device: ID3D11Device,
    ring: Vec<Slot>,
    next: usize,
    width: u32,
    height: u32,
    /// Set by libmpv's own thread when there is a frame to draw.
    update: Arc<AtomicBool>,
    /// Whether the host has been told it plays: a change is reported once.
    reported_playing: bool,
    ended: bool,
    /// What this player has to tell the host, gathered between ticks.
    pending: Vec<PlayerEvent>,
}

// SAFETY: every handle in it belongs to this process and is used from the thread that made it,
// as the host's own loop does; the flag is atomic and the textures are COM objects.
unsafe impl Send for MpvPlayer {}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        // SAFETY: the renderer and the handle were made here and are not used again.
        unsafe {
            if !self.render.is_null() {
                (self.lib.fns.render_free)(self.render);
                self.render = std::ptr::null_mut();
            }
            if !self.handle.is_null() {
                (self.lib.fns.terminate_destroy)(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

impl MpvPlayer {
    /// Opens the file with libmpv and makes the shared textures; playback starts paused on the
    /// first frame, as the media engine's does.
    pub fn open(request: &OpenRequest<'_>) -> Result<(Self, Opened), VideoError> {
        let dll = request
            .mpv_dll
            .ok_or_else(|| VideoError::Media("no mpv-2.dll to load".into()))?;
        let lib = Lib::load(dll)?;
        // SAFETY: plain client calls on a handle made here; every string is NUL-terminated.
        let handle = unsafe { (lib.fns.create)() };
        if handle.is_null() {
            return Err(VideoError::Media("mpv could not start".into()));
        }
        let fail = |code: c_int, what: &str| {
            // SAFETY: the error string belongs to the DLL and is only read.
            let text = unsafe {
                let raw = (lib.fns.error_string)(code);
                if raw.is_null() {
                    String::from("unknown error")
                } else {
                    CStr::from_ptr(raw).to_string_lossy().into_owned()
                }
            };
            VideoError::Media(format!("{what}: {text}"))
        };
        for (name, value) in [
            // libmpv draws only where the render API tells it to.
            ("vo", "libmpv"),
            // The host owns the file and the lifetime: no window, no idle exit, no config.
            ("idle", "yes"),
            ("config", "no"),
            ("terminal", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("osd-level", "0"),
            ("audio-client-name", "Arke"),
            // Arke says when it plays.
            ("pause", "yes"),
            // Whatever the GPU can decode, and a copy-back path when it cannot.
            ("hwdec", "auto-safe"),
            // His files live on external drives and shares: read ahead and keep what was read, so
            // playback doesn't stall and a seek back is instant. A seek is already `absolute+exact`
            // (`MpvPlayer::seek`), so it lands on the frame asked for.
            // Fill by default: the picture covers the surface, cropping the edges when its
            // aspect differs from the pane's (the bar's Fit button sets this back to 0).
            ("panscan", "1"),
            ("cache", "yes"),
            ("demuxer-readahead-secs", "20"),
            ("demuxer-max-bytes", "64MiB"),
            ("demuxer-max-back-bytes", "16MiB"),
        ] {
            let (name, value) = (CString::new(name).ok(), CString::new(value).ok());
            let (Some(name), Some(value)) = (name, value) else {
                continue;
            };
            // SAFETY: both strings are NUL-terminated locals that outlive the call.
            let code = unsafe { (lib.fns.set_option_string)(handle, name.as_ptr(), value.as_ptr()) };
            if code < 0 {
                let name = name.to_string_lossy().into_owned();
                return Err(fail(code, &format!("option {name}")));
            }
        }
        // SAFETY: plain client call on the handle made above.
        let code = unsafe { (lib.fns.initialize)(handle) };
        if code < 0 {
            return Err(fail(code, "mpv could not start"));
        }

        let (device, adapter_luid) = device_on(request.adapter_luid)?;
        let update = Arc::new(AtomicBool::new(false));
        let mut render: Render = std::ptr::null_mut();
        let mut init = D3d11Init {
            device: Interface::as_raw(&device),
        };
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_API_TYPE,
                data: API_TYPE_D3D11.as_ptr().cast_mut().cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_D3D11_INIT_PARAMS,
                data: (&raw mut init).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        // SAFETY: the handle is valid, and the params array is NUL-terminated as the API wants.
        let code = unsafe { (lib.fns.render_create)(&raw mut render, handle, params.as_mut_ptr()) };
        if code < 0 {
            return Err(fail(code, "mpv's renderer"));
        }
        let mut player = Self {
            lib,
            handle,
            render,
            device,
            ring: Vec::new(),
            next: 0,
            width: 0,
            height: 0,
            update,
            reported_playing: false,
            ended: false,
            pending: Vec::new(),
        };
        // The flag's own address is the callback's data: the player keeps the Arc alive for as
        // long as the renderer exists, and frees the renderer first.
        let flag = Arc::as_ptr(&player.update).cast_mut().cast::<c_void>();
        // SAFETY: the renderer is valid, and the data outlives it as described above.
        unsafe { (player.lib.fns.render_set_update)(player.render, Some(note_frame), flag) };

        player.load(request.path)?;
        let duration = player.number("duration").filter(|d| *d > 0.);
        let has_audio = player
            .integer("audio-params/channel-count")
            .is_some_and(|channels| channels > 0);
        let native = (
            player.integer("width").unwrap_or(0).max(0) as u32,
            player.integer("height").unwrap_or(0).max(0) as u32,
        );
        let (width, height, handles) = if native.0 == 0 || native.1 == 0 {
            // An audio file: no picture, no textures.
            (0, 0, Vec::new())
        } else {
            let (width, height) = fit(native, (request.max_width, request.max_height));
            player.width = width;
            player.height = height;
            let handles = player.make_ring(request.arke_pid)?;
            (width, height, handles)
        };
        Ok((
            player,
            Opened {
                width,
                height,
                duration,
                has_audio,
                handles,
                adapter_luid,
            },
        ))
    }

    /// Hands the file to libmpv and waits until it has it (or gives up).
    fn load(&mut self, path: &Path) -> Result<(), VideoError> {
        let path = CString::new(path.as_os_str().to_string_lossy().as_bytes())
            .map_err(|_| VideoError::Media("the path has a NUL in it".into()))?;
        let name = CString::new("loadfile").unwrap_or_default();
        let args = [name.as_ptr(), path.as_ptr(), std::ptr::null()];
        // SAFETY: the array is NUL-terminated and its strings outlive the call.
        let code = unsafe { (self.lib.fns.command)(self.handle, args.as_ptr()) };
        if code < 0 {
            return Err(VideoError::Media(format!(
                "mpv could not open the file (code {code})"
            )));
        }
        let deadline = Instant::now() + OPEN_TIMEOUT;
        while Instant::now() < deadline {
            // SAFETY: plain client call on the handle; the event belongs to the DLL.
            let event = unsafe { (self.lib.fns.wait_event)(self.handle, 0.1) };
            if event.is_null() {
                continue;
            }
            // SAFETY: the DLL wrote the event and keeps it valid until the next call.
            let id = unsafe { (*event).event_id };
            if id == EVENT_FILE_LOADED {
                return Ok(());
            }
            if id == EVENT_END_FILE {
                return Err(VideoError::Media("mpv could not play the file".into()));
            }
        }
        Err(VideoError::Media("mpv took too long to open it".into()))
    }

    /// A number the file reports, as a double.
    fn number(&self, name: &str) -> Option<f64> {
        let name = CString::new(name).ok()?;
        let mut value = 0f64;
        // SAFETY: the name is NUL-terminated and the out pointer a valid local.
        let code = unsafe {
            (self.lib.fns.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_DOUBLE,
                (&raw mut value).cast(),
            )
        };
        (code >= 0).then_some(value)
    }

    /// A number the file reports, as a whole.
    fn integer(&self, name: &str) -> Option<i64> {
        let name = CString::new(name).ok()?;
        let mut value = 0i64;
        // SAFETY: as in `number`.
        let code = unsafe {
            (self.lib.fns.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_INT64,
                (&raw mut value).cast(),
            )
        };
        (code >= 0).then_some(value)
    }

    /// Whether a flag of the file's is on (`pause`, `eof-reached`).
    fn flag(&self, name: &str) -> bool {
        let Ok(name) = CString::new(name) else {
            return false;
        };
        let mut value = 0i32;
        // SAFETY: as in `number`.
        let code = unsafe {
            (self.lib.fns.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_FLAG,
                (&raw mut value).cast(),
            )
        };
        code >= 0 && value != 0
    }

    /// Runs a command of libmpv's own (`seek`, `frame-step`).
    fn run(&self, command: &[&str]) {
        let parts: Vec<CString> = command
            .iter()
            .filter_map(|part| CString::new(*part).ok())
            .collect();
        let mut args: Vec<*const c_char> = parts.iter().map(|part| part.as_ptr()).collect();
        args.push(std::ptr::null());
        // SAFETY: the array is NUL-terminated and its strings outlive the call.
        let _ = unsafe { (self.lib.fns.command)(self.handle, args.as_ptr()) };
    }

    /// The textures Arke draws, made on the player's device and duplicated into its process.
    fn make_ring(&mut self, arke_pid: u32) -> Result<Vec<u64>, VideoError> {
        self.ring.clear();
        self.next = 0;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.width,
            Height: self.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0
                | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0) as u32,
        };
        // SAFETY: opens Arke's process (the same user's) only to duplicate handles into it.
        let arke = unsafe { OpenProcess(PROCESS_DUP_HANDLE, false, arke_pid) }
            .map_err(|e| VideoError::Adapter(format!("Arke's process: {e}")))?;
        let mut handles = Vec::with_capacity(RING);
        for _ in 0..RING {
            let mut texture: Option<ID3D11Texture2D> = None;
            // SAFETY: desc and the out pointer are valid locals.
            let made = unsafe {
                self.device
                    .CreateTexture2D(&raw const desc, None, Some(&raw mut texture))
            };
            if let Err(e) = made {
                // SAFETY: closes the handles duplicated into Arke so far.
                unsafe { CloseHandle(arke) }.ok();
                return Err(VideoError::Adapter(format!("texture: {e}")));
            }
            let Some(texture) = texture else {
                // SAFETY: as above.
                unsafe { CloseHandle(arke) }.ok();
                return Err(VideoError::Adapter("no texture".into()));
            };
            let mutex: IDXGIKeyedMutex = texture
                .cast()
                .map_err(|e| VideoError::Adapter(format!("keyed mutex: {e}")))?;
            let resource: IDXGIResource1 = texture
                .cast()
                .map_err(|e| VideoError::Adapter(format!("shared texture: {e}")))?;
            // SAFETY: an unnamed handle with default security, for the texture made above.
            let local = unsafe {
                resource.CreateSharedHandle(
                    None,
                    DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                    PCWSTR::null(),
                )
            }
            .map_err(|e| VideoError::Adapter(format!("shared handle: {e}")))?;
            let mut remote = HANDLE::default();
            // SAFETY: a pseudo handle to this process, always valid.
            let this = unsafe { GetCurrentProcess() };
            // SAFETY: both process handles and the source handle are valid; the out pointer is a
            // valid local.
            let copied = unsafe {
                DuplicateHandle(
                    this,
                    local,
                    arke,
                    &raw mut remote,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            // SAFETY: the local handle was made here and Arke has its own copy now.
            unsafe { CloseHandle(local) }.ok();
            if let Err(e) = copied {
                // SAFETY: closes the process handle opened above.
                unsafe { CloseHandle(arke) }.ok();
                return Err(VideoError::Adapter(format!(
                    "handing the texture to Arke: {e}"
                )));
            }
            handles.push(remote.0 as usize as u64);
            self.ring.push(Slot { texture, mutex });
        }
        // SAFETY: closes the process handle opened above; the duplicated handles stay valid.
        unsafe { CloseHandle(arke) }.ok();
        Ok(handles)
    }

    /// Plays from where it is.
    pub fn play(&self) {
        self.run(&["set", "pause", "no"]);
    }

    /// Pauses where it is.
    pub fn pause(&self) {
        self.run(&["set", "pause", "yes"]);
    }

    /// Goes to `seconds` from the start.
    pub fn seek(&self, seconds: f64) {
        self.run(&["seek", &format!("{seconds:.3}"), "absolute+exact"]);
    }

    /// Fills the surface with the picture, cropping the edges when its aspect differs from the
    /// surface's, or (off) keeps the whole frame inside it with the bands around it.
    pub fn set_fill(&self, fill: bool) {
        self.run(&["set", "panscan", if fill { "1" } else { "0" }]);
    }

    /// The sound's volume, 0 (silent) to 1 (full).
    pub fn set_volume(&self, level: f64) {
        self.run(&["set", "volume", &format!("{:.1}", level.clamp(0., 1.) * 100.)]);
    }

    /// Mutes or unmutes the sound, keeping the volume.
    pub fn set_muted(&self, muted: bool) {
        self.run(&["set", "mute", if muted { "yes" } else { "no" }]);
    }

    /// Plays at `rate` times normal speed.
    pub fn set_rate(&self, rate: f64) {
        self.run(&["set", "speed", &format!("{:.3}", rate.clamp(0.25, 4.))]);
    }

    /// Whether it is playing (not paused, not at the end).
    pub fn playing(&self) -> bool {
        !self.ended && !self.flag("pause") && !self.flag("eof-reached")
    }

    /// Where playback is, in seconds.
    pub fn position(&self) -> f64 {
        self.number("time-pos").unwrap_or(0.)
    }

    /// What happened since the last call: playing, paused, the end, as mpv's own state says.
    pub fn events(&mut self) -> Vec<PlayerEvent> {
        let playing = self.playing();
        if playing != self.reported_playing {
            self.reported_playing = playing;
            self.pending.push(if playing {
                PlayerEvent::Playing
            } else {
                PlayerEvent::Paused
            });
        }
        if !self.ended && self.flag("eof-reached") {
            self.ended = true;
            self.pending.push(PlayerEvent::Ended);
        }
        std::mem::take(&mut self.pending)
    }

    /// Draws the frame libmpv has ready into the next texture of the ring, and says which texture
    /// and where playback is.
    pub fn tick(&mut self) -> Option<(usize, f64)> {
        if self.ring.is_empty() || !self.update.swap(false, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: plain client call on the renderer.
        if unsafe { (self.lib.fns.render_update)(self.render) } & RENDER_UPDATE_FRAME == 0 {
            return None;
        }
        let index = self.next;
        let slot = self.ring.get(index)?;
        if !acquire(&slot.mutex, WRITE_WAIT_MS) {
            return None;
        }
        let mut fbo = D3d11Fbo {
            tex: Interface::as_raw(&slot.texture),
        };
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_D3D11_FBO,
                data: (&raw mut fbo).cast(),
            },
            RenderParam {
                kind: RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        // SAFETY: the renderer is valid, the texture is the device's, and the array is
        // NUL-terminated.
        let code = unsafe { (self.lib.fns.render)(self.render, params.as_mut_ptr()) };
        // SAFETY: releases the keyed mutex taken above.
        if let Err(err) = unsafe { slot.mutex.ReleaseSync(0) } {
            log::debug!("mpv: releasing a texture: {err}");
        }
        if code < 0 {
            log::debug!("mpv: rendering a frame failed (code {code})");
            return None;
        }
        // SAFETY: plain client call on the renderer.
        unsafe { (self.lib.fns.render_report_swap)(self.render) };
        self.next = (index + 1) % self.ring.len();
        Some((index, self.position()))
    }
}

/// libmpv's own thread says there is a frame to draw.
unsafe extern "C" fn note_frame(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: the data is the flag the player keeps alive for as long as the renderer.
    unsafe { (*data.cast::<AtomicBool>()).store(true, Ordering::Release) };
}

/// The picture's size, fitted within the largest frame worth making.
fn fit(native: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let (width, height) = (f64::from(native.0), f64::from(native.1));
    let scale = (f64::from(max.0) / width)
        .min(f64::from(max.1) / height)
        .min(1.);
    let even = |value: f64| ((value * scale).round() as u32).max(2) & !1;
    (even(width), even(height))
}
