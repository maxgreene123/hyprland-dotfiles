//! Page registry. To add a page:
//!
//! 1. Create `src/pages/<id>.rs` exporting
//!    `pub const PAGE: Page = Page { id, title, icon, keywords, build };`
//!    with `fn build(ctx: &Rc<Ctx>) -> gtk::Widget`.
//! 2. Declare it below (`mod <id>;`) and add `<id>::PAGE` to `PAGES` where
//!    it belongs in the sidebar.
//!
//! Pages are built lazily the first time they are shown.

use std::rc::Rc;

use gtk::glib;

use crate::hypr::Applier;
use crate::store::Store;
use crate::task;

mod about;
mod appearance;
mod apps;
mod bluetooth;
mod datetime;
mod display;
mod input;
mod keybinds;
mod notifications;
mod power;
mod sound;
mod startup;
mod wallpaper;
mod wifi;

type Builder = fn(&Rc<Ctx>) -> gtk::Widget;

#[derive(Clone, Copy)]
pub struct Page {
    /// Stable id, used by `--page <id>`.
    pub id: &'static str,
    pub title: &'static str,
    /// A symbolic icon name from the icon theme.
    pub icon: &'static str,
    /// Extra words the sidebar search matches.
    pub keywords: &'static [&'static str],
    pub build: Builder,
}

impl Page {
    /// Case-insensitive match on title, id or keywords.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || self.title.to_lowercase().contains(&query)
            || self.id.contains(&query)
            || self.keywords.iter().any(|k| k.contains(&query))
    }

    pub fn widget(&self, ctx: &Rc<Ctx>) -> gtk::Widget {
        (self.build)(ctx)
    }
}

/// Sidebar order.
pub const PAGES: &[Page] = &[
    wifi::PAGE,
    bluetooth::PAGE,
    wallpaper::PAGE,
    appearance::PAGE,
    display::PAGE,
    sound::PAGE,
    input::PAGE,
    power::PAGE,
    notifications::PAGE,
    apps::PAGE,
    keybinds::PAGE,
    startup::PAGE,
    datetime::PAGE,
    about::PAGE,
];

pub fn find(id: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| page.id == id)
}

/// What every page builder gets: the settings store, the Hyprland applier
/// and a way to report errors.
pub struct Ctx {
    pub store: Rc<Store>,
    pub applier: Rc<Applier>,
    pub toasts: adw::ToastOverlay,
    pub window: glib::WeakRef<adw::ApplicationWindow>,
}

impl Ctx {
    fn window(&self) -> Option<adw::ApplicationWindow> {
        self.window.upgrade()
    }

    fn toast(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        self.toasts.add_toast(toast);
    }

    /// Shows an error as a toast and logs it.
    pub fn error(&self, text: &str) {
        eprintln!("hyprland-settings: {text}");
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        toast.set_timeout(8);
        self.toasts.add_toast(toast);
    }

    /// An error callback (for `task::Latest`) that shows "`what`: error".
    fn report(self: &Rc<Self>, what: &'static str) -> impl FnOnce(String) + 'static {
        let weak = Rc::downgrade(self);
        move |err| {
            if let Some(ctx) = weak.upgrade() {
                ctx.error(&format!("{what}: {err}"));
            }
        }
    }

    /// Runs `job` off the main thread (`task::run`); an error shows as
    /// "`what`: error".
    fn run<T: Send + 'static>(
        self: &Rc<Self>,
        what: &'static str,
        job: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        let report = self.report(what);
        task::run(job, move |result| {
            if let Err(err) = result {
                report(err);
            }
        });
    }

    /// Writes generated.lua and applies it live, debounced.
    fn apply_hyprland(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.applier.schedule(
            &self.store,
            Rc::new(move |err| {
                if let Some(ctx) = weak.upgrade() {
                    ctx.error(&err);
                }
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_has_the_planned_pages_in_order() {
        let ids: Vec<_> = PAGES.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            [
                "wifi",
                "bluetooth",
                "wallpaper",
                "appearance",
                "display",
                "sound",
                "input",
                "power",
                "notifications",
                "apps",
                "keybinds",
                "startup",
                "datetime",
                "about"
            ]
        );
    }

    #[test]
    fn search_matches_title_and_keywords() {
        let page = find("appearance").unwrap();
        assert!(page.matches("APPEAR") && page.matches("blur") && page.matches(""));
        assert!(!page.matches("bluetooth"));
    }
}
