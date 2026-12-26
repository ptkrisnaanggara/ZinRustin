//! Files opened from the Finder, and the services in its context menu. macOS
//! hands both over as events instead of on the command line, at the start and
//! while the program runs. `packaging/macos/Info.plist` lists the services.

use crate::integrate;
use eframe::egui;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSApplicationLaunchIsDefaultLaunchKey, NSPasteboard,
    NSPasteboardTypeFileURL,
};
use objc2_foundation::{
    NSArray, NSNotification, NSNumber, NSObject, NSObjectProtocol, NSString, NSURL,
};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The command line switch, empty for just opening, and the files.
type Request = (&'static str, Vec<PathBuf>);

static OPENED: Mutex<Request> = Mutex::new(("", Vec::new()));
/// macOS started the program to open a file or run a service.
static FOR_REQUEST: AtomicBool = AtomicBool::new(false);
/// The first such request has arrived.
static REQUESTED: AtomicBool = AtomicBool::new(false);
static WINDOW: Mutex<Option<egui::Context>> = Mutex::new(None);

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and there is no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ZinRustinDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, note: &NSNotification) {
            // SAFETY: a constant of AppKit.
            let key: &AnyObject = unsafe { NSApplicationLaunchIsDefaultLaunchKey };
            let usual = note
                .userInfo()
                .and_then(|info| info.objectForKey(key))
                .and_then(|value| value.downcast::<NSNumber>().ok())
                .is_none_or(|value| value.boolValue());
            FOR_REQUEST.store(!usual, Ordering::Relaxed);
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            let paths = urls
                .iter()
                .filter(|u| u.isFileURL())
                .filter_map(|u| u.path())
                .map(|p| PathBuf::from(p.to_string()));
            REQUESTED.store(true, Ordering::Relaxed);
            OPENED.lock().unwrap().1.extend(paths);
            repaint();
        }
    }

    impl Delegate {
        /// A service was chosen; `NSUserData` in Info.plist holds its switch.
        #[unsafe(method(runAction:userData:error:))]
        fn run_action(
            &self,
            board: &NSPasteboard,
            data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            if let Some(action) = data.and_then(|d| integrate::switch(&d.to_string())) {
                let paths = files(board);
                if !paths.is_empty() {
                    serve(action, paths);
                }
            }
        }
    }
);

fn repaint() {
    if let Some(egui) = &*WINDOW.lock().unwrap() {
        egui.request_repaint();
    }
}

fn files(board: &NSPasteboard) -> Vec<PathBuf> {
    // SAFETY: a constant of AppKit.
    let kind = unsafe { NSPasteboardTypeFileURL };
    let items = board.pasteboardItems();
    items
        .iter()
        .flat_map(|items| items.iter())
        .filter_map(|item| item.stringForType(kind))
        .filter_map(|url| NSURL::URLWithString(&url)?.path())
        .map(|path| PathBuf::from(path.to_string()))
        .collect()
}

/// Runs a service in this window if it was started for that. A window in use
/// is left alone: the service gets a process of its own, as on other systems.
fn serve(action: &'static str, paths: Vec<PathBuf>) {
    let first = !REQUESTED.swap(true, Ordering::Relaxed);
    if first && FOR_REQUEST.load(Ordering::Relaxed) {
        *OPENED.lock().unwrap() = (action, paths);
        repaint();
        return;
    }
    let child = std::env::current_exe().and_then(|program| {
        Command::new(program)
            .arg(action)
            .args(paths)
            .stdin(Stdio::null())
            .spawn()
    });
    match child {
        // Waited for, so that it does not stay behind as a zombie.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => crate::settings::log(&format!("{action}: {e}")),
    }
}

/// Takes what was asked for since the last call.
pub fn opened(egui: &egui::Context) -> Request {
    WINDOW.lock().unwrap().get_or_insert_with(|| egui.clone());
    std::mem::take(&mut *OPENED.lock().unwrap())
}

/// Runs the window with the delegate set before the first event arrives.
/// `services` is false for a window that belongs to one operation: it closes
/// soon, so it must not take requests from the Finder.
pub fn run(
    options: eframe::NativeOptions,
    app: eframe::AppCreator<'_>,
    services: bool,
) -> eframe::Result {
    let event_loop =
        winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let main = MainThreadMarker::new().expect("the window runs on the main thread");
    // SAFETY: a plain NSObject initializer.
    let delegate: Retained<Delegate> =
        unsafe { msg_send![super(Delegate::alloc(main).set_ivars(())), init] };
    // The application keeps only a weak reference; `delegate` outlives the loop.
    let application = NSApplication::sharedApplication(main);
    application.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    if services {
        // SAFETY: the delegate has the method that Info.plist names.
        unsafe { application.setServicesProvider(Some(&delegate)) };
    }
    let mut native = eframe::create_native("zinrustin", options, app, &event_loop);
    event_loop.run_app(&mut native)?;
    Ok(())
}
