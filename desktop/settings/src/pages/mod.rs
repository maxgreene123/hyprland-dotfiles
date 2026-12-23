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
mod trackpad;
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
    /// Case-insensitive match on title, id or keywords. Each word can be in
    /// another one: "mouse speed" is in none of them as a whole.
    pub fn matches(&self, query: &str) -> bool {
        let title = self.title.to_lowercase();
        query.to_lowercase().split_whitespace().all(|word| {
            title.contains(word)
                || self.id.contains(word)
                || self.keywords.iter().any(|k| k.contains(word))
        })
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
    trackpad::PAGE,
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

    /// Shows `text` as plain text; `timeout` in seconds, else the default.
    fn add_toast(&self, text: &str, timeout: Option<u32>) {
        let toast = adw::Toast::new(text);
        toast.set_use_markup(false);
        if let Some(timeout) = timeout {
            toast.set_timeout(timeout);
        }
        if let Some(toasts) = self.toasts.upgrade() {
            toasts.add_toast(toast);
        }
    }

    fn toast(&self, text: &str) {
        self.add_toast(text, None);
    }

    /// Shows an error as a toast and logs it.
    pub fn error(&self, text: &str) {
        eprintln!("hyprland-settings: {text}");
        self.add_toast(text, Some(8));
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

/// Helpers for tests that build pages in a child of `system::gtk_child`.
#[cfg(test)]
pub mod testing {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use adw::prelude::*;

    use super::*;

    /// Puts a shell script called `name` in front of the real program.
    pub fn stub(dir: &Path, name: &str, script: &str) {
        let path = dir.join("bin").join(name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Starts GTK; the `Ctx` has the settings of the child's scratch folder
    /// and no window.
    pub fn ctx() -> Rc<Ctx> {
        assert!(crate::system::is_gtk_child(), "only run as a child");
        adw::init().expect("a display");
        let (store, _) = Store::load();
        let applier = Applier::new(&store.get());
        Rc::new(Ctx {
            applier,
            store,
            toasts: glib::WeakRef::new(),
            window: glib::WeakRef::new(),
        })
    }

    /// Every `T` in `root`.
    pub fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
        let mut found = Vec::new();
        let root = root.upcast_ref::<gtk::Widget>();
        found.extend(root.downcast_ref::<T>().cloned());
        let mut child = root.first_child();
        while let Some(widget) = child {
            found.extend(find(&widget));
            child = widget.next_sibling();
        }
        found
    }

    /// The first row of type `T` called `title`.
    pub fn row<T: IsA<adw::PreferencesRow>>(root: &impl IsA<gtk::Widget>, title: &str) -> T {
        let rows = find::<adw::PreferencesRow>(root).into_iter();
        let mut rows = rows.filter(|row| row.title() == title);
        rows.find_map(|row| row.downcast().ok()).expect(title)
    }

    /// Runs the main loop until `done`, for 5 seconds at most.
    pub fn wait(done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() && Instant::now() < deadline {
            while glib::MainContext::default().iteration(false) {}
            std::thread::sleep(Duration::from_millis(5));
        }
        done()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use adw::prelude::*;

    use super::*;

    /// Every page, built under a toast overlay like the window does and
    /// then dropped, frees its widgets and its state (and so the `Ctx`),
    /// and changes no setting on the way.
    #[test]
    fn pages_are_freed_with_their_widgets() {
        let dir = crate::system::scratch_dir("pages");
        // Not the defaults, so a handler that fires while a page is built
        // or disposed (a combo losing its selection) would show.
        let settings = serde_json::json!({
            "appearance": { "color_scheme": "prefer-light", "cursor_size": 32, "accent_color": "#3584e4" },
            "display": { "night_light": { "enabled": true, "temperature": 3000 }, "vibrance": true },
            "input": { "accel_profile": "adaptive", "follow_mouse": 2, "kb_layout": "de" },
            "power": { "lock_after": 300 },
            "notifications": { "dnd": true, "max_popups": 3, "quiet_fullscreen": true },
            "clock": { "format": "24h" },
            "wallpaper": { "fit_mode": "contain", "monitor": "DP-9", "lock_screen": true }
        });
        let config = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("settings.json"), settings.to_string()).unwrap();
        crate::system::gtk_child("pages::tests::child_pages_are_freed", &dir);
    }

    #[test]
    #[ignore = "run in a child process by pages_are_freed_with_their_widgets"]
    fn child_pages_are_freed() {
        assert!(crate::system::is_gtk_child(), "only run as a child");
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
    fn search_matches_title_and_keywords() {
        let page = find("appearance").unwrap();
        assert!(page.matches("APPEAR") && page.matches("blur") && page.matches(""));
        assert!(!page.matches("bluetooth"));
    }

    /// The first page listed for words people use for a setting.
    #[test]
    fn search_finds_settings_by_their_usual_words() {
        for (id, queries) in [
            ("wallpaper", "background, desktop background, lock screen"),
            (
                "appearance",
                "dark mode, dark theme, light, font size, text size, gaps, window gaps, \
                 rounded corners, transparency, icons, cursor size, accent color",
            ),
            (
                "input",
                "mouse, mouse speed, pointer speed, keyboard, keyboard layout, caps lock, \
                 key repeat, language",
            ),
            ("trackpad", "touchpad, two finger scroll, tap to click"),
            (
                "apps",
                "default browser, web browser, pdf, mkv, file associations, text editor",
            ),
            ("startup", "autostart, launch at login, startup programs"),
            (
                "datetime",
                "time zone, timezone, clock, 24 hour, 24-hour clock, date",
            ),
            ("about", "processor, version, kernel, graphics card, memory"),
        ] {
            for query in queries.split(", ") {
                let first = PAGES.iter().find(|page| page.matches(query));
                assert_eq!(first.map(|page| page.id), Some(id), "{query}");
            }
        }
    }
}
