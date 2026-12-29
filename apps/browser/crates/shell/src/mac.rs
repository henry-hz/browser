//! What CEF needs from the app on macOS: the framework loaded from inside the
//! bundle, the helper sandbox, an `NSApplication` that tracks event sending, and
//! a menu (without one ⌘C, ⌘V and ⌘Q do nothing).

use cef::application_mac::{CefAppProtocol, CrAppControlProtocol, CrAppProtocol};
use cef::{args::Args, library_loader::LibraryLoader, sandbox::Sandbox};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::{NSObjectProtocol, NSString};
use std::cell::Cell;

/// Keep this alive for as long as CEF is used.
pub struct Cef {
    _loader: LibraryLoader,
    _sandbox: Option<Sandbox>,
}

/// Whether this is one of the helper apps in `Contents/Frameworks`. Decided by
/// where the executable is, never by its arguments, which anyone can write.
pub fn is_helper() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    // <app>/Contents/Frameworks/<name> Helper….app/Contents/MacOS/<name> Helper…
    exe.ancestors().nth(3).is_some_and(|app| {
        app.extension().is_some_and(|e| e == "app")
            && app.file_name().is_some_and(|n| n.to_string_lossy().contains(" Helper"))
            && app.parent().is_some_and(|d| d.ends_with("Contents/Frameworks"))
    })
}

/// Chromium switches such as --remote-debugging-port or --proxy-server would
/// bypass the policy. If the browser was started with any argument, start it
/// again with none, so that CEF never sees them. Does not return in that case.
/// Helpers keep theirs: `main` never lets a helper become the browser.
pub fn drop_arguments() {
    use std::os::unix::process::CommandExt;
    let mut args = std::env::args_os().skip(1).peekable();
    if is_helper() || args.peek().is_none() {
        return;
    }
    let error = std::env::current_exe().map(|exe| std::process::Command::new(exe).exec());
    eprintln!("cannot restart without arguments: {error:?}");
    std::process::exit(1);
}

pub fn load_cef() -> Cef {
    let helper = is_helper();
    let exe = std::env::current_exe().expect("no path to this executable");
    let sandbox = helper.then(|| {
        let mut sandbox = Sandbox::new();
        sandbox.initialize(Args::new().as_main_args());
        sandbox
    });
    let loader = LibraryLoader::new(&exe, helper);
    assert!(loader.load(), "cannot load the Chromium Embedded Framework");
    Cef { _loader: loader, _sandbox: sandbox }
}

#[derive(Default)]
struct Ivars {
    handling_send_event: Cell<Bool>,
}

define_class!(
    // SAFETY: NSApplication allows subclassing; no Drop.
    #[unsafe(super(NSApplication))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct SafeApplication;

    unsafe impl NSObjectProtocol for SafeApplication {}

    unsafe impl CrAppProtocol for SafeApplication {
        #[unsafe(method(isHandlingSendEvent))]
        unsafe fn is_handling_send_event(&self) -> Bool {
            self.ivars().handling_send_event.get()
        }
    }

    unsafe impl CrAppControlProtocol for SafeApplication {
        #[unsafe(method(setHandlingSendEvent:))]
        unsafe fn set_handling_send_event(&self, handling: Bool) {
            self.ivars().handling_send_event.set(handling);
        }
    }

    unsafe impl CefAppProtocol for SafeApplication {}
);

/// Create the shared application object as our subclass. Call before CEF starts.
pub fn init_application() {
    let _: objc2::rc::Retained<AnyObject> = unsafe { msg_send![SafeApplication::class(), sharedApplication] };
}

/// The app and Edit menus. Items go to whichever view has focus.
pub fn install_menu() {
    let mtm = MainThreadMarker::new().expect("not on the main thread");
    let item = |title: &str, action: Sel, key: &str| unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(key),
        )
    };
    let bar = NSMenu::new(mtm);
    let add = |title: &str, items: &[objc2::rc::Retained<NSMenuItem>]| {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        for i in items {
            menu.addItem(i);
        }
        let holder = NSMenuItem::new(mtm);
        holder.setSubmenu(Some(&menu));
        bar.addItem(&holder);
    };
    add(
        "Safe Browser",
        &[
            item("Hide Safe Browser", sel!(hide:), "h"),
            // Closing the window closes every page, then CEF quits. `terminate:`
            // would kill the process without that.
            item("Quit Safe Browser", sel!(performClose:), "q"),
        ],
    );
    add(
        "Edit",
        &[
            item("Undo", sel!(undo:), "z"),
            item("Redo", sel!(redo:), "Z"),
            item("Cut", sel!(cut:), "x"),
            item("Copy", sel!(copy:), "c"),
            item("Paste", sel!(paste:), "v"),
            item("Select All", sel!(selectAll:), "a"),
        ],
    );
    NSApplication::sharedApplication(mtm).setMainMenu(Some(&bar));
}
