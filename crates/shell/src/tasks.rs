//! Work posted to CEF's UI thread. Callbacks and worker threads never touch
//! browsers or views directly; they post one of these instead.

use crate::ui::{self, Action};
use cef::*;

fn post(mut task: Task) {
    post_task(ThreadId::UI, Some(&mut task));
}

/// Load `url` into a tab's main frame, or into the frame with `frame_id`.
pub fn load(browser_id: i32, frame_id: Option<String>, url: String) {
    post(LoadTask::new(browser_id, frame_id, url));
}

/// Run JavaScript in a tab's main frame.
#[cfg(debug_assertions)]
pub fn run_js(browser_id: i32, code: String) {
    post(JsTask::new(browser_id, code));
}

#[cfg(debug_assertions)]
wrap_task! {
    struct JsTask {
        browser_id: i32,
        code: String,
    }

    impl Task {
        fn execute(&self) {
            if let Some(frame) = ui::browser_by_id(self.browser_id).and_then(|b| b.main_frame()) {
                frame.execute_java_script(Some(&CefString::from(self.code.as_str())), None, 0);
            }
        }
    }
}

pub fn open_tab(url: String) {
    post(ActionTask::new(Action::Open(url)));
}

pub fn action(action: Action) {
    post(ActionTask::new(action));
}

wrap_task! {
    struct LoadTask {
        browser_id: i32,
        frame_id: Option<String>,
        url: String,
    }

    impl Task {
        fn execute(&self) {
            let Some(browser) = ui::browser_by_id(self.browser_id) else { return };
            let frame = match &self.frame_id {
                Some(id) => browser.frame_by_identifier(Some(&CefString::from(id.as_str()))),
                None => browser.main_frame(),
            };
            if let Some(frame) = frame {
                frame.load_url(Some(&CefString::from(self.url.as_str())));
            }
        }
    }
}

wrap_task! {
    struct ActionTask {
        action: Action,
    }

    impl Task {
        fn execute(&self) {
            ui::run(self.action.clone());
        }
    }
}
