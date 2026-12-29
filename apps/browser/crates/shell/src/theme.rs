//! "Neon space" look for the native window: colors (ARGB) and fonts.
//! The built-in pages use the same palette in `pages.css`.

use cef::*;

pub const SPACE: u32 = 0xFF05080F; // window and tab strip
pub const DECK: u32 = 0xFF0B1224; // toolbar and the active tab
pub const FIELD: u32 = 0xFF111B33; // address bar
pub const OUTLINE: u32 = 0xFF22406B;
pub const TEXT: u32 = 0xFFE4F4FF;
pub const DIM: u32 = 0xFF7088B8;
pub const CYAN: u32 = 0xFF00E5FF;
pub const MAGENTA: u32 = 0xFFFF4FD8;
pub const LIME: u32 = 0xFF6CFFB0;
pub const AMBER: u32 = 0xFFFFC23D;
pub const RED: u32 = 0xFFFF4D6D;

const FAMILY: &str = if cfg!(target_os = "macos") { "Helvetica Neue, Helvetica" } else { "Cantarell, DejaVu Sans" };

pub fn font(bold: bool, px: u32) -> CefString {
    CefString::from(format!("{FAMILY}, {}{px}px", if bold { "Bold " } else { "" }).as_str())
}

/// Window-wide colors (address bar, focus rings, default backgrounds).
/// Called from `on_theme_colors_changed`, which CEF runs whenever the theme resets.
pub fn apply_window_colors(window: &Window) {
    let set = |id: ColorId, color: u32| window.set_theme_color(id.get_raw() as i32, color);
    set(ColorId::COLOR_PRIMARY_BACKGROUND, SPACE);
    set(ColorId::COLOR_PRIMARY_FOREGROUND, TEXT);
    set(ColorId::COLOR_LABEL_FOREGROUND, TEXT);
    set(ColorId::COLOR_BUTTON_FOREGROUND, CYAN);
    set(ColorId::COLOR_FOCUSABLE_BORDER_FOCUSED, CYAN);
    set(ColorId::COLOR_TEXTFIELD_BACKGROUND, FIELD);
    set(ColorId::COLOR_TEXTFIELD_FOREGROUND, TEXT);
    set(ColorId::COLOR_TEXTFIELD_FOREGROUND_PLACEHOLDER, DIM);
    set(ColorId::COLOR_TEXTFIELD_OUTLINE, OUTLINE);
    set(ColorId::COLOR_TEXTFIELD_SELECTION_BACKGROUND, 0xFF0A5F7F);
    set(ColorId::COLOR_TEXTFIELD_SELECTION_FOREGROUND, TEXT);
}

/// Text color for every button state, plus font and background.
pub fn style_button(b: &LabelButton, color: u32, hover: u32, bold: bool, background: u32) {
    b.set_enabled_text_colors(color);
    b.set_text_color(ButtonState::HOVERED, hover);
    b.set_text_color(ButtonState::DISABLED, color);
    b.set_font_list(Some(&font(bold, 14)));
    b.set_ink_drop_enabled(0);
    b.set_background_color(background);
}

/// Energy (time left) color: green, then amber under 30 min, red under 10.
pub fn energy_color(minutes: u64) -> u32 {
    match minutes {
        0..10 => RED,
        10..30 => AMBER,
        _ => LIME,
    }
}
