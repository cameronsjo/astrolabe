//! FORK(browser): spike for the browser pane on GPUI's `NativeView`.
//!
//! A `WKWebView` is placed in a pane through `gpui::NativeView`, which
//! composites the page *under* GPUI's content. Two GPUI elements are then
//! painted after it: a badge inside the pane and a menu that crosses from the
//! sidebar onto the page. Today's browser pane is a child `NSView` above the
//! window, so the window has to cover the page with a placeholder whenever an
//! overlay opens; this shows that overlays can draw over a live page instead.
//!
//! What it checks, in order:
//! 1. `NativeView::new` accepts the web view (macOS composites native views).
//! 2. The page finishes loading.
//! 3. GPUI shows the view and gives it the pane's frame.
//! 4. WebKit's own snapshot of the page has the page's color.
//! 5. GPUI's frame has the badge and the menu, painted over the page.
//! 6. A screen capture of the window (the composited result: page under,
//!    GPUI over) has the page, the badge, and the menu where they belong.
//!    It needs screen-recording permission; without it the step is reported
//!    and skipped unless `ASTROLABE_NATIVE_VIEW_REQUIRE_CAPTURE` is set. The
//!    capture is saved to `target/native-view-spike.png` either way.
//! 7. The view is kept in a thread-local, as the browser pane keeps its own, and
//!    let go in a quit hook: that takes the page out of the window, and the
//!    process then exits normally. The checks run in a child process, because
//!    quitting ends the process: the parent needs a clean exit and check 7's line.
//! 8. The helper window for hidden pages (`src/browser/offscreen.rs`, included
//!    here) goes back off screen after something moves it, and a page in it
//!    still draws at its near-zero opacity. Runs before 7, which quits.
//! 9. The page is in what the window tells accessibility clients, beside GPUI's
//!    controls (`src/browser/page_a11y.rs`, included here): in the tree, and under a
//!    point on it but not under the menu over it.
//!
//! macOS only, with `--features browser-webkit` and `ASTROLABE_NATIVE_VIEW_TEST=1`
//! (it opens a real window); a no-op everywhere else, so `ci.yml` can run every
//! test file. `.github/workflows/fork-browser.yml` runs it.

/// The app's guard, for `offscreen.rs`: here a panic may end the test.
#[cfg(all(target_os = "macos", feature = "browser-webkit"))]
mod fork {
    pub mod guard {
        pub fn run<R>(_: &str, _: impl FnOnce() -> R, body: impl FnOnce() -> R) -> R {
            body()
        }
        pub fn quiet(_: &str, body: impl FnOnce()) {
            body();
        }
    }
}

#[cfg(all(target_os = "macos", feature = "browser-webkit"))]
#[path = "../src/browser/offscreen.rs"]
mod offscreen;

#[cfg(all(target_os = "macos", feature = "browser-webkit"))]
#[path = "../src/browser/page_a11y.rs"]
mod page_a11y;

#[cfg(all(target_os = "macos", feature = "browser-webkit"))]
mod spike {
    use gpui::{
        App, AppContext as _, Bounds, Context, NativeView, Render, Window, WindowBounds,
        WindowOptions, div, point, prelude::*, px, rgb, size,
    };
    use objc2::{
        class, msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyObject, Bool},
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use std::{
        cell::RefCell,
        ffi::{CStr, c_void},
        path::PathBuf,
        ptr::{self, NonNull},
        time::{Duration, Instant},
    };

    #[link(name = "WebKit", kind = "framework")]
    unsafe extern "C" {}

    const WIDTH: f32 = 480.;
    const HEIGHT: f32 = 320.;
    /// The sidebar's width; the pane (and the page) take the rest.
    const SIDEBAR: f32 = 160.;
    const SIDEBAR_COLOR: u32 = 0x1e2a38;
    /// Inside the pane, painted after the page.
    const BADGE: (f32, f32, f32) = (20., 20., 60.);
    const BADGE_COLOR: u32 = 0xff0000;
    /// In window coordinates, from the sidebar across the page's left edge.
    const MENU: (f32, f32, f32, f32) = (120., 140., 160., 80.);
    const MENU_COLOR: u32 = 0xffcc00;
    const PAGE_COLOR: u32 = 0x00ff00;
    const PAGE: &CStr = cr#"<!doctype html>
<html><body style="margin:0;background:#00ff00;height:100vh"></body></html>"#;

    thread_local! {
        /// Where the page's native view lives, like `VIEWS` in `src/browser/view.rs`.
        static PAGE_VIEW: RefCell<Option<NativeView>> = const { RefCell::new(None) };
    }

    struct Spike {
        web_view: Retained<AnyObject>,
    }

    impl Spike {
        fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
            // SAFETY: WKWebView is a view class in the linked WebKit framework,
            // windows are opened on the main thread, and the view is in no other
            // view hierarchy.
            unsafe {
                let web_view: Allocated<AnyObject> = msg_send![class!(WKWebView), alloc];
                let web_view: Retained<AnyObject> = msg_send![web_view, init];
                let _: *mut AnyObject = msg_send![
                    &*web_view,
                    loadHTMLString: &*ns_string(PAGE),
                    baseURL: ptr::null::<AnyObject>()
                ];
                let page = NativeView::new(NonNull::from(&*web_view).cast::<c_void>(), window, cx)
                    .unwrap_or_else(|e| fail(&format!("1. NativeView::new refused the web view: {e:#}")));
                page.set_background(rgb(PAGE_COLOR), cx);
                println!("ok 1. NativeView::new accepted the WKWebView");
                PAGE_VIEW.set(Some(page));
                // 7. Quit lets go of the view while the window is still there.
                let quitting = web_view.clone();
                cx.on_app_quit(move |_, _| {
                    // The page's superview: null once GPUI has let go of it.
                    let superview = || -> *mut AnyObject { msg_send![&*quitting, superview] };
                    if superview().is_null() {
                        fail("7. the web view left the window before the quit hook ran");
                    }
                    drop(PAGE_VIEW.take());
                    if !superview().is_null() {
                        fail("7. dropping the native view at quit left the web view in the window");
                    }
                    println!("{QUIT_OK}");
                    async {}
                })
                .detach();
                Self { web_view }
            }
        }
    }

    impl Render for Spike {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (bx, by, bs) = BADGE;
            let (mx, my, mw, mh) = MENU;
            div()
                .size_full()
                .relative()
                .flex()
                .child(div().flex_none().w(px(SIDEBAR)).h_full().bg(rgb(SIDEBAR_COLOR)))
                .child(
                    // The pane: the page, then the badge painted after it.
                    div()
                        .flex_1()
                        .h_full()
                        .relative()
                        .children(PAGE_VIEW.with_borrow(Clone::clone))
                        .child(div().absolute().left(px(bx)).top(px(by)).size(px(bs)).bg(rgb(BADGE_COLOR))),
                )
                // Painted last, across the sidebar and the page. It takes the mouse, as
                // the app's menus do: one that didn't would leave its points to the page.
                .child(div().occlude().absolute().left(px(mx)).top(px(my)).w(px(mw)).h(px(mh)).bg(rgb(MENU_COLOR)))
        }
    }

    /// Set for the child process that runs the checks.
    const CHILD: &str = "ASTROLABE_NATIVE_VIEW_CHILD";
    const QUIT_OK: &str = "ok 7. quit took the page out of the window";

    pub fn run() {
        if std::env::var_os(CHILD).is_some() {
            return run_checks();
        }
        let exe = std::env::current_exe().unwrap_or_else(|e| fail(&format!("no path to this test: {e}")));
        let out = std::process::Command::new(exe)
            .env(CHILD, "1")
            .stderr(std::process::Stdio::inherit())
            .output()
            .unwrap_or_else(|e| fail(&format!("cannot start the checks: {e}")));
        let text = String::from_utf8_lossy(&out.stdout);
        print!("{text}");
        if !out.status.success() {
            fail(&format!("the checks ended with {}", out.status));
        }
        if !text.contains(QUIT_OK) {
            fail("7. the quit hook never ran");
        }
        println!("native view spike: passed");
    }

    fn run_checks() {
        gpui_platform::application().run(|cx: &mut App| {
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(80.), px(80.)),
                            size(px(WIDTH), px(HEIGHT)),
                        ))),
                        show: true,
                        focus: false,
                        titlebar: None,
                        ..Default::default()
                    },
                    |window, cx| cx.new(|cx| Spike::new(window, cx)),
                )
                .unwrap_or_else(|e| fail(&format!("cannot open the window: {e:#}")));
            cx.spawn(async move |cx| {
                let executor = cx.background_executor().clone();
                let wait = |ms| executor.timer(Duration::from_millis(ms));

                // 2. The page loads.
                let start = Instant::now();
                loop {
                    let loaded = window
                        .update(cx, |spike, window, _| {
                            window.refresh();
                            // SAFETY: a live WKWebView, on the main thread.
                            unsafe {
                                let loading: Bool = msg_send![&*spike.web_view, isLoading];
                                let progress: f64 = msg_send![&*spike.web_view, estimatedProgress];
                                !loading.as_bool() && progress >= 1.0
                            }
                        })
                        .unwrap();
                    if loaded {
                        break;
                    }
                    if start.elapsed() > Duration::from_secs(15) {
                        fail("2. the page did not finish loading in 15s");
                    }
                    wait(100).await;
                }
                println!("ok 2. the page loaded in {:?}", start.elapsed());
                // Let a few frames place the view and paint the page.
                for _ in 0..10 {
                    window.update(cx, |_, window, _| window.refresh()).unwrap();
                    wait(100).await;
                }

                // 3. GPUI shows the view, with the pane's frame.
                let (window_number, frame) = window
                    .update(cx, |spike, _, _| unsafe { placement(&spike.web_view) })
                    .unwrap();
                let (fx, fw, fh) = (frame.origin.x, frame.size.width, frame.size.height);
                let pane_w = f64::from(WIDTH - SIDEBAR);
                if (fx - f64::from(SIDEBAR)).abs() > 1. || (fw - pane_w).abs() > 1. || (fh - f64::from(HEIGHT)).abs() > 1. {
                    fail(&format!("3. the page's frame is {frame:?}, the pane is x={SIDEBAR} {pane_w}x{HEIGHT}"));
                }
                println!("ok 3. GPUI shows the page in the pane's frame: x={fx} {fw}x{fh}");

                // 4. WebKit's snapshot of the page has the page's color.
                let (sender, receiver) = async_channel::bounded::<Option<Vec<u8>>>(1);
                window
                    .update(cx, |spike, _, _| unsafe { snapshot(&spike.web_view, sender) })
                    .unwrap();
                let tiff = receiver.recv().await.ok().flatten()
                    .unwrap_or_else(|| fail("4. WebKit returned no snapshot of the page"));
                let page = image::load_from_memory_with_format(&tiff, image::ImageFormat::Tiff)
                    .unwrap_or_else(|e| fail(&format!("4. cannot read the page snapshot: {e}")))
                    .to_rgba8();
                let p = page.get_pixel(page.width() / 2, page.height() / 2).0;
                if !near(p, PAGE_COLOR) {
                    fail(&format!("4. the page snapshot's middle is {p:?}, not the page's color"));
                }
                println!("ok 4. WebKit rendered the page ({}x{} snapshot, middle {p:?})", page.width(), page.height());

                // 5. GPUI's own frame: the badge and the menu over the page.
                let frame_image = window
                    .update(cx, |_, window, _| window.render_to_image())
                    .unwrap()
                    .unwrap_or_else(|e| fail(&format!("5. cannot capture GPUI's frame: {e:#}")));
                let scale = frame_image.width() as f32 / WIDTH;
                let at = |x: f32, y: f32| frame_image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
                let (bx, by, bs) = BADGE;
                let (_, my, _, mh) = MENU;
                let badge = at(SIDEBAR + bx + bs / 2., by + bs / 2.);
                let menu_on_page = at(SIDEBAR + 20., my + mh / 2.);
                let sidebar = at(SIDEBAR / 2., 40.);
                let page_area = at(SIDEBAR + 240., 260.);
                println!("   GPUI frame (scale {scale}): badge {badge:?}, menu over the page {menu_on_page:?}, sidebar {sidebar:?}, page area {page_area:?}");
                if !near(badge, BADGE_COLOR) || !near(menu_on_page, MENU_COLOR) || !near(sidebar, SIDEBAR_COLOR) {
                    fail("5. GPUI's frame is missing the badge, the menu or the sidebar");
                }
                println!("ok 5. GPUI painted the badge and the menu where the page is");

                // 6. The composited window, as the person sees it.
                let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/native-view-spike.png");
                match capture(window_number, &path) {
                    Err(e) => skip_or_fail(&format!("6. screen capture failed: {e}")),
                    Ok(shot) => {
                        let scale = shot.width() as f32 / WIDTH;
                        let at = |x: f32, y: f32| shot.get_pixel((x * scale) as u32, (y * scale) as u32).0;
                        let page = at(SIDEBAR + 240., 260.);
                        let badge = at(SIDEBAR + bx + bs / 2., by + bs / 2.);
                        let menu_on_page = at(SIDEBAR + 20., my + mh / 2.);
                        let sidebar = at(SIDEBAR / 2., 40.);
                        println!("   capture {}x{} (scale {scale}): page {page:?}, badge {badge:?}, menu over the page {menu_on_page:?}, sidebar {sidebar:?}; saved {}", shot.width(), shot.height(), path.display());
                        if near(page, PAGE_COLOR) && near(badge, BADGE_COLOR) && near(menu_on_page, MENU_COLOR) {
                            println!("ok 6. on screen: the live page under GPUI, the badge and the menu over it");
                        } else if !near(sidebar, SIDEBAR_COLOR) {
                            skip_or_fail("6. the capture doesn't show this window (no screen-recording permission?)");
                        } else {
                            fail("6. the window is on screen, but the page doesn't show under GPUI's content");
                        }
                    }
                }

                // 9. Accessibility clients see the page.
                // Asked for as macOS does, not from inside an update: GPUI then
                // says that every point is its own.
                let web_view = window.update(cx, |spike, _, _| spike.web_view.clone()).unwrap();
                // SAFETY: a live view in this window, on the main thread.
                unsafe { accessible(&web_view) };

                // 8. The helper window for hidden pages.
                let mtm = objc2::MainThreadMarker::new().unwrap_or_else(|| fail("8. not on the main thread"));
                let host = crate::offscreen::OffscreenHost::new(mtm, NSSize::new(320., 200.), crate::offscreen::ALPHA);
                let home = host.frame().origin;
                host.grow_to(NSSize::new(400., 300.));
                if host.frame().origin != home || home.x > -10000. || home.y > -10000. {
                    fail(&format!("8. the helper window is at {:?}, made at {home:?}", host.frame()));
                }
                // SAFETY: main-thread AppKit and WebKit calls on live objects.
                let hidden_page = unsafe { parked_page(&host) };
                let start = Instant::now();
                loop {
                    let loaded = unsafe {
                        let loading: Bool = msg_send![&*hidden_page, isLoading];
                        let progress: f64 = msg_send![&*hidden_page, estimatedProgress];
                        !loading.as_bool() && progress >= 1.0
                    };
                    if loaded {
                        break;
                    }
                    if start.elapsed() > Duration::from_secs(15) {
                        fail("8. the page in the helper window did not load in 15s");
                    }
                    wait(100).await;
                }
                // Something puts the window on screen; the display-change notice sends it back.
                host.setFrameOrigin(NSPoint::new(100., 100.));
                if host.frame().origin.x != 100. {
                    fail(&format!("8. could not move the helper window for the check: {:?}", host.frame()));
                }
                unsafe {
                    let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
                    let name = ns_string(c"NSApplicationDidChangeScreenParametersNotification");
                    let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
                    let _: () = msg_send![&*center, postNotificationName: &*name, object: &*app];
                }
                if host.frame().origin != home {
                    fail(&format!("8. the helper window stayed at {:?} after the displays changed", host.frame()));
                }
                // The page recolors itself in animation frames, then says so in its title.
                unsafe {
                    let script = ns_string(c"requestAnimationFrame(() => { document.body.style.background = '#0000ff'; requestAnimationFrame(() => requestAnimationFrame(() => { document.title = 'drew ' + document.visibilityState; })); }); 0");
                    let _: () = msg_send![&*hidden_page, evaluateJavaScript: &*script, completionHandler: ptr::null::<AnyObject>()];
                }
                let start = Instant::now();
                loop {
                    let drew = unsafe {
                        let title: *mut AnyObject = msg_send![&*hidden_page, title];
                        let want = ns_string(c"drew visible");
                        !title.is_null() && {
                            let same: Bool = msg_send![title, isEqualToString: &*want];
                            same.as_bool()
                        }
                    };
                    if drew {
                        break;
                    }
                    if start.elapsed() > Duration::from_secs(10) {
                        fail("8. the page in the helper window ran no animation frames, or reads hidden");
                    }
                    wait(100).await;
                }
                let (sender, receiver) = async_channel::bounded::<Option<Vec<u8>>>(1);
                unsafe { snapshot(&hidden_page, sender) };
                let tiff = receiver.recv().await.ok().flatten()
                    .unwrap_or_else(|| fail("8. WebKit returned no snapshot from the helper window"));
                let shot = image::load_from_memory_with_format(&tiff, image::ImageFormat::Tiff)
                    .unwrap_or_else(|e| fail(&format!("8. cannot read the snapshot: {e}")))
                    .to_rgba8();
                let p = shot.get_pixel(shot.width() / 2, shot.height() / 2).0;
                if !near(p, 0x0000ff) {
                    fail(&format!("8. the helper window's page snapshot is {p:?}, not its new color"));
                }
                host.orderOut(None);
                host.close();
                println!("ok 8. the helper window went back off screen and its page still draws at {} opacity", crate::offscreen::ALPHA);
                println!("native view spike: checks 1 to 6, 8 and 9 passed; quitting");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    /// A page in the helper window, set up as the browser pane's agent pages
    /// are (`keep_visible_when_covered` in `src/browser/webkit.rs`).
    ///
    /// # Safety
    /// Called on the main thread.
    unsafe fn parked_page(host: &crate::offscreen::OffscreenHost) -> Retained<AnyObject> {
        unsafe {
            let page: Allocated<AnyObject> = msg_send![class!(WKWebView), alloc];
            let page: Retained<AnyObject> = msg_send![page, init];
            let supported: bool = msg_send![&*page, respondsToSelector: objc2::sel!(_setWindowOcclusionDetectionEnabled:)];
            if supported {
                let _: () = msg_send![&*page, _setWindowOcclusionDetectionEnabled: false];
            }
            let content: *mut AnyObject = msg_send![host, contentView];
            let _: () = msg_send![content, addSubview: &*page];
            let _: () = msg_send![&*page, setFrame: NSRect::new(NSPoint::new(0., 0.), NSSize::new(320., 200.))];
            let _: *mut AnyObject = msg_send![&*page, loadHTMLString: &*ns_string(PAGE), baseURL: ptr::null::<AnyObject>()];
            page
        }
    }

    /// # Safety
    /// `web_view` is a live view in a GPUI window, on the main thread.
    unsafe fn accessible(web_view: &AnyObject) {
        fn pages(_: &objc2_app_kit::NSView) -> Vec<Retained<objc2_app_kit::NSView>> {
            PAGE.with_borrow(|page| page.iter().cloned().collect())
        }
        thread_local! {
            static PAGE: RefCell<Option<Retained<objc2_app_kit::NSView>>> = const { RefCell::new(None) };
        }
        unsafe {
            let page: Retained<objc2_app_kit::NSView> = Retained::retain(ptr::from_ref(web_view).cast_mut().cast()).unwrap();
            let window = page.window().unwrap_or_else(|| fail("9. the page is in no window"));
            let content = window.contentView().unwrap_or_else(|| fail("9. the window has no content view"));
            let page_ptr = ptr::from_ref(web_view);
            let children = || -> Vec<Retained<AnyObject>> {
                let children: Option<Retained<objc2_foundation::NSArray<AnyObject>>> = msg_send![&*content, accessibilityChildren];
                children.map_or_else(Vec::new, |c| c.iter().collect())
            };
            let has_page = || children().iter().any(|child| ptr::eq(&**child, page_ptr));
            let own = children().len();
            if has_page() {
                fail("9. AccessKit's view lists the page by itself now: src/browser/page_a11y.rs can go");
            }
            PAGE.set(Some(page.clone()));
            crate::page_a11y::show(&content, pages);
            crate::page_a11y::show(&content, pages); // each window asks; only the first counts
            if !has_page() {
                fail("9. the page is not among the window's accessibility children");
            }
            println!("   accessibility children: {own} of GPUI's, {} with the page", children().len());
            if children().len() != own + 1 {
                fail("9. adding the page changed GPUI's own accessibility children");
            }

            // Points from the window's top left, asked for in screen coordinates.
            let under = |x: f32, y: f32| -> bool {
                let at = window.convertPointToScreen(NSPoint::new(f64::from(x), f64::from(HEIGHT - y)));
                let hit: Option<Retained<AnyObject>> = msg_send![&*content, accessibilityHitTest: at];
                // The page answers with itself or something in it, never one of GPUI's nodes.
                hit.is_some_and(|hit| {
                    println!("   accessibility at {x},{y}: {:?}", hit.class().name());
                    !hit.class().name().to_bytes().starts_with(b"AccessKit")
                })
            };
            if !under(SIDEBAR + 240., 260.) {
                fail("9. a point on the page is not the page's to accessibility clients");
            }
            let (_, my, _, mh) = MENU;
            if under(SIDEBAR + 20., my + mh / 2.) {
                fail("9. a point on the menu over the page is the page's to accessibility clients");
            }

            PAGE.set(None);
            if has_page() {
                fail("9. a page the caller leaves out is still listed");
            }
        }
        println!("ok 9. accessibility clients see the page, and GPUI's controls over it");
    }

    /// The window's number and the web view's frame in window coordinates.
    ///
    /// # Safety
    /// `web_view` is a live view, on the main thread.
    unsafe fn placement(web_view: &AnyObject) -> (isize, NSRect) {
        unsafe {
            let superview: *mut AnyObject = msg_send![web_view, superview];
            if superview.is_null() {
                fail("3. GPUI never put the web view in the window");
            }
            let hidden: Bool = msg_send![web_view, isHiddenOrHasHiddenAncestor];
            if hidden.as_bool() {
                fail("3. GPUI left the web view hidden");
            }
            let ns_window: *mut AnyObject = msg_send![web_view, window];
            if ns_window.is_null() {
                fail("3. the web view is in no window");
            }
            let number: isize = msg_send![ns_window, windowNumber];
            let bounds: NSRect = msg_send![web_view, bounds];
            let frame: NSRect = msg_send![web_view, convertRect: bounds, toView: ptr::null_mut::<AnyObject>()];
            (number, frame)
        }
    }

    /// Asks WebKit for a snapshot of the page; sends its TIFF bytes.
    ///
    /// # Safety
    /// `web_view` is a live WKWebView, on the main thread.
    unsafe fn snapshot(web_view: &AnyObject, sender: async_channel::Sender<Option<Vec<u8>>>) {
        let done = block2::RcBlock::new(move |image: *mut AnyObject, _error: *mut AnyObject| {
            let bytes = (!image.is_null()).then(|| unsafe {
                let data: *mut AnyObject = msg_send![image, TIFFRepresentation];
                // `-[NSData bytes]` is `const void *`; objc2 checks the type code.
                let ptr: *const c_void = msg_send![data, bytes];
                let len: usize = msg_send![data, length];
                std::slice::from_raw_parts(ptr.cast::<u8>(), len).to_vec()
            });
            sender.try_send(bytes).ok();
        });
        unsafe {
            let _: () = msg_send![
                web_view,
                takeSnapshotWithConfiguration: ptr::null::<AnyObject>(),
                completionHandler: &*done
            ];
        }
    }

    fn capture(window_number: isize, path: &PathBuf) -> Result<image::RgbaImage, String> {
        let _ = std::fs::remove_file(path);
        let out = std::process::Command::new("screencapture")
            .args(["-x", "-o", &format!("-l{window_number}")])
            .arg(path)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() || !path.exists() {
            return Err(format!("{} {}", out.status, String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(image::open(path).map_err(|e| e.to_string())?.to_rgba8())
    }

    fn ns_string(text: &CStr) -> Retained<AnyObject> {
        // SAFETY: a valid, nul-terminated UTF-8 string.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    /// Within a few levels of `color` per channel (color management on capture).
    fn near(p: [u8; 4], color: u32) -> bool {
        let c = rgb(color);
        let want = [c.r, c.g, c.b].map(|v| (v * 255.).round() as i32);
        p[3] > 200 && (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() <= 40)
    }

    fn skip_or_fail(message: &str) {
        if std::env::var_os("ASTROLABE_NATIVE_VIEW_REQUIRE_CAPTURE").is_some() {
            fail(message);
        }
        println!("skip {message}");
    }

    fn fail(message: &str) -> ! {
        eprintln!("FAIL {message}");
        std::process::exit(1);
    }
}

fn main() {
    #[cfg(all(target_os = "macos", feature = "browser-webkit"))]
    if std::env::var_os("ASTROLABE_NATIVE_VIEW_TEST").is_some() {
        return spike::run();
    }
    println!("fork_native_view: skipped (runs on macOS with --features browser-webkit and ASTROLABE_NATIVE_VIEW_TEST=1)");
}
