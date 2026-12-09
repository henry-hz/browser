//! Toolbar: navigation buttons, address bar, energy (time left), new/close tab.

use crate::pages::blocked_url;
use crate::theme;
use crate::ui::{self, Action};
use cef::*;

pub struct Toolbar {
    pub panel: Panel,
    pub address: Option<Textfield>,
    pub buttons: Vec<LabelButton>,
    /// Shows the time left; a disabled button so it can't be clicked.
    pub energy: Option<LabelButton>,
}

pub fn hbox(spacing: i32) -> BoxLayoutSettings {
    BoxLayoutSettings {
        horizontal: 1,
        between_child_spacing: spacing,
        inside_border_horizontal_spacing: 6,
        inside_border_vertical_spacing: 4,
        cross_axis_alignment: AxisAlignment::CENTER,
        ..Default::default()
    }
}

pub fn button(label: &str, action: Action) -> Option<LabelButton> {
    let mut delegate = ToolbarButton::new(action);
    label_button_create(Some(&mut delegate), Some(&CefString::from(label)))
}

pub fn build() -> Option<Toolbar> {
    let panel = panel_create(None)?;
    let mut settings = hbox(6);
    settings.inside_border_vertical_spacing = 8;
    settings.inside_border_horizontal_spacing = 10;
    let layout = panel.set_to_box_layout(Some(&settings));
    let mut buttons = Vec::new();
    let mut add = |label, tip: &str, action| {
        if let Some(b) = button(label, action) {
            b.set_tooltip_text(Some(&CefString::from(tip)));
            panel.add_child_view(Some(&mut View::from(&b)));
            buttons.push(b);
        }
    };
    add("◀", "Back", Action::Back);
    add("▶", "Forward", Action::Forward);
    add("⟳", "Reload", Action::Reload);
    add("⌂", "Home base", Action::Home);

    let mut delegate = AddressBar::new();
    let address = textfield_create(Some(&mut delegate));
    if let Some(address) = &address {
        address.set_placeholder_text(Some(&CefString::from("Where to, pilot?  Type a website address")));
        address.set_font_list(Some(&theme::font(false, 15)));
        let mut view = View::from(address);
        panel.add_child_view(Some(&mut view));
        if let Some(layout) = &layout {
            layout.set_flex_for_view(Some(&mut view), 1);
        }
    }

    let energy = button("⚡ ∞", Action::Home);
    if let Some(e) = &energy {
        e.set_tooltip_text(Some(&CefString::from("Screen-time energy left today")));
        panel.add_child_view(Some(&mut View::from(e)));
    }
    add("＋", "New tab", Action::NewTab);
    add("✕", "Close tab", Action::CloseTab);
    Some(Toolbar { panel, address, buttons, energy })
}

wrap_button_delegate! {
    struct ToolbarButton {
        action: Action,
    }

    impl ViewDelegate {}

    impl ButtonDelegate {
        fn on_button_pressed(&self, _button: Option<&mut Button>) {
            ui::run(self.action.clone());
        }
    }
}

wrap_textfield_delegate! {
    struct AddressBar {}

    impl ViewDelegate {}

    impl TextfieldDelegate {
        fn on_key_event(&self, textfield: Option<&mut Textfield>, event: Option<&KeyEvent>) -> i32 {
            const VK_RETURN: i32 = 0x0D;
            let (Some(field), Some(event)) = (textfield, event) else { return 0 };
            if event.type_ != KeyEventType::RAWKEYDOWN || event.windows_key_code != VK_RETURN {
                return 0;
            }
            let text = CefString::from(&field.text()).to_string();
            ui::navigate_active(&address_to_url(&text));
            1
        }
    }
}

/// Turns what was typed into a URL. There is no web search: free text gets an
/// explanation instead of being sent to a search engine.
fn address_to_url(text: &str) -> String {
    let t = text.trim();
    if t.contains("://") || t.starts_with("about:") {
        return t.to_string();
    }
    let looks_like_host = !t.is_empty()
        && !t.contains(char::is_whitespace)
        && (t.contains('.') || t.starts_with("localhost"));
    if looks_like_host {
        format!("https://{t}")
    } else {
        blocked_url(t, "Searching the web is turned off. Type a website address like wikipedia.org.")
    }
}
