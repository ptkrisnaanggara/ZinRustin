//! Files opened from the Finder. macOS hands them over as an event instead
//! of on the command line, both at the start and while the program runs.

use eframe::egui;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};
use std::path::PathBuf;
use std::sync::Mutex;

static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static WINDOW: Mutex<Option<egui::Context>> = Mutex::new(None);

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and there is no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ZinRustinDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            let paths = urls
                .iter()
                .filter(|u| u.isFileURL())
                .filter_map(|u| u.path())
                .map(|p| PathBuf::from(p.to_string()));
            OPENED.lock().unwrap().extend(paths);
            if let Some(egui) = &*WINDOW.lock().unwrap() {
                egui.request_repaint();
            }
        }
    }
);

/// Takes the files opened since the last call.
pub fn opened(egui: &egui::Context) -> Vec<PathBuf> {
    WINDOW.lock().unwrap().get_or_insert_with(|| egui.clone());
    std::mem::take(&mut *OPENED.lock().unwrap())
}

/// Runs the window with the delegate set before the first event arrives.
pub fn run(options: eframe::NativeOptions, app: eframe::AppCreator<'_>) -> eframe::Result {
    let event_loop =
        winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let main = MainThreadMarker::new().expect("the window runs on the main thread");
    // SAFETY: a plain NSObject initializer.
    let delegate: Retained<Delegate> =
        unsafe { msg_send![super(Delegate::alloc(main).set_ivars(())), init] };
    // The application keeps only a weak reference; `delegate` outlives the loop.
    NSApplication::sharedApplication(main).setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    let mut native = eframe::create_native("zinrustin", options, app, &event_loop);
    event_loop.run_app(&mut native)?;
    Ok(())
}
