//! CEF application object: runs in every process (browser, renderer, GPU…).

use crate::{pages, timer, ui};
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
            if let (true, Some(cl)) = (is_browser, command_line) {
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
    }
}
