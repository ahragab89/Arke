//! The preview pane's PDF surface: pdf.js in a WebView2 window over the pane's frame.
//!
//! Arke's own reader (`explorer::preview::pdf_pane`) still draws the hover card, and it is also
//! what the pane falls back to when the WebView2 runtime is missing: the pane only hands its frame
//! to the browser once a page has actually loaded there (`live`), so a machine without the runtime,
//! or a page the browser refuses, keeps the page Arke draws rather than an empty box.
//!
//! **Why pdf.js rather than the browser's own PDF viewer.** Chromium's viewer is a document surface
//! with the toolbar this one is built to match, but it lays a spread out left to right, which would
//! undo the right-to-left page order Arke draws (page 2 on the left, page 1 on the right). pdf.js
//! draws pages wherever we put them, so the spread stays Arke's.
//!
//! **Where the page comes from.** The viewer's own files (pdf.js, its worker, the character maps,
//! the standard fonts, the wasm decoders and the viewer page) are embedded in this exe as one zip
//! and written once under `%LOCALAPPDATA%\Arke\pdfjs\<stamp>`. Two local hosts are mapped onto the
//! browser: the viewer's folder, and the folder the document stands in, so the document itself is
//! never copied and nothing is fetched from the network.

#[cfg(windows)]
mod surface {
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS, CreateCoreWebView2EnvironmentWithOptions,
        GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2, ICoreWebView2_3,
        ICoreWebView2Controller, ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
    };
    use webview2_com::{
        CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler,
        WebMessageReceivedEventHandler,
    };
    use windows::Win32::Foundation::{HINSTANCE, HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetStockObject, HBRUSH, MapWindowPoints, WHITE_BRUSH};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetWindowRect, HWND_TOP, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
        SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SetWindowPos, ShowWindow, ShowWindowAsync,
        TranslateMessage,
        WINDOW_EX_STYLE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows::core::{BOOL, Interface, PCWSTR, PWSTR};

    /// The surface's window, published so that it can be put down from the thread that owns the
    /// window it stands over. **This is what keeps Quick Look clickable.** The surface is a window
    /// of another thread's, and asking that thread to hide it (`Ask::Hide`) is a message it answers
    /// only when its loop comes round — and its loop is exactly what a big document keeps busy. A
    /// 238-page book in two facing pages is enough for the message to wait, and what the user sees
    /// is the browser standing over Quick Look's own bar, swallowing every click on it and every
    /// hover on the list behind it. `ShowWindow` on a window of another thread does not wait for
    /// that thread, so the surface goes down the moment Quick Look opens whatever the browser is
    /// doing.
    static SURFACE_HWND: AtomicIsize = AtomicIsize::new(0);

    /// The viewer's own files, one zip: `viewer.html`, `viewer.js`, `viewer.css`, pdf.js and its
    /// worker, `cmaps/`, `standard_fonts/`, `iccs/` and `wasm/`.
    const ASSETS: &[u8] = include_bytes!("../assets/pdfjs.zip");

    /// Written beside the extracted files, so a build with newer assets extracts over the old ones.
    const STAMP: &str = "pdfjs-6.5.438-12";

    /// COM is not initialized on this thread: not an answer about the runtime at all.
    const CO_E_NOTINITIALIZED: windows::core::HRESULT =
        windows::core::HRESULT(0x8004_01F0u32 as i32);

    /// The two local hosts the browser is given: the viewer's folder, and the document's.
    const VIEWER_HOST: &str = "arke.pdfjs";
    const DOC_HOST: &str = "arke.doc";

    /// Everything that has to survive a percent-encode inside a URL: the viewer's query value is a
    /// whole URL of its own, so `:` and `/` are encoded with the rest.
    const URL_SET: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');

    /// The pane's frame, in the window's physical client pixels.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct Frame {
        /// Left edge, from the window's client origin.
        pub(crate) x: i32,
        /// Top edge, from the window's client origin.
        pub(crate) y: i32,
        /// Width in pixels.
        pub(crate) width: i32,
        /// Height in pixels.
        pub(crate) height: i32,
    }

    enum Ask {
        /// Show this document (or keep showing it) in the pane whose window and frame these are.
        Show {
            owner: isize,
            frame: Frame,
            path: PathBuf,
            spread: bool,
        },
        /// Nothing of the pane is a document: take the surface down.
        Hide,
    }

    /// The thread's inbox, once it has been started.
    static ASK: Mutex<Option<Sender<Ask>>> = Mutex::new(None);

    /// The runtime answered: it is installed.
    static RUNTIME: OnceLock<bool> = OnceLock::new();

    /// A page has loaded in the browser, so the pane may stop drawing its own.
    static LIVE: AtomicBool = AtomicBool::new(false);

    /// The browser could not be had after all: the pane keeps drawing its own pages.
    static BROKEN: AtomicBool = AtomicBool::new(false);

    /// Something else is over the pane for now - the hover card, Quick Look, a summary of the
    /// selection - and the surface's window is down while it is. The page itself stays loaded: a
    /// hide must not throw it away, because showing the same document again navigates nothing and
    /// the pane would never hear that it can stop drawing its own pages.
    static HIDDEN: AtomicBool = AtomicBool::new(false);

    /// When the hover card last asked for the surface, in milliseconds since the epoch; zero when
    /// it is not asking. The card is a box drawn inside the very window this surface stands over,
    /// so all it can say is "mine, this frame": a request that is not being renewed belongs to a
    /// card that has gone.
    static CARD_AT: AtomicU64 = AtomicU64::new(0);

    /// Whether the hover card is up at all, whatever it shows. The pane reads this while it builds
    /// its frame, so it draws its own pages instead of a blank body the moment the card covers it.
    static CARD_UP: AtomicBool = AtomicBool::new(false);

    /// Quick Look is up over the pane. Its card is drawn inside this window, and the browser's own
    /// window stands above everything this window draws, so the surface goes down the moment Quick
    /// Look opens and a pane that asks for it again - from a frame built before it opened, which is
    /// what a property the pane may not have repainted yet leaves behind - is refused until it
    /// closes. Refusing is what makes it stick: hiding alone lets the next stale frame put it back.
    static LOOK_UP: AtomicBool = AtomicBool::new(false);

    /// The viewer's pages are in full screen: the surface covers the owner's whole client area
    /// rather than the pane's box, so the pages grow the way a reader who pressed f expects.
    static FILL: AtomicBool = AtomicBool::new(false);

    /// Whether the viewer's pages have the whole window.
    fn fill() -> bool {
        FILL.load(Ordering::Relaxed)
    }

    /// The hover card has opened or closed: the pane must not ask for the surface while it is up.
    pub(crate) fn set_card_up(up: bool) {
        CARD_UP.store(up, Ordering::Relaxed);
    }

    /// Whether the hover card is up.
    pub(crate) fn card_up() -> bool {
        CARD_UP.load(Ordering::Relaxed)
    }

    /// Quick Look has opened or closed: the surface goes down at once, and stays down until it
    /// closes, whatever the pane's next frames ask for.
    pub(crate) fn set_look_up(up: bool) {
        LOOK_UP.store(up, Ordering::Relaxed);
        if up {
            hide_now();
        }
    }

    /// Whether Quick Look is up over the pane.
    pub(crate) fn look_up() -> bool {
        LOOK_UP.load(Ordering::Relaxed)
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64)
    }

    /// Whether the hover card is up with a PDF in it, which is when it owns the surface.
    pub(crate) fn card_open() -> bool {
        let at = CARD_AT.load(Ordering::Relaxed);
        at != 0 && now_ms().saturating_sub(at) < 250
    }

    /// Shows `path` on `frame` because the hover card's body is there. The card and the pane share
    /// one browser and one page at a time: no second WebView2, no second warm-up.
    pub(crate) fn show_card(owner: isize, frame: Frame, path: &Path, spread: bool) {
        // Quick Look is over the pane, and the card is a box inside the same window: a card that
        // put the surface up now would stand over Quick Look's own card, at a size that fills
        // half the window, with nothing to click it away. It waits until Quick Look closes.
        if look_up() {
            return;
        }
        CARD_AT.store(now_ms(), Ordering::Relaxed);
        show_now(owner, frame, path, spread);
    }

    /// The hover card is not a PDF any more, or has gone: the surface goes with it, and the pane
    /// may ask for it again on its next frame.
    pub(crate) fn hide_card() {
        CARD_AT.store(0, Ordering::Relaxed);
        HIDDEN.store(true, Ordering::Relaxed);
        // **The card's surface goes down by handle too.** This is the path the user's stuck card
        // took: the card was showing a book through the browser, the browser's thread was busy with
        // it, and the window that should have gone with the card stayed where the card had put it —
        // over the list, with its own toolbar in it, taking every click and every hover.
        put_the_window_down();
        if let Some(ask) = ASK.lock().ok().and_then(|slot| slot.clone()) {
            let _ = ask.send(Ask::Hide);
        }
    }

    /// Whether the pane can hand its PDF surface to the browser at all: the WebView2 runtime is
    /// installed (asked once) and the browser has not failed since.
    pub(crate) fn available() -> bool {
        let runtime = *RUNTIME.get_or_init(|| {
            let mut version = PWSTR(std::ptr::null_mut());
            // SAFETY: a null browser folder asks for the installed runtime, and the version string
            // it may write is freed below when it was written.
            let asked = unsafe {
                GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version)
            };
            let installed = asked.is_ok() && !version.is_null();
            if !version.is_null() {
                // SAFETY: the runtime wrote this string and handed it over.
                unsafe { CoTaskMemFree(Some(version.0 as *const std::ffi::c_void)) };
            }
            match asked {
                Ok(()) => installed,
                // This thread has no COM apartment of its own to ask from. The surface's own thread
                // asks with one, so let it decide instead of keeping the pane on Arke's reader.
                Err(error) if error.code() == CO_E_NOTINITIALIZED => true,
                Err(error) => {
                    // The check failing says nothing about the runtime itself: let the surface's
                    // own thread try, and leave the pane on its own pages only if it cannot.
                    log::warn!("the WebView2 runtime check failed: {error}; trying anyway");
                    true
                }
            }
        });
        runtime && !BROKEN.load(Ordering::Relaxed)
    }

    /// Whether the browser is showing a page, so the pane draws nothing under it.
    pub(crate) fn live() -> bool {
        LIVE.load(Ordering::Relaxed) && !HIDDEN.load(Ordering::Relaxed)
    }

    /// Puts the surface on `frame` of `owner`'s window, showing `path` in it.
    pub(crate) fn show(owner: isize, frame: Frame, path: &Path, spread: bool) {
        // Quick Look is over the pane: its card is drawn inside this window and the browser's
        // window stands above it, so the pane's request is refused until Quick Look closes. The
        // hover card asks through `show_card`, which is the card's own surface and is allowed.
        if look_up() {
            return;
        }
        show_now(owner, frame, path, spread);
    }

    /// [`show`] with no Quick Look check: the card's own request.
    fn show_now(owner: isize, frame: Frame, path: &Path, spread: bool) {
        if !available() {
            log::info!("pane pdf surface: the browser is not available");
            return;
        }
        if owner == 0 {
            log::warn!("pane pdf surface: the window has no handle");
            return;
        }
        // The pane wants the surface back: the page it left is still in the browser, so this is
        // all it takes for the pane to stop drawing its own pages again.
        HIDDEN.store(false, Ordering::Relaxed);
        let Some(ask) = inbox() else {
            return;
        };
        let _ = ask.send(Ask::Show {
            owner,
            frame,
            path: path.to_path_buf(),
            spread,
        });
    }

    /// Takes the surface down: the pane is showing something that is not a PDF.
    pub(crate) fn hide() {
        // The card is drawn inside this window and wins while it is up: a pane that is showing
        // something else must not take the surface away from the card above it.
        if card_open() {
            return;
        }
        hide_now();
    }

    /// [`hide`] with no card check: the surface goes down whatever else is up.
    fn hide_now() {
        // Only the window goes down; the loaded page stays.
        HIDDEN.store(true, Ordering::Relaxed);
        put_the_window_down();
        if let Some(ask) = ASK.lock().ok().and_then(|slot| slot.clone()) {
            let _ = ask.send(Ask::Hide);
        }
    }

    /// Puts the surface's window down **from the caller's thread**, and tells the browser's thread
    /// afterwards so its own idea of the window agrees.
    ///
    /// A busy browser does not come round to `Ask::Hide` while it is loading a long document, and a
    /// surface left standing is a window over the card or over Quick Look's bar that no click can
    /// reach — which is the stuck preview the user photographed: the toolbar still there, the list
    /// behind it dead. So the window is shown down by handle first (see `SURFACE_HWND`), with the
    /// asynchronous call, which does not wait on the thread that owns it.
    fn put_the_window_down() {
        let window = SURFACE_HWND.load(Ordering::Relaxed);
        if window != 0 {
            // SAFETY: a window handle this module made and published. `ShowWindowAsync` rather
            // than `ShowWindow`: the plain one can wait on the owning thread, which is exactly the
            // busy case this is for.
            unsafe {
                let _ = ShowWindowAsync(HWND(window as _), SW_HIDE);
            }
        }
    }

    fn inbox() -> Option<Sender<Ask>> {
        if let Ok(slot) = ASK.lock() {
            if let Some(sender) = slot.as_ref() {
                return Some(sender.clone());
            }
        }
        let (sender, receiver) = mpsc::channel();
        if let Ok(mut slot) = ASK.lock() {
            if let Some(existing) = slot.as_ref() {
                return Some(existing.clone());
            }
            *slot = Some(sender.clone());
        }
        std::thread::Builder::new()
            .name("arke-pdf-surface".to_owned())
            .spawn(move || run(receiver))
            .ok()?;
        Some(sender)
    }

    /// The browser's own folder for its profile: rebuilt by Arke, nothing of the user's.
    fn profile_dir() -> Option<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA")?;
        Some(
            PathBuf::from(local)
                .join("Arke")
                .join("pdfjs")
                .join("profile"),
        )
    }

    /// The viewer's files, written out of the exe on first use.
    fn assets_dir() -> Option<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA")?;
        let dir = PathBuf::from(local).join("Arke").join("pdfjs").join(STAMP);
        let stamp = dir.join("stamp.txt");
        if std::fs::read_to_string(&stamp).is_ok_and(|text| text.trim() == STAMP) {
            return Some(dir);
        }
        std::fs::create_dir_all(&dir).ok()?;
        let mut zip = zip::ZipArchive::new(Cursor::new(ASSETS)).ok()?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).ok()?;
            let Ok(name) = entry.name().map(|name| name.to_string()) else {
                continue;
            };
            if name.contains("..") {
                continue;
            }
            let out = dir.join(name.trim_start_matches('/'));
            if entry.is_dir() {
                std::fs::create_dir_all(&out).ok();
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            let mut sink = std::fs::File::create(&out).ok()?;
            std::io::copy(&mut entry, &mut sink).ok()?;
        }
        std::fs::write(&stamp, STAMP).ok()?;
        Some(dir)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The URL the viewer is opened at: the document as a URL of its own, whether a row holds two
    /// pages, and which way round they read.
    fn viewer_url(name: &str, spread: bool) -> String {
        let file = utf8_percent_encode(name, URL_SET).to_string();
        let document = format!("https://{DOC_HOST}/{file}");
        let query = utf8_percent_encode(&document, URL_SET).to_string();
        let spread = u8::from(spread);
        let dir = if crate::prefs::pdf_rtl() { "rtl" } else { "ltr" };
        format!("https://{VIEWER_HOST}/viewer.html?doc={query}&spread={spread}&dir={dir}")
    }

    fn run(receiver: Receiver<Ask>) {
        // SAFETY: this thread owns the browser for its whole life.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let outcome = serve(receiver);
        if let Err(error) = outcome {
            log::warn!("the pane's PDF surface is unavailable: {error}");
            BROKEN.store(true, Ordering::Relaxed);
        }
        // SAFETY: the apartment this thread opened above.
        unsafe { CoUninitialize() };
    }

    fn serve(receiver: Receiver<Ask>) -> windows::core::Result<()> {
        let class = windows::core::w!("ArkePdfSurface");
        // SAFETY: module handle of this exe; the class struct and its strings outlive the call.
        let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }?.into();
        // SAFETY: a stock object, owned by the system and never freed.
        let paper = HBRUSH(unsafe { GetStockObject(WHITE_BRUSH) }.0);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            hbrBackground: paper,
            ..WNDCLASSW::default()
        };
        // SAFETY: wc is fully initialized.
        if unsafe { RegisterClassW(&raw const wc) } == 0 {
            return Err(windows::core::Error::from_thread());
        }

        let mut host: Option<Host> = None;
        loop {
            match receiver.recv_timeout(Duration::from_millis(8)) {
                Ok(Ask::Show {
                    owner,
                    frame,
                    path,
                    spread,
                }) => {
                    if host.is_none() {
                        host = Some(Host::open(owner, class, instance, frame)?);
                    }
                    let Some(host) = host.as_mut() else {
                        continue;
                    };
                    host.show(&path, spread)?;
                    host.place(frame);
                    host.pump();
                }
                Ok(Ask::Hide) => {
                    if let Some(host) = host.as_mut() {
                        host.hide();
                        host.pump();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(host) = host.as_mut() {
                        host.pump();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    /// One browser, one window of its own over the pane, one document at a time.
    ///
    /// The window is a popup owned by Arke's window rather than a child of it: Arke draws with a
    /// swap chain, and a child window underneath one is never seen. Owned, it stays above the
    /// window it belongs to, goes with it when it is minimized, and is left out of the task bar.
    struct Host {
        owner: HWND,
        window: HWND,
        controller: ICoreWebView2Controller,
        webview: ICoreWebView2,
        /// The document on show: its path, whether a row holds two pages, and which way round they
        /// read. Any of the three changing is a navigation.
        document: Option<(PathBuf, bool, bool)>,
        /// The pane's frame, in the owner window's client pixels.
        frame: Frame,
        /// Where the window was last put, in screen pixels.
        at: (i32, i32, i32, i32),
        shown: bool,
    }

    impl Host {
        fn open(
            owner: isize,
            class: PCWSTR,
            instance: HINSTANCE,
            frame: Frame,
        ) -> windows::core::Result<Self> {
            let owner = HWND(owner as _);
            // SAFETY: the class is registered on this thread, the owner window outlives the pane,
            // and the window starts hidden: it is placed and shown once the pane has a frame.
            let window = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class,
                    windows::core::w!(""),
                    WS_POPUP,
                    frame.x,
                    frame.y,
                    frame.width.max(1),
                    frame.height.max(1),
                    Some(owner),
                    None,
                    Some(instance),
                    None,
                )
            }?;
            SURFACE_HWND.store(window.0 as isize, Ordering::Relaxed);

            let assets = assets_dir().ok_or_else(windows::core::Error::from_thread)?;
            let profile = profile_dir().ok_or_else(windows::core::Error::from_thread)?;
            std::fs::create_dir_all(&profile).ok();

            let folder = wide(&profile.to_string_lossy());
            let options: ICoreWebView2EnvironmentOptions =
                CoreWebView2EnvironmentOptions::default().into();
            let (sender, receiver) = mpsc::channel();
            CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| {
                    // SAFETY: the folder and options outlive the call, and the handler is the one
                    // this function waits on.
                    unsafe {
                        CreateCoreWebView2EnvironmentWithOptions(
                            PCWSTR::null(),
                            PCWSTR(folder.as_ptr()),
                            Some(&options),
                            &handler,
                        )
                        .map_err(webview2_com::Error::WindowsError)
                    }
                }),
                Box::new(move |error, environment| {
                    error?;
                    let environment = environment.ok_or_else(windows::core::Error::from_thread)?;
                    let _ = sender.send(environment);
                    Ok(())
                }),
            )
            .map_err(|_| windows::core::Error::from_thread())?;
            let environment: ICoreWebView2Environment = receiver
                .recv_timeout(Duration::from_secs(30))
                .map_err(|_| windows::core::Error::from_thread())?;

            let (sender, receiver) = mpsc::channel();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| {
                    // SAFETY: the window outlives the controller, and the handler is waited on
                    // below.
                    unsafe {
                        environment
                            .CreateCoreWebView2Controller(window, &handler)
                            .map_err(webview2_com::Error::WindowsError)
                    }
                }),
                Box::new(move |error, controller| {
                    error?;
                    let controller = controller.ok_or_else(windows::core::Error::from_thread)?;
                    let _ = sender.send(controller);
                    Ok(())
                }),
            )
            .map_err(|_| windows::core::Error::from_thread())?;
            let controller: ICoreWebView2Controller = receiver
                .recv_timeout(Duration::from_secs(30))
                .map_err(|_| windows::core::Error::from_thread())?;
            // SAFETY: the controller was created above and is kept for the surface's life.
            let webview = unsafe { controller.CoreWebView2() }?;

            // A controller starts with empty bounds, and an empty webview shows nothing, so it
            // is given the window's client area before the pane hands it anything to draw.
            let mut client = RECT::default();
            // SAFETY: the window and the controller were made above, on this thread.
            unsafe {
                let _ = GetClientRect(window, &mut client);
                let _ = controller.SetBounds(client);
                let _ = controller.SetIsVisible(true);
            }

            // The viewer's files, and nothing else, come from this host.
            if let Ok(three) = webview.cast::<ICoreWebView2_3>() {
                let host = wide(VIEWER_HOST);
                let folder = wide(&assets.to_string_lossy());
                // SAFETY: both strings outlive the call.
                unsafe {
                    let _ = three.SetVirtualHostNameToFolderMapping(
                        PCWSTR(host.as_ptr()),
                        PCWSTR(folder.as_ptr()),
                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                    );
                }
            }

            // A page that loaded is what lets the pane stop drawing its own; one that did not
            // leaves the pane's own page standing.
            let handler = NavigationCompletedEventHandler::create(Box::new(|_sender, args| {
                let mut arrived = BOOL(0);
                // SAFETY: args belongs to this event.
                let ok = unsafe { args.is_some_and(|a| a.IsSuccess(&mut arrived).is_ok()) };
                let landed = ok && arrived.as_bool();
                LIVE.store(landed, Ordering::Relaxed);
                if landed {
                    // A page that landed settles it, whatever a superseded navigation said.
                    BROKEN.store(false, Ordering::Relaxed);
                    log::info!("pane pdf surface: the page is in the browser");
                } else {
                    log::warn!("pane pdf surface: the page did not load in the browser");
                    BROKEN.store(true, Ordering::Relaxed);
                }
                Ok(())
            }));
            let mut token = Default::default();
            // SAFETY: the handler is registered for the life of the webview.
            unsafe {
                let _ = webview.add_NavigationCompleted(&handler, &mut token);
            }

            // Full screen is the window's, not the pane's surface: the page says when its pages
            // want the whole window, and says so again when the reader leaves.
            let handler = WebMessageReceivedEventHandler::create(Box::new(|_sender, args| {
                let mut raw = PWSTR(std::ptr::null_mut());
                let mut message = String::new();
                if let Some(a) = args {
                    // SAFETY: args belongs to this event, and the string it may write is read and
                    // freed here, not kept.
                    if unsafe { a.TryGetWebMessageAsString(&mut raw) }.is_ok() && !raw.is_null() {
                        // SAFETY: the browser wrote this string and handed it over.
                        message = unsafe { raw.to_string() }.unwrap_or_default();
                        // SAFETY: the string is the browser's to free, and it is copied by now.
                        unsafe { CoTaskMemFree(Some(raw.0 as *const std::ffi::c_void)) };
                    }
                }
                // The page posts a plain string; a message that arrived quoted is read the same.
                let message = message.trim().trim_matches('"');
                match message {
                    "fill" => FILL.store(true, Ordering::Relaxed),
                    "unfill" => FILL.store(false, Ordering::Relaxed),
                    _ => {}
                }
                Ok(())
            }));
            let mut token = Default::default();
            // SAFETY: the handler is registered for the life of the webview.
            unsafe {
                let _ = webview.add_WebMessageReceived(&handler, &mut token);
            }

            log::info!(
                "the pane's PDF surface is up (pdf.js in WebView2): window {:?} of {:?}, \
                 client {}x{}",
                window.0,
                owner.0,
                client.right,
                client.bottom
            );
            Ok(Self {
                owner,
                window,
                controller,
                webview,
                document: None,
                frame,
                at: (i32::MIN, i32::MIN, 0, 0),
                shown: false,
            })
        }

        fn show(&mut self, path: &Path, spread: bool) -> windows::core::Result<()> {
            let folder = path.parent().unwrap_or(Path::new("."));
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Ok(three) = self.webview.cast::<ICoreWebView2_3>() {
                let host = wide(DOC_HOST);
                let folder = wide(&folder.to_string_lossy());
                // SAFETY: both strings outlive the call.
                unsafe {
                    // ALLOW, not DENY_CORS: the viewer page is on the other host, so its fetch of
                    // the document is a cross-origin request that has to be answered with CORS.
                    let _ = three.SetVirtualHostNameToFolderMapping(
                        PCWSTR(host.as_ptr()),
                        PCWSTR(folder.as_ptr()),
                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW,
                    );
                }
            }
            let rtl = crate::prefs::pdf_rtl();
            let changed = self.document.as_ref() != Some(&(path.to_path_buf(), spread, rtl));
            self.document = Some((path.to_path_buf(), spread, rtl));
            if changed {
                LIVE.store(false, Ordering::Relaxed);
                // A new document is a fresh attempt: one navigation that did not land must not
                // keep the pane on its own pages for the rest of the session.
                BROKEN.store(false, Ordering::Relaxed);
                let url = wide(&viewer_url(&name, spread));
                // SAFETY: the URL string outlives the call.
                unsafe { self.webview.Navigate(PCWSTR(url.as_ptr())) }?;
            }
            Ok(())
        }

        fn place(&mut self, frame: Frame) {
            if frame.width <= 0 || frame.height <= 0 {
                return;
            }
            self.frame = frame;
            self.reposition();
            self.settle();
        }

        /// Shows the window once a page is in it, and takes it down while another loads: until the
        /// browser has something to draw, the pane keeps showing the page Arke draws itself.
        fn settle(&mut self) {
            let ready = live();
            // The window's own state, not a remembered one: the card and the pane ask in turn, and
            // whichever asked last must not leave the window down while it is asked for again.
            let visible = unsafe { IsWindowVisible(self.window) }.as_bool();
            if ready == visible {
                self.shown = ready;
                return;
            }
            self.shown = ready;
            // SAFETY: a stale handle only makes the call fail.
            let was = unsafe { ShowWindow(self.window, if ready { SW_SHOWNA } else { SW_HIDE }) };
            let visible = unsafe { IsWindowVisible(self.window) }.as_bool();
            log::info!("pane pdf surface: page in {ready}, window visible {visible}, was {was:?}");
        }

        /// Puts the window where the pane is now: the frame is in the owner's client pixels, the
        /// window in the screen's, so the owner may have moved since the last time.
        fn reposition(&mut self) {
            let frame = self.frame;
            // Full screen gives the pages the whole window: the surface covers the owner's client
            // area, with the pane behind it, instead of the pane's box.
            let (x, y, width, height) = if fill() {
                let mut client = RECT::default();
                // SAFETY: the owner window belongs to this process; a stale handle only fails.
                unsafe {
                    let _ = GetClientRect(self.owner, &mut client);
                }
                (0, 0, client.right - client.left, client.bottom - client.top)
            } else {
                (frame.x, frame.y, frame.width, frame.height)
            };
            let mut corner = POINT { x, y };
            // SAFETY: both windows belong to this process; a stale handle only makes the call fail.
            unsafe {
                let _ = MapWindowPoints(Some(self.owner), None, std::slice::from_mut(&mut corner));
                if (corner.x, corner.y, width, height) == self.at {
                    return;
                }
                self.at = (corner.x, corner.y, width, height);
                let placed = SetWindowPos(
                    self.window,
                    Some(HWND_TOP),
                    corner.x,
                    corner.y,
                    width,
                    height,
                    SWP_NOACTIVATE,
                );
                // The webview fills the window, and the window just changed size.
                let mut client = RECT::default();
                let _ = GetClientRect(self.window, &mut client);
                let _ = self.controller.SetBounds(client);
                let mut rect = RECT::default();
                let _ = GetWindowRect(self.window, &mut rect);
                let visible = IsWindowVisible(self.window).as_bool();
                log::info!(
                    "pane pdf surface: at ({}, {}) {}x{}, window rect {:?}, visible {visible}, \
                     placed {placed:?}",
                    corner.x,
                    corner.y,
                    width,
                    height,
                    rect
                );
            }
        }

        fn hide(&mut self) {
            self.shown = false;
            // A surface that comes back is the pane's again until its page asks otherwise.
            FILL.store(false, Ordering::Relaxed);
            // SAFETY: a stale handle only makes the call fail.
            unsafe {
                let _ = ShowWindow(self.window, SW_HIDE);
            }
        }

        fn pump(&mut self) {
            self.reposition();
            self.settle();
            let mut message = MSG::default();
            // SAFETY: this thread owns the window and the browser that posts to it.
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            // SAFETY: the controller and window are this thread's, and both are closed once.
            unsafe {
                let _ = self.controller.Close();
                let _ = DestroyWindow(self.window);
            }
        }
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> windows::Win32::Foundation::LRESULT {
        // The handle is published for the sake of putting the surface down from outside its own
        // thread, so it is withdrawn with the window it names (see `SURFACE_HWND`).
        if message == windows::Win32::UI::WindowsAndMessaging::WM_DESTROY {
            SURFACE_HWND.store(0, Ordering::Relaxed);
        }
        // SAFETY: the default procedure answers everything this window does not.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }
}

#[cfg(windows)]
pub(crate) use surface::{
    Frame, available, card_open, card_up, hide, hide_card, live, look_up, set_card_up, set_look_up,
    show, show_card,
};

/// Not Windows: there is no browser to hand the pane to, and the pane keeps drawing its own pages.
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    /// Left edge, from the window's client origin.
    pub(crate) x: i32,
    /// Top edge, from the window's client origin.
    pub(crate) y: i32,
    /// Width in pixels.
    pub(crate) width: i32,
    /// Height in pixels.
    pub(crate) height: i32,
}

#[cfg(not(windows))]
pub(crate) fn available() -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn live() -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn show(_owner: isize, _frame: Frame, _path: &std::path::Path, _spread: bool) {}

#[cfg(not(windows))]
pub(crate) fn hide() {}

#[cfg(not(windows))]
pub(crate) fn set_look_up(_up: bool) {}

#[cfg(not(windows))]
pub(crate) fn card_open() -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn set_card_up(_up: bool) {}

#[cfg(not(windows))]
pub(crate) fn card_up() -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn show_card(_owner: isize, _frame: Frame, _path: &std::path::Path, _spread: bool) {}

#[cfg(not(windows))]
pub(crate) fn hide_card() {}
