//! Loads `style.css` for the whole app. The window keeps the theme's solid
//! colours; the stylesheet only styles the wallpaper grid, sliders in rows,
//! the border colour pair and the accent swatches.

use gtk::gdk;

pub fn install() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}
