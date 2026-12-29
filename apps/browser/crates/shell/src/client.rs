//! Per-browser CEF handlers. Each one is a thin adapter onto `nav`, `ui` or the policy.

use crate::ui::{self, Action};
use crate::{history, nav, state, tasks};
use cef::*;

wrap_client! {
    pub struct SafeClient;

    impl Client {
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(Requests::new())
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(LifeSpan::new())
        }
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(Display::new())
        }
        fn load_handler(&self) -> Option<LoadHandler> {
            Some(Loads::new())
        }
        fn download_handler(&self) -> Option<DownloadHandler> {
            Some(Downloads::new())
        }
        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(Keys::new())
        }
        fn permission_handler(&self) -> Option<PermissionHandler> {
            Some(Permissions::new())
        }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> {
            Some(ContextMenu::new())
        }
    }
}

// For browsers we did not create (see `BrowserProcess::default_client`): every
// navigation and popup is refused and the browser is closed at once.
wrap_client! {
    pub struct LockedClient;

    impl Client {
        fn request_handler(&self) -> Option<RequestHandler> {
            Some(LockedRequests::new())
        }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(LockedLifeSpan::new())
        }
    }
}

wrap_request_handler! {
    struct LockedRequests;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            1
        }

        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _target_url: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
        ) -> i32 {
            1
        }
    }
}

wrap_life_span_handler! {
    struct LockedLifeSpan;

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            _target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            if let Some(host) = browser.and_then(|b| b.host()) {
                host.close_browser(1);
            }
        }
    }
}

wrap_request_handler! {
    struct Requests;

    impl RequestHandler {
        fn on_before_browse(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _user_gesture: i32,
            _is_redirect: i32,
        ) -> i32 {
            let (Some(browser), Some(frame), Some(request)) = (browser, frame, request) else {
                return 1; // fail closed
            };
            let url = CefString::from(&request.url()).to_string();
            nav::before_browse(browser, frame, &url) as i32
        }

        /// Middle-click / ctrl-click: open as a tab (the tab's navigation is checked).
        fn on_open_urlfrom_tab(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            target_url: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
        ) -> i32 {
            if let Some(url) = target_url {
                tasks::open_tab(url.to_string());
            }
            1
        }
    }
}

wrap_life_span_handler! {
    struct LifeSpan;

    impl LifeSpanHandler {
        /// No separate windows: every popup becomes a tab in the main window.
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: i32,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: i32,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut i32>,
        ) -> i32 {
            if let Some(url) = target_url.map(CefString::to_string).filter(|u| !u.is_empty()) {
                tasks::open_tab(url);
            }
            1
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            ui::browser_created();
            #[cfg(debug_assertions)]
            if let Some(b) = browser {
                crate::sitecheck::browser_created(b.identifier());
            }
            #[cfg(not(debug_assertions))]
            let _ = browser;
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            if let Some(browser) = browser {
                history::tab_closed(browser.identifier());
                ui::browser_closed(browser);
            }
        }
    }
}

wrap_display_handler! {
    struct Display;

    impl DisplayHandler {
        fn on_address_change(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            let (Some(browser), Some(frame), Some(url)) = (browser, frame, url) else { return };
            if frame.is_main() == 0 {
                return;
            }
            let url = url.to_string();
            ui::address_changed(browser, &url);
            nav::address_changed(browser, &url);
        }

        /// Debug builds: `make site-check` reads its page probe from the console.
        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            message: Option<&CefString>,
            _source: Option<&CefString>,
            _line: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            #[cfg(debug_assertions)]
            if message.is_some_and(|m| crate::sitecheck::console(&m.to_string())) {
                return 1;
            }
            #[cfg(not(debug_assertions))]
            let _ = message;
            0
        }

        /// A video went full screen or left it: the window follows (Alloy style
        /// leaves that to us).
        fn on_fullscreen_mode_change(&self, browser: Option<&mut Browser>, fullscreen: i32) {
            if let Some(browser) = browser {
                ui::page_fullscreen(browser, fullscreen != 0);
            }
        }

        fn on_title_change(&self, browser: Option<&mut Browser>, title: Option<&CefString>) {
            if let (Some(browser), Some(title)) = (browser, title) {
                let title = title.to_string();
                ui::title_changed(browser, &title);
                let url = browser.main_frame().map(|f| CefString::from(&f.url()).to_string()).unwrap_or_default();
                history::title(browser.identifier(), &url, &title);
            }
        }
    }
}

wrap_load_handler! {
    struct Loads;

    impl LoadHandler {
        fn on_load_start(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _transition_type: TransitionType,
        ) {
            if let Some(frame) = frame {
                nav::load_start(frame);
            }
        }

        fn on_load_end(&self, _browser: Option<&mut Browser>, frame: Option<&mut Frame>, _status: i32) {
            if let Some(frame) = frame {
                nav::load_end(frame);
                #[cfg(debug_assertions)]
                if frame.is_main() != 0 {
                    crate::sitecheck::load_end(&CefString::from(&frame.url()).to_string());
                }
            }
        }
    }
}

wrap_download_handler! {
    struct Downloads;

    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _request_method: Option<&CefString>,
        ) -> i32 {
            state::get().policy().downloads as i32
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            _download_item: Option<&mut DownloadItem>,
            _suggested_name: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> i32 {
            match callback {
                // Empty path + dialog: the user picks where to save.
                Some(cb) if state::get().policy().downloads => {
                    cb.cont(Some(&CefString::from("")), 1);
                    1
                }
                _ => 0, // Alloy default: cancel
            }
        }
    }
}

const SHIFT: u32 = 1 << 1;
const CTRL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
/// The ⌘ key (macOS).
const COMMAND: u32 = 1 << 7;

/// The native key event CEF passes along, which differs by system (unused here).
#[cfg(target_os = "linux")]
type OsEvent<'a> = Option<&'a mut sys::XEvent>;
#[cfg(target_os = "macos")]
type OsEvent<'a> = *mut u8;

wrap_keyboard_handler! {
    struct Keys;

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: OsEvent,
            _is_keyboard_shortcut: Option<&mut i32>,
        ) -> i32 {
            let Some(e) = event else { return 0 };
            if e.type_ != KeyEventType::RAWKEYDOWN {
                return 0;
            }
            let m = e.modifiers;
            // On macOS ⌘ does what Ctrl does elsewhere.
            let primary = if cfg!(target_os = "macos") { CTRL | COMMAND } else { CTRL };
            let (ctrl, shift, alt) = (m & primary != 0, m & SHIFT != 0, m & ALT != 0);
            let key = e.windows_key_code;

            // F12, Ctrl+Shift+I/J/C, Ctrl+U: developer tools and page source.
            let dev_key = key == 0x7B
                || (ctrl && shift && matches!(key, 0x49 | 0x4A | 0x43))
                || (ctrl && key == 0x55)
                // ⌘⌥I/J/C/U: the same on macOS.
                || (cfg!(target_os = "macos") && ctrl && alt && matches!(key, 0x49 | 0x4A | 0x43 | 0x55));
            if dev_key {
                if state::get().policy().devtools && key == 0x7B
                    && let Some(host) = browser.and_then(|b| b.host())
                {
                    host.show_dev_tools(Some(&WindowInfo::default()), None, None, None);
                }
                return 1;
            }

            // Esc ends a video's full screen (with Alloy style the page does not
            // do it by itself); otherwise the page gets the key as usual.
            if key == 0x1B && !ctrl && !alt && !shift
                && let Some(browser) = browser.as_deref()
                && ui::escape_fullscreen(browser)
            {
                return 1;
            }

            let action = match (ctrl, alt, key) {
                (true, false, 0x54) => Action::NewTab,        // Ctrl+T
                (true, false, 0x57) => Action::CloseTab,      // Ctrl+W
                (true, false, 0x4C) => Action::FocusAddress,  // Ctrl+L
                (true, false, 0x52) | (false, false, 0x74) => Action::Reload, // Ctrl+R, F5
                (false, false, 0x7A) => Action::Fullscreen,   // F11
                (false, true, 0x25) => Action::Back,          // Alt+Left
                (false, true, 0x27) => Action::Forward,       // Alt+Right
                // ⌘[ and ⌘] (macOS).
                (true, false, 0xDB) if cfg!(target_os = "macos") => Action::Back,
                (true, false, 0xDD) if cfg!(target_os = "macos") => Action::Forward,
                (true, false, 0x53) => return 1,              // Ctrl+S: no "save page"
                _ => return 0,
            };
            tasks::action(action);
            1
        }
    }
}

wrap_permission_handler! {
    struct Permissions;

    impl PermissionHandler {
        /// Camera / microphone / screen capture: always denied.
        fn on_request_media_access_permission(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _requesting_origin: Option<&CefString>,
            _requested_permissions: u32,
            callback: Option<&mut MediaAccessCallback>,
        ) -> i32 {
            if let Some(cb) = callback {
                cb.cancel();
            }
            1
        }

        /// Location, notifications, etc.: always denied, no prompt shown.
        fn on_show_permission_prompt(
            &self,
            _browser: Option<&mut Browser>,
            _prompt_id: u64,
            _requesting_origin: Option<&CefString>,
            _requested_permissions: u32,
            callback: Option<&mut PermissionPromptCallback>,
        ) -> i32 {
            if let Some(cb) = callback {
                cb.cont(PermissionRequestResult::DENY);
            }
            1
        }
    }
}

wrap_context_menu_handler! {
    struct ContextMenu;

    impl ContextMenuHandler {
        fn on_before_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            model: Option<&mut MenuModel>,
        ) {
            if let Some(model) = model {
                model.remove(MenuId::VIEW_SOURCE.get_raw() as i32);
            }
        }
    }
}
