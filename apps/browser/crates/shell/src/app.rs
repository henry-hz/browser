//! CEF application object: runs in every process (browser, renderer, GPU…).

use crate::{client, pages, timer, ui};
use cef::*;
use policy::INTERNAL_SCHEME;

wrap_app! {
    pub struct SafeApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let is_browser = process_type.is_none_or(|p| p.to_string().is_empty());
            // Not on macOS: there CEF has already added switches of its own that
            // the sandbox needs. User switches are dropped before CEF starts
            // (`mac::drop_arguments`).
            if let (true, false, Some(cl)) = (is_browser, cfg!(target_os = "macos"), command_line) {
                // Drop every user-supplied Chromium switch: things like
                // --remote-debugging-port, --proxy-server or --disable-web-security
                // would bypass the policy. Child processes get their switches from us.
                cl.reset();
            }
        }

        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            let Some(registrar) = registrar else { return };
            let options = SchemeOptions::STANDARD.get_raw()
                | SchemeOptions::SECURE.get_raw()
                | SchemeOptions::DISPLAY_ISOLATED.get_raw();
            registrar.add_custom_scheme(Some(&CefString::from(INTERNAL_SCHEME)), options as i32);
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(BrowserProcess::new())
        }
    }
}

wrap_browser_process_handler! {
    struct BrowserProcess;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            pages::register();
            ui::create_window();
            timer::start();
        }

        /// Safe Browser was started again while it is running (a second click on
        /// its icon): CEF hands that launch to this process. Bring our window to
        /// the front, or open a new one if it was closed. Returning 0 would make
        /// CEF open a plain Chrome window with no policy at all, which is how the
        /// filter used to be bypassed.
        fn on_already_running_app_relaunch(
            &self,
            _command_line: Option<&mut CommandLine>,
            _current_directory: Option<&CefString>,
        ) -> i32 {
            ui::relaunched();
            1
        }

        /// Used for any browser window Chrome's own UI creates rather than us. It
        /// gets a client that loads nothing and closes it straight away; without
        /// one it would run unmanaged, with none of our handlers.
        fn default_client(&self) -> Option<Client> {
            Some(client::LockedClient::new())
        }
    }
}
