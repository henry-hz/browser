//! Applies the `theme` to the window's views. CEF resets per-view colors on every
//! theme change, so this runs after each one (see `Action::Restyle`).

use super::{s, with};
use crate::theme;
use cef::*;

pub(super) fn restyle() {
    let Some((panels, buttons, brand, active)) = with(|ui| {
        let panels = (ui.strip.clone()?, ui.toolbar.clone()?, ui.content.clone()?);
        Some((panels, ui.chrome_buttons.clone(), ui.brand.clone(), ui.active))
    }) else {
        return;
    };
    let (strip, bar, content) = panels;
    strip.set_background_color(theme::SPACE);
    bar.set_background_color(theme::DECK);
    content.set_background_color(theme::SPACE);
    for b in &buttons {
        theme::style_button(b, theme::CYAN, theme::TEXT, false, theme::DECK);
    }
    if let Some(b) = brand {
        theme::style_button(&b, theme::MAGENTA, theme::MAGENTA, true, theme::SPACE);
    }
    style_tabs(active);
    show_energy();
}

pub(super) fn style_tabs(active: Option<u32>) {
    let buttons: Vec<_> = with(|ui| ui.tabs.iter().map(|t| (t.id, t.button.clone())).collect());
    for (id, b) in buttons {
        match Some(id) == active {
            true => theme::style_button(&b, theme::CYAN, theme::CYAN, true, theme::DECK),
            false => theme::style_button(&b, theme::DIM, theme::TEXT, false, theme::SPACE),
        }
    }
}

pub(super) fn show_energy() {
    let Some((energy, remaining)) = with(|ui| Some((ui.energy.clone()?, ui.remaining))) else { return };
    let (text, color) = match remaining {
        Some(secs) => {
            let min = secs.div_ceil(60);
            (format!("⚡ {min} MIN"), theme::energy_color(min))
        }
        None => ("⚡ ∞".to_string(), theme::LIME),
    };
    energy.set_text(Some(&s(&text)));
    theme::style_button(&energy, color, color, true, theme::DECK);
}
