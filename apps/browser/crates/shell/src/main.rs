//! Safe Browser: a Chromium (CEF) shell whose every navigation goes through the
//! `policy` crate. The same executable also runs as CEF's helper processes.

mod app;
mod client;
mod history;
#[cfg(target_os = "macos")]
mod mac;
mod nav;
mod pages;
#[cfg(debug_assertions)]
mod sitecheck;
mod state;
mod tasks;
mod theme;
mod timer;
mod toolbar;
mod ui;

use cef::*;
use std::process::ExitCode;
use std::sync::Mutex;

// libcef must come before libc in the executable's DT_NEEDED list. Chromium
// interposes close() and finds the real one with dlsym(RTLD_NEXT, "close"), which
// only works if libc is loaded after libcef; otherwise CefInitialize aborts with
// "close symbol missing". The binary crate's own link directives are emitted first.
#[cfg(target_os = "linux")]
#[link(name = "cef")]
unsafe extern "C" {}

fn main() -> ExitCode {
    // macOS: CEF is a framework inside the .app, loaded at run time (and the
    // helper processes are sandboxed before that). Both live until exit.
    #[cfg(target_os = "macos")]
    mac::drop_arguments();
    #[cfg(target_os = "macos")]
    let _cef = mac::load_cef();

    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    let args = args::Args::new();
    let Some(cmd_line) = args.as_cmd_line() else {
        eprintln!("failed to parse command line");
        return ExitCode::FAILURE;
    };
    let is_browser = cmd_line.has_switch(Some(&CefString::from("type"))) != 1;

    // A helper keeps its arguments, so it must never go on as the browser.
    #[cfg(target_os = "macos")]
    if is_browser && mac::is_helper() {
        eprintln!("this is a helper of Safe Browser; open Safe Browser itself");
        return ExitCode::FAILURE;
    }

    let mut app = app::SafeApp::new();

    // Helper processes (renderer, GPU, …) run here and exit.
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
    if !is_browser {
        return ExitCode::from(code.clamp(0, 255) as u8);
    }

    // Must exist before CEF touches the shared application object.
    #[cfg(target_os = "macos")]
    mac::init_application();

    let active = state::load_policy();
    if let Some(e) = &active.error {
        eprintln!("policy error, everything is blocked: {e}");
    }
    let data_dir = state::data_dir();
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        eprintln!("cannot create {}: {e}", data_dir.display());
        return ExitCode::FAILURE;
    }
    state::move_old_browser_files(&data_dir);
    history::prune(&data_dir);
    let api_key = state::api_key_for(&active);
    state::init(state::Shared {
        resolver: youtube::Resolver::new(api_key),
        usage: Mutex::new(state::load_usage(&data_dir)),
        active: std::sync::RwLock::new(active),
        data_dir: data_dir.clone(),
    });

    let browser_dir = state::browser_dir(&data_dir);
    let cache = browser_dir.join("profile");
    let settings = Settings {
        no_sandbox: 0,
        root_cache_path: CefString::from(browser_dir.to_string_lossy().as_ref()),
        cache_path: CefString::from(cache.to_string_lossy().as_ref()),
        persist_session_cookies: 1,
        remote_debugging_port: 0,
        log_severity: LogSeverity::WARNING,
        ..Default::default()
    };
    if initialize(Some(args.as_main_args()), Some(&settings), Some(&mut app), std::ptr::null_mut()) != 1 {
        // Already running: CEF passed this launch to that process, which brings
        // its window to the front or opens a new one (`on_already_running_app_relaunch`).
        if get_exit_code() == Resultcode::NORMAL_EXIT_PROCESS_NOTIFIED.get_raw() as i32 {
            return ExitCode::SUCCESS;
        }
        eprintln!("CEF failed to initialize (exit code {})", get_exit_code());
        return ExitCode::FAILURE;
    }
    #[cfg(target_os = "macos")]
    mac::install_menu();
    run_message_loop();
    shutdown();
    ExitCode::SUCCESS
}
