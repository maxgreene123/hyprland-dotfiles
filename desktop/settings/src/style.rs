//! Loads `style.css` with the glass alphas filled in, and reloads it when
//! `appearance.glass` changes.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk;

use crate::store::Glass;

const TEMPLATE: &str = include_str!("style.css");

/// The alphas for a glass setting; all opaque when glass is off. The
/// window never goes below 0.35 so text stays readable.
pub fn alphas(glass: &Glass) -> (f64, f64, f64) {
    if !glass.enabled {
        return (1.0, 1.0, 1.0);
    }
    let window = glass.shell_opacity.clamp(0.35, 1.0);
    let sidebar = (window * 0.85).max(0.3);
    let card = (window + 0.2).min(1.0);
    (window, sidebar, card)
}

pub fn render_css(glass: &Glass) -> String {
    let (window, sidebar, card) = alphas(glass);
    TEMPLATE
        .replace("@WINDOW_ALPHA@", &format!("{window:.2}"))
        .replace("@SIDEBAR_ALPHA@", &format!("{sidebar:.2}"))
        .replace("@CARD_ALPHA@", &format!("{card:.2}"))
}

pub struct Style {
    provider: gtk::CssProvider,
    current: RefCell<String>,
}

impl Style {
    pub fn install(glass: &Glass) -> Rc<Style> {
        let style = Rc::new(Style {
            provider: gtk::CssProvider::new(),
            current: RefCell::default(),
        });
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &style.provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        style.update(glass);
        style
    }

    /// Reloads the provider only when the rendered CSS changes.
    pub fn update(&self, glass: &Glass) {
        let css = render_css(glass);
        if *self.current.borrow() != css {
            self.provider.load_from_string(&css);
            self.current.replace(css);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_follows_glass_setting() {
        let glass = Glass {
            shell_opacity: 0.6,
            ..Glass::default()
        };
        let css = render_css(&glass);
        assert!(css.contains("alpha(@window_bg_color, 0.60)"));
        assert!(!css.contains("_ALPHA@"));

        let off = Glass {
            enabled: false,
            ..Glass::default()
        };
        assert!(render_css(&off).contains("alpha(@window_bg_color, 1.00)"));

        let thin = Glass {
            shell_opacity: 0.1,
            ..Glass::default()
        };
        assert_eq!(alphas(&thin).0, 0.35);
    }
}
