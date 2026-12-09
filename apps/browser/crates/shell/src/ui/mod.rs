//! Native window built with CEF Views: tab strip, toolbar, address bar, content.
//!
//! All functions here run on the CEF UI thread. The `UI` lock is only held while
//! reading/updating our bookkeeping, never across CEF calls (which can re-enter).

use crate::client::SafeClient;
use crate::pages::{START_URL, TIMEUP_URL};
use crate::{state, tasks, theme, toolbar};
use cef::*;
use std::sync::Mutex;

mod style;
use style::{restyle, show_energy, style_tabs};

const APP_NAME: &str = "Safe Browser";
const TAB_TITLE_CHARS: usize = 22;

#[derive(Clone, Debug)]
pub enum Action {
    Back,
    Forward,
    Reload,
    Home,
    NewTab,
    CloseTab,
    FocusAddress,
    /// F11: the page fills the screen; F11 again brings the tabs and toolbar back.
    Fullscreen,
    Select(u32),
    Open(String),
    /// Re-apply our colors after CEF resets them on a theme change.
    Restyle,
}

struct Tab {
    id: u32,
    view: BrowserView,
    button: LabelButton,
    browser: Option<Browser>,
    title: String,
    url: String,
}

struct Ui {
    window: Option<Window>,
    address: Option<Textfield>,
    strip: Option<Panel>,
    content: Option<Panel>,
    toolbar: Option<Panel>,
    /// Toolbar buttons and the brand label: styled on every theme reset.
    chrome_buttons: Vec<LabelButton>,
    brand: Option<LabelButton>,
    energy: Option<LabelButton>,
    tabs: Vec<Tab>,
    /// Browsers reported by `on_browser_created` before their tab was registered.
    early: Vec<(u32, Browser)>,
    active: Option<u32>,
    next_id: u32,
    live_browsers: usize,
    closing: bool,
    remaining: Option<u64>,
    /// The page full screen (a video's full-screen button): which browser asked,
    /// and whether the window was already full screen (F11) before it did.
    page_fullscreen: Option<PageFullscreen>,
}

#[derive(Clone, Copy)]
struct PageFullscreen {
    browser: i32,
    window_was_full: bool,
}

static UI: Mutex<Ui> = Mutex::new(Ui {
    window: None,
    address: None,
    strip: None,
    content: None,
    toolbar: None,
    chrome_buttons: Vec::new(),
    brand: None,
    energy: None,
    tabs: Vec::new(),
    early: Vec::new(),
    active: None,
    next_id: 0,
    live_browsers: 0,
    closing: false,
    remaining: None,
    page_fullscreen: None,
});

fn with<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    let mut guard = UI.lock().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)
}

fn s(text: &str) -> CefString {
    CefString::from(text)
}

// ---- window -------------------------------------------------------------------

pub fn create_window() {
    let mut delegate = MainWindow::new();
    window_create_top_level(Some(&mut delegate));
}

/// Safe Browser was launched again while this process still runs: bring its
/// window to the front. If that window was closed and the process is still
/// winding down (pages finishing closing), open a new window instead; doing
/// nothing here left a second click on the icon with no effect.
pub fn relaunched() {
    let window = with(|ui| {
        if ui.window.is_none() {
            ui.closing = false; // the pages still closing must not quit the app now
        }
        ui.window.clone()
    });
    let Some(window) = window else {
        create_window();
        return;
    };
    if window.is_minimized() != 0 {
        window.restore();
    }
    window.show();
    window.activate();
}

wrap_window_delegate! {
    struct MainWindow {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1200, height: 800 }
        }

        /// Small enough for half a screen, large enough for the toolbar.
        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 640, height: 400 }
        }

        /// CEF has just reset per-view colors; restyle once it has finished.
        fn on_theme_changed(&self, _view: Option<&mut View>) {
            tasks::action(Action::Restyle);
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            let Some(window) = window else { return };
            build(window.clone());
            window.theme_changed();
            window.show();
            let first = if state::get().time_up() { TIMEUP_URL } else { START_URL };
            open_tab(first);
            // Debug builds only: open an extra tab for manual/scripted testing.
            // The URL still goes through the policy like any other navigation.
            #[cfg(debug_assertions)]
            if let Ok(url) = std::env::var("SAFE_BROWSER_DEV_URL") {
                open_tab(&url);
            }
        }

        fn on_window_destroyed(&self, _window: Option<&mut Window>) {
            let quit = with(|ui| {
                // Forget the window's views and tabs: its browsers go with it
                // (`browser_closed` still counts them down), and a window opened
                // by a relaunch must start clean.
                ui.window = None;
                ui.address = None;
                ui.strip = None;
                ui.content = None;
                ui.toolbar = None;
                ui.chrome_buttons.clear();
                ui.brand = None;
                ui.energy = None;
                ui.tabs.clear();
                ui.early.clear();
                ui.active = None;
                ui.page_fullscreen = None;
                ui.closing = true;
                ui.live_browsers == 0
            });
            if quit {
                quit_message_loop();
            }
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            let hosts: Vec<BrowserHost> = with(|ui| {
                ui.closing = true;
                ui.tabs.iter().filter_map(|t| t.browser.as_ref()?.host()).collect()
            });
            // Every browser must agree; those that don't will re-trigger the close.
            hosts.iter().fold(1, |all, h| all & h.try_close_browser())
        }

        /// Also when a video goes full screen or the window manager changes it.
        fn on_window_fullscreen_transition(&self, window: Option<&mut Window>, is_completed: i32) {
            if let Some(window) = window
                && is_completed != 0
            {
                let full = window.is_fullscreen() != 0;
                show_chrome(!full);
                if !full {
                    // Left full screen some other way (F11, the window manager):
                    // the video must leave its full-screen mode too.
                    exit_page_fullscreen();
                }
            }
        }

        fn on_theme_colors_changed(&self, window: Option<&mut Window>, _chrome_theme: i32) {
            if let Some(window) = window {
                theme::apply_window_colors(window);
            }
        }

        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        // CEF's own default is yes, but these bindings answer no (0) for any
        // method not written here, which left the window a fixed size.
        fn can_resize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn can_maximize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }

        fn can_minimize(&self, _window: Option<&mut Window>) -> i32 {
            1
        }
    }
}

fn build(window: Window) {
    // CEF's default cross-axis alignment is START, which would size every row to
    // its preferred width (0 for the content panel). STRETCH makes rows full-width.
    let vbox = BoxLayoutSettings {
        horizontal: 0,
        cross_axis_alignment: AxisAlignment::STRETCH,
        ..Default::default()
    };
    let root = window.set_to_box_layout(Some(&vbox));
    let (Some(strip), Some(bar), Some(content)) =
        (panel_create(None), toolbar::build(), panel_create(None))
    else {
        return;
    };
    let mut strip_layout = toolbar::hbox(4);
    strip_layout.inside_border_vertical_spacing = 0;
    strip.set_to_box_layout(Some(&strip_layout));
    content.set_to_fill_layout();
    let brand = toolbar::button("◈ SAFE·BROWSER", Action::Home);
    if let Some(b) = &brand {
        b.set_tooltip_text(Some(&s("Home base")));
        strip.add_child_view(Some(&mut View::from(b)));
    }

    let mut content_view = View::from(&content);
    window.add_child_view(Some(&mut View::from(&strip)));
    window.add_child_view(Some(&mut View::from(&bar.panel)));
    window.add_child_view(Some(&mut content_view));
    if let Some(root) = root {
        root.set_flex_for_view(Some(&mut content_view), 1);
    }
    window.set_title(Some(&s(APP_NAME)));

    with(|ui| {
        ui.window = Some(window);
        ui.address = bar.address;
        ui.strip = Some(strip);
        ui.content = Some(content);
        ui.toolbar = Some(bar.panel);
        ui.chrome_buttons = bar.buttons;
        ui.brand = brand;
        ui.energy = bar.energy;
    });
    restyle();
}

// ---- tabs ---------------------------------------------------------------------

wrap_browser_view_delegate! {
    struct TabView {
        tab_id: u32,
    }

    impl ViewDelegate {}

    impl BrowserViewDelegate {
        fn on_browser_created(&self, _view: Option<&mut BrowserView>, browser: Option<&mut Browser>) {
            let Some(browser) = browser.cloned() else { return };
            with(|ui| match ui.tabs.iter_mut().find(|t| t.id == self.tab_id) {
                Some(tab) => tab.browser = Some(browser),
                None => ui.early.push((self.tab_id, browser)),
            });
        }

        fn on_popup_browser_view_created(
            &self,
            _view: Option<&mut BrowserView>,
            _popup: Option<&mut BrowserView>,
            _is_devtools: i32,
        ) -> i32 {
            // Popups are cancelled in `on_before_popup` and reopened as tabs.
            0
        }

        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

pub fn open_tab(url: &str) {
    let Some((strip, content, id)) = with(|ui| {
        ui.next_id += 1;
        Some((ui.strip.clone()?, ui.content.clone()?, ui.next_id))
    }) else {
        return;
    };
    let mut client = SafeClient::new();
    let mut delegate = TabView::new(id);
    let Some(view) = browser_view_create(
        Some(&mut client),
        Some(&s(url)),
        Some(&BrowserSettings::default()),
        None,
        None,
        Some(&mut delegate),
    ) else {
        return;
    };
    let Some(button) = toolbar::button("New tab", Action::Select(id)) else { return };
    strip.add_child_view(Some(&mut View::from(&button)));
    content.add_child_view(Some(&mut View::from(&view)));

    with(|ui| {
        let early = ui.early.iter().position(|(t, _)| *t == id).map(|i| ui.early.remove(i).1);
        ui.tabs.push(Tab { id, view, button, browser: early, title: "New tab".into(), url: url.into() });
    });
    activate(id);
}

fn activate(id: u32) {
    // Another tab comes to the front: a video full screen in the old one ends.
    let leaving = with(|ui| {
        let fs = ui.page_fullscreen?;
        let new = ui.tabs.iter().find(|t| t.id == id)?.browser.as_ref().map(|b| b.identifier());
        (new != Some(fs.browser)).then_some(fs.browser)
    });
    if let Some(browser) = leaving.and_then(browser_by_id).and_then(|b| b.host()) {
        browser.exit_fullscreen(1);
    }
    let Some((tabs, address, window, url)) = with(|ui| {
        let url = ui.tabs.iter().find(|t| t.id == id)?.url.clone();
        ui.active = Some(id);
        let tabs: Vec<_> = ui.tabs.iter().map(|t| (t.id, t.view.clone())).collect();
        Some((tabs, ui.address.clone(), ui.window.clone(), url))
    }) else {
        return;
    };
    for (tab_id, view) in &tabs {
        let on = *tab_id == id;
        view.set_visible(on as i32);
        if on {
            view.request_focus();
        }
    }
    style_tabs(Some(id));
    if let Some(a) = address {
        a.set_text(Some(&s(&url)));
    }
    if let Some(w) = window {
        w.layout();
    }
    refresh_title();
}

fn close_tab(id: u32) {
    let only_tab = with(|ui| ui.tabs.len() <= 1);
    if only_tab {
        // Never leave the window empty; swap in a fresh start page instead.
        open_tab(START_URL);
    }
    let Some((tab, next, strip, content)) = with(|ui| {
        let idx = ui.tabs.iter().position(|t| t.id == id)?;
        let tab = ui.tabs.remove(idx);
        let next = ui.tabs.get(idx.min(ui.tabs.len().saturating_sub(1))).map(|t| t.id);
        Some((tab, next, ui.strip.clone()?, ui.content.clone()?))
    }) else {
        return;
    };
    if let Some(host) = tab.browser.as_ref().and_then(|b| b.host()) {
        host.close_browser(1);
    }
    strip.remove_child_view(Some(&mut View::from(&tab.button)));
    content.remove_child_view(Some(&mut View::from(&tab.view)));
    if let Some(next) = next {
        activate(next);
    }
}

fn active_browser() -> Option<Browser> {
    with(|ui| {
        let id = ui.active?;
        ui.tabs.iter().find(|t| t.id == id)?.browser.clone()
    })
}

pub fn navigate_active(url: &str) {
    if let Some(frame) = active_browser().and_then(|b| b.main_frame()) {
        frame.load_url(Some(&s(url)));
    }
}

pub fn run(action: Action) {
    let browser = active_browser();
    match action {
        Action::Back => browser.iter().for_each(|b| b.go_back()),
        Action::Forward => browser.iter().for_each(|b| b.go_forward()),
        Action::Reload => browser.iter().for_each(|b| b.reload()),
        Action::Home => navigate_active(START_URL),
        Action::NewTab => open_tab(START_URL),
        Action::CloseTab => {
            if let Some(id) = with(|ui| ui.active) {
                close_tab(id);
            }
        }
        Action::FocusAddress => {
            if let Some(a) = with(|ui| ui.address.clone()) {
                a.request_focus();
                a.select_all(0);
            }
        }
        Action::Fullscreen => {
            if let Some(window) = with(|ui| ui.window.clone()) {
                let full = window.is_fullscreen() == 0;
                window.set_fullscreen(full as i32);
                show_chrome(!full);
            }
        }
        Action::Select(id) => activate(id),
        Action::Open(url) => open_tab(&url),
        Action::Restyle => restyle(),
    }
}

/// Show or hide the tab strip and toolbar (hidden while full screen).
fn show_chrome(visible: bool) {
    let (strip, toolbar) = with(|ui| (ui.strip.clone(), ui.toolbar.clone()));
    for panel in [strip, toolbar].into_iter().flatten() {
        panel.set_visible(visible as i32);
    }
}

/// A page entered or left full screen (YouTube's full-screen button, its `f`
/// key, a double click on the video). With Alloy style CEF only resizes the page
/// inside the tab, so the window itself is made full screen here, and the tabs
/// and toolbar are hidden, as with F11. Leaving it restores the window as it was.
pub fn page_fullscreen(browser: &Browser, on: bool) {
    let id = browser.identifier();
    let Some(window) = with(|ui| ui.window.clone()) else { return };
    if on {
        let window_was_full = window.is_fullscreen() != 0;
        with(|ui| ui.page_fullscreen = Some(PageFullscreen { browser: id, window_was_full }));
        if !window_was_full {
            window.set_fullscreen(1);
        }
        show_chrome(false);
        return;
    }
    let Some(fs) = with(|ui| ui.page_fullscreen.take_if(|fs| fs.browser == id)) else { return };
    if !fs.window_was_full && window.is_fullscreen() != 0 {
        window.set_fullscreen(0);
        show_chrome(true);
    }
}

/// Esc: end a video's full screen. Returns `true` if one was ended.
pub fn escape_fullscreen(browser: &Browser) -> bool {
    let Some(host) = browser.host().filter(|h| h.is_fullscreen() != 0) else { return false };
    host.exit_fullscreen(1);
    true
}

/// The window left full screen: tell the page that went full screen to leave it.
fn exit_page_fullscreen() {
    let Some(fs) = with(|ui| ui.page_fullscreen.take()) else { return };
    if let Some(host) = browser_by_id(fs.browser).and_then(|b| b.host()) {
        host.exit_fullscreen(1);
    }
}

// ---- events from the browser client --------------------------------------------

pub fn browser_by_id(id: i32) -> Option<Browser> {
    with(|ui| {
        ui.tabs
            .iter()
            .filter_map(|t| t.browser.clone())
            .find(|b| b.identifier() == id)
    })
}

fn tab_index(ui: &Ui, browser: &Browser) -> Option<usize> {
    let id = browser.identifier();
    ui.tabs.iter().position(|t| t.browser.as_ref().is_some_and(|b| b.identifier() == id))
}

pub fn browser_created() {
    with(|ui| ui.live_browsers += 1);
}

pub fn browser_closed(browser: &Browser) {
    let id = browser.identifier();
    let gave_back = with(|ui| ui.page_fullscreen.take_if(|fs| fs.browser == id));
    if let Some(fs) = gave_back
        && !fs.window_was_full
        && let Some(window) = with(|ui| ui.window.clone())
    {
        window.set_fullscreen(0);
        show_chrome(true);
    }
    let quit = with(|ui| {
        if let Some(i) = tab_index(ui, browser) {
            ui.tabs.remove(i);
        }
        ui.live_browsers = ui.live_browsers.saturating_sub(1);
        ui.closing && ui.live_browsers == 0
    });
    if quit {
        quit_message_loop();
    }
}

pub fn title_changed(browser: &Browser, title: &str) {
    let Some(button) = with(|ui| {
        let i = tab_index(ui, browser)?;
        ui.tabs[i].title = title.to_string();
        Some(ui.tabs[i].button.clone())
    }) else {
        return;
    };
    let mut short: String = title.chars().take(TAB_TITLE_CHARS).collect();
    if title.chars().count() > TAB_TITLE_CHARS {
        short.push('…');
    }
    button.set_text(Some(&s(&short)));
    if let Some(strip) = with(|ui| ui.strip.clone()) {
        strip.layout();
    }
    refresh_title();
}

pub fn address_changed(browser: &Browser, url: &str) {
    let address = with(|ui| {
        let i = tab_index(ui, browser)?;
        ui.tabs[i].url = url.to_string();
        (ui.active == Some(ui.tabs[i].id)).then(|| ui.address.clone()).flatten()
    });
    if let Some(a) = address
        && a.has_focus() == 0
    {
        a.set_text(Some(&s(url)));
    }
}

// ---- screen time --------------------------------------------------------------

/// Host of the active tab, if the window is focused (only then does time count).
pub fn active_host() -> Option<Option<String>> {
    let (window, url) = with(|ui| {
        let url = ui.active.and_then(|id| ui.tabs.iter().find(|t| t.id == id)).map(|t| t.url.clone());
        (ui.window.clone(), url)
    });
    if window?.is_active() == 0 {
        return None;
    }
    let host = url
        .and_then(|u| url::Url::parse(&u).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()));
    Some(host)
}

pub fn set_remaining(remaining: Option<u64>) {
    with(|ui| ui.remaining = remaining);
    refresh_title();
    show_energy();
}

/// Every tab's browser and current URL.
pub fn tab_pages() -> Vec<(Browser, String)> {
    with(|ui| ui.tabs.iter().filter_map(|t| Some((t.browser.clone()?, t.url.clone()))).collect())
}

pub fn show_time_up() {
    let browsers: Vec<Browser> = with(|ui| {
        ui.tabs
            .iter()
            .filter(|t| !t.url.starts_with(TIMEUP_URL))
            .filter_map(|t| t.browser.clone())
            .collect()
    });
    for b in browsers {
        if let Some(f) = b.main_frame() {
            f.load_url(Some(&s(TIMEUP_URL)));
        }
    }
}

fn refresh_title() {
    let Some((window, title)) = with(|ui| {
        let tab = ui.active.and_then(|id| ui.tabs.iter().find(|t| t.id == id));
        let mut title = match tab {
            Some(t) if !t.title.is_empty() => format!("{} — {APP_NAME}", t.title),
            _ => APP_NAME.to_string(),
        };
        if let Some(secs) = ui.remaining {
            title += &format!(" · {} min left", secs.div_ceil(60));
        }
        Some((ui.window.clone()?, title))
    }) else {
        return;
    };
    window.set_title(Some(&s(&title)));
}
