//! Toolbar: navigation buttons, address bar, new/close tab.

use crate::pages::blocked_url;
use crate::ui::{self, Action};
use cef::*;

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

/// Builds the toolbar panel; returns it with the address field.
pub fn build() -> Option<(Panel, Option<Textfield>)> {
    let toolbar = panel_create(None)?;
    let layout = toolbar.set_to_box_layout(Some(&hbox(4)));
    let add = |label, action| {
        if let Some(b) = button(label, action) {
            toolbar.add_child_view(Some(&mut View::from(&b)));
        }
    };
    add("←", Action::Back);
    add("→", Action::Forward);
    add("↻", Action::Reload);
    add("⌂", Action::Home);

    let mut delegate = AddressBar::new();
    let address = textfield_create(Some(&mut delegate));
    if let Some(address) = &address {
        address.set_placeholder_text(Some(&CefString::from("Type a website address")));
        let mut view = View::from(address);
        toolbar.add_child_view(Some(&mut view));
        if let Some(layout) = &layout {
            layout.set_flex_for_view(Some(&mut view), 1);
        }
    }

    add("+", Action::NewTab);
    add("×", Action::CloseTab);
    Some((toolbar, address))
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
