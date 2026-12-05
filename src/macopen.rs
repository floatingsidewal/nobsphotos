//! macOS: receive files from Finder (double-click, Open With, drop on the Dock icon).
//!
//! Finder sends these as an "open documents" Apple Event, not as arguments, and
//! winit has no hook for it. AppKit installs its own handlers while launching and
//! then posts NSApplicationWillFinishLaunchingNotification, so we install our
//! handler from that notification: it then wins, and it stays for later opens.
//! The handler queues the paths; the app picks them up each frame.

use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{class, define_class, msg_send, sel, ClassType};
use std::ffi::{c_char, CStr};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static QUEUE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

const AE_CORE: u32 = u32::from_be_bytes(*b"aevt");
const AE_OPEN_DOCS: u32 = u32::from_be_bytes(*b"odoc");
const KEY_DIRECT: u32 = u32::from_be_bytes(*b"----");

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "NBPOpenHandler"]
    struct Handler;

    impl Handler {
        #[unsafe(method(willFinishLaunching:))]
        fn will_finish(&self, _note: *mut AnyObject) {
            unsafe {
                let mgr: *mut AnyObject = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
                let _: () = msg_send![
                    mgr,
                    setEventHandler: self,
                    andSelector: sel!(handleOpen:withReply:),
                    forEventClass: AE_CORE,
                    andEventID: AE_OPEN_DOCS
                ];
            }
        }

        #[unsafe(method(handleOpen:withReply:))]
        fn handle_open(&self, event: *mut AnyObject, _reply: *mut AnyObject) {
            let paths = unsafe { event_paths(event) };
            if paths.is_empty() {
                return;
            }
            QUEUE.lock().unwrap().extend(paths);
            if let Some(ctx) = CTX.get() {
                ctx.request_repaint();
            }
        }
    }
);

unsafe fn event_paths(event: *mut AnyObject) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if event.is_null() {
        return out;
    }
    unsafe {
        let list: *mut AnyObject = msg_send![event, paramDescriptorForKeyword: KEY_DIRECT];
        if list.is_null() {
            return out;
        }
        let n: isize = msg_send![list, numberOfItems];
        let items: Vec<*mut AnyObject> = if n == 0 {
            vec![list] // a single document arrives as a bare file URL descriptor
        } else {
            (1..=n).map(|i| msg_send![list, descriptorAtIndex: i]).collect()
        };
        for item in items {
            if item.is_null() {
                continue;
            }
            let url: *mut AnyObject = msg_send![item, fileURLValue];
            if url.is_null() {
                continue;
            }
            let path: *mut AnyObject = msg_send![url, path];
            if path.is_null() {
                continue;
            }
            let c: *const c_char = msg_send![path, UTF8String];
            if !c.is_null() {
                out.push(PathBuf::from(CStr::from_ptr(c).to_string_lossy().into_owned()));
            }
        }
    }
    out
}

/// Call once from main, before the event loop starts.
pub fn install() {
    autoreleasepool(|_| unsafe {
        let handler: *mut AnyObject = msg_send![Handler::class(), new];
        // Lives for the whole process: Apple Event and notification registrations
        // don't retain their targets.
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name: *mut AnyObject = msg_send![
            class!(NSString),
            stringWithUTF8String: c"NSApplicationWillFinishLaunchingNotification".as_ptr()
        ];
        let _: () = msg_send![
            center,
            addObserver: handler,
            selector: sel!(willFinishLaunching:),
            name: name,
            object: std::ptr::null_mut::<AnyObject>()
        ];
    });
}

/// Lets the handler wake the UI when files arrive.
pub fn set_context(ctx: &eframe::egui::Context) {
    let _ = CTX.set(ctx.clone());
}

/// Files Finder asked us to open since the last call.
pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut *QUEUE.lock().unwrap())
}
