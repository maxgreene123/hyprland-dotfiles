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
///
/// Page handlers hold the `Ctx`, so it holds widgets only weakly: the toast
/// overlay contains every page, and a strong reference would keep them all
/// alive after the window closes.
pub struct Ctx {
    pub store: Rc<Store>,
    pub applier: Rc<Applier>,
    pub toasts: glib::WeakRef<adw::ToastOverlay>,
    pub window: glib::WeakRef<adw::ApplicationWindow>,
}

impl Ctx {
    fn window(&self) -> Option<adw::ApplicationWindow> {
        self.window.upgrade()
    }

    fn toast(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        if let Some(toasts) = self.toasts.upgrade() {
            toasts.add_toast(toast);
        }
    }

    /// Shows an error as a toast and logs it.
    pub fn error(&self, text: &str) {
        eprintln!("hyprland-settings: {text}");
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        toast.set_timeout(8);
        if let Some(toasts) = self.toasts.upgrade() {
            toasts.add_toast(toast);
        }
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
    use std::time::{Duration, Instant};

    use adw::prelude::*;

    use super::*;

    const CHILD: &str = "PAGES_TEST_CHILD";

    /// Every page, built under a toast overlay like the window does and
    /// then dropped, frees its widgets and its state (and so the `Ctx`),
    /// and changes no setting on the way. `child_pages_are_freed` runs in a
    /// child process: it needs a display, and settings, cache and GSettings
    /// point at a scratch folder and memory there, so nothing real is
    /// written.
    #[test]
    fn pages_are_freed_with_their_widgets() {
        if std::env::var_os(CHILD).is_some() {
            return;
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
            eprintln!("skipped: no display");
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("hyprland-settings-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Not the defaults, so a handler that fires while a page is built
        // or disposed (a combo losing its selection) would show.
        let settings = serde_json::json!({
            "appearance": { "color_scheme": "prefer-light", "cursor_size": 32, "accent_color": "#3584e4" },
            "display": { "night_light": { "enabled": true, "temperature": 3000 }, "vibrance": true },
            "input": { "accel_profile": "adaptive", "follow_mouse": 2, "kb_layout": "de" },
            "power": { "lock_after": 300 },
            "notifications": { "dnd": true, "max_popups": 3 },
            "clock": { "format": "24h" },
            "wallpaper": { "fit_mode": "contain", "monitor": "DP-9", "lock_screen": true }
        });
        let config = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("settings.json"), settings.to_string()).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "pages::tests::child_pages_are_freed",
                "--ignored",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("GSETTINGS_BACKEND", "memory")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "run in a child process by pages_are_freed_with_their_widgets"]
    fn child_pages_are_freed() {
        assert!(std::env::var_os(CHILD).is_some(), "only run as a child");
        adw::init().expect("a display");
        let (store, warnings) = Store::load();
        assert!(crate::system::config_dir().starts_with(std::env::var("XDG_CONFIG_HOME").unwrap()));
        let before = store.snapshot();
        assert!(warnings.is_empty() && before.wallpaper.monitor == "DP-9");
        let applier = Applier::new(&store.get());
        let context = glib::MainContext::default();
        let mut leaked = Vec::new();
        for page in PAGES {
            let toasts = adw::ToastOverlay::new();
            let ctx = Rc::new(Ctx {
                store: store.clone(),
                applier: applier.clone(),
                toasts: toasts.downgrade(),
                window: glib::WeakRef::new(),
            });
            let widget = page.widget(&ctx);
            toasts.set_child(Some(&widget));
            let (weak_ctx, weak_widget) = (Rc::downgrade(&ctx), widget.downgrade());
            drop((ctx, widget, toasts));
            // Reads the page started hold their callbacks until they end.
            let freed = || weak_ctx.strong_count() == 0 && weak_widget.upgrade().is_none();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !freed() && Instant::now() < deadline {
                while context.iteration(false) {}
                std::thread::sleep(Duration::from_millis(10));
            }
            if !freed() {
                leaked.push(page.id);
            }
        }
        assert!(leaked.is_empty(), "not freed: {leaked:?}");
        assert_eq!(store.snapshot(), before, "a page changed settings");
    }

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
