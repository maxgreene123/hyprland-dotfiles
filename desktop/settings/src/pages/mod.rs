//! Page registry. To add a page:
//!
//! 1. Create `src/pages/<id>.rs` exporting
//!    `pub const PAGE: Page = Page { id, title, icon, keywords, build };`
//!    with `fn build(ctx: &Rc<Ctx>) -> gtk::Widget`.
//! 2. Declare it below (`mod <id>;`) and add `<id>::PAGE` to `PAGES` where
//!    it belongs in the sidebar.
//!
//! Pages are built lazily the first time they are shown.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, pango};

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
#[cfg(test)]
pub mod screen;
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
    /// Whether the search lists the page for `query`: a word in its title, id
    /// or keywords starts with each word typed. If that finds no page at all,
    /// the middle of a word counts too: "phone" finds "headphones", but "dar"
    /// (for "dark") not "calendar".
    pub fn matches(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        let starts = |page: &Page| page.has_words(&query, starts_a_word);
        starts(self)
            || (!PAGES.iter().any(starts)
                && self.has_words(&query, |text, word| text.contains(word)))
    }

    /// Whether `is_in` finds each word of `query` in the title, the id or a
    /// keyword. Each can be in another one: "mouse speed" is in none of them
    /// as a whole. What is no letter or digit separates words: "two-finger".
    fn has_words(&self, query: &str, is_in: fn(&str, &str) -> bool) -> bool {
        let title = self.title.to_lowercase();
        let found = |word: &str| {
            is_in(&title, word)
                || is_in(self.id, word)
                || self.keywords.iter().any(|k| is_in(k, word))
        };
        let words = query.split(|c: char| !c.is_alphanumeric());
        let mut words = words.filter(|word| !word.is_empty());
        let only_fillers = words.clone().all(|word| FILLERS.contains(&word));
        words.all(|word| found(word) || (FILLERS.contains(&word) && !only_fillers))
    }

    pub fn widget(&self, ctx: &Rc<Ctx>) -> gtk::Widget {
        (self.build)(ctx)
    }
}

/// Words that say nothing about which setting, as in "change the wallpaper":
/// the search passes over them.
const FILLERS: &[&str] = &[
    "a", "after", "also", "and", "at", "before", "between", "change", "for", "from", "in", "my",
    "of", "on", "set", "the", "to", "use", "when", "while", "with",
];

/// Whether a word in `text` starts with `word`.
fn starts_a_word(text: &str, word: &str) -> bool {
    let mut found = text.match_indices(word);
    found.any(|(at, _)| !text[..at].ends_with(char::is_alphanumeric))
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

thread_local! {
    /// The texts of the toasts that are shown or wait for their turn.
    static TOASTS: RefCell<Vec<(String, glib::WeakRef<adw::Toast>)>> =
        const { RefCell::new(Vec::new()) };
}

/// The room for the text of a toast in a window of 360 px.
const TOAST_TEXT_WIDTH: i32 = 256;

/// What a toast is about: "Volume" in "Volume: pactl failed".
fn subject(text: &str) -> &str {
    text.split(": ").next().unwrap_or(text)
}

impl Ctx {
    fn window(&self) -> Option<adw::ApplicationWindow> {
        self.window.upgrade()
    }

    /// Shows `text` as plain text, an error for longer and at once: before
    /// what is shown or waits.
    ///
    /// Toasts are shown one after the other. So a text that is still there is
    /// not repeated (a slider can fail on every step), and an older toast
    /// about the same thing makes room.
    fn add_toast(&self, text: &str, error: bool) {
        let Some(toasts) = self.toasts.upgrade() else {
            return;
        };
        let old = TOASTS.with_borrow(Vec::clone).into_iter();
        let old = old.filter_map(|(shown, toast)| Some((shown, toast.upgrade()?)));
        let old: Vec<_> = old.collect();
        if old.iter().any(|(shown, _)| shown == text) {
            return;
        }
        for (shown, toast) in old {
            if subject(&shown) == subject(text) {
                toast.dismiss();
            }
        }
        // A toast's own title is cut at the end of its one line, and what to
        // do about an error stands there. The overlay asks for the height at
        // the natural width, so that has to fit in the narrowest window.
        let label = gtk::Label::builder()
            .label(text)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .lines(10)
            .ellipsize(pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        let title = adw::Clamp::builder()
            .maximum_size(TOAST_TEXT_WIDTH)
            .tightening_threshold(TOAST_TEXT_WIDTH)
            .child(&label)
            .build();
        let toast = adw::Toast::builder().custom_title(&title).build();
        if error {
            toast.set_timeout(8);
            toast.set_priority(adw::ToastPriority::High);
        }
        // Closed, timed out or replaced; something may still hold it then.
        toast.connect_dismissed(|toast| {
            TOASTS.with_borrow_mut(|toasts| {
                toasts.retain(|(_, other)| other.upgrade().is_some_and(|other| other != *toast));
            });
        });
        TOASTS.with_borrow_mut(|toasts| toasts.push((text.to_owned(), toast.downgrade())));
        toasts.add_toast(toast);
        // libadwaita reads only its own title out.
        let toasts = toasts.upcast_ref::<gtk::Widget>();
        toasts.announce(text, gtk::AccessibleAnnouncementPriority::Medium);
    }

    fn toast(&self, text: &str) {
        self.add_toast(text, false);
    }

    /// Shows an error as a toast and logs it.
    pub fn error(&self, text: &str) {
        eprintln!("hyprland-settings: {text}");
        self.add_toast(text, true);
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
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    use gtk::gio;

    use super::*;
    pub use crate::ui::find;

    /// Puts a shell script called `name` in front of the real program.
    pub fn stub(dir: &Path, name: &str, script: &str) {
        let path = dir.join("bin").join(name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Puts programs that only log in front of all those that would reach the
    /// session, such as `hyprctl` and `systemctl`: see `commands`. `answers`
    /// has shell scripts for those that say something, too.
    pub fn stub_session(dir: &Path, answers: &[(&str, &str)]) {
        for name in [
            "busctl",
            "hypridle",
            "hyprctl",
            "hyprlock",
            "hyprshade",
            "loginctl",
            "systemctl",
            "uwsm",
        ] {
            let answer = answers.iter().find(|(program, _)| *program == name);
            let answer = answer.map_or("", |(_, script)| script);
            let log = format!("echo \"{name} $*\" >> \"$HOME/commands\"");
            stub(dir, name, &format!("{log}\n{answer}"));
        }
    }

    /// Takes the commands that the programs of `stub_session` got: they have
    /// to be those `expected` that contain one of `about`, and not one more.
    #[track_caller]
    pub fn expect_commands(about: &[&str], expected: &[&str]) {
        let path = std::env::var("HOME").unwrap() + "/commands";
        let read = || {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let lines = text.lines().map(str::to_owned);
            let lines = lines.filter(|line| about.iter().any(|about| line.contains(about)));
            lines.collect::<Vec<_>>()
        };
        wait(|| read().len() >= expected.len());
        settle(Duration::from_millis(if expected.is_empty() {
            600
        } else {
            150
        }));
        assert_eq!(read(), expected);
        let _ = std::fs::remove_file(&path);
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

    /// `ctx` with an overlay, never shown, that holds its toasts.
    pub fn ctx_with_toasts() -> (Rc<Ctx>, adw::ToastOverlay) {
        let ctx = ctx();
        let toasts = adw::ToastOverlay::new();
        ctx.toasts.set(Some(&toasts));
        (ctx, toasts)
    }

    /// What the toast on screen says.
    pub fn toast(toasts: &adw::ToastOverlay) -> Option<String> {
        let labels = find::<gtk::Label>(toasts).into_iter();
        let mut texts = labels.map(|label| label.text().to_string());
        texts.find(|text| !text.is_empty()) // the button has none
    }

    /// What the toast on screen says, and closes it.
    pub fn take_toast(toasts: &adw::ToastOverlay) -> Option<String> {
        let text = toast(toasts)?;
        let button = find::<gtk::Button>(toasts).pop().expect("closes it");
        button.emit_clicked();
        Some(text)
    }

    /// The private system bus of a child, which ends with this.
    pub struct Bus(Child);

    impl Bus {
        pub fn start() -> Self {
            let bus = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--address"])
                .arg(std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap())
                .spawn()
                .expect("the tests need dbus-daemon");
            let bus = Self(bus);
            assert!(wait(|| Self::connect().is_some()));
            bus
        }

        pub fn connect() -> Option<gio::DBusConnection> {
            let address = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap();
            let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
            let cancellable = gio::Cancellable::NONE;
            gio::DBusConnection::for_address_sync(&address, flags, None, cancellable).ok()
        }

        /// Puts a service called `name` on the bus. `answer` runs on another
        /// thread for each call, and gives the reply or an error (its name
        /// and text).
        pub fn serve(
            name: &str,
            answer: impl Fn(
                &gio::DBusMessage,
            ) -> Result<Option<glib::Variant>, (&'static str, &'static str)>
            + Send
            + Sync
            + 'static,
        ) -> gio::DBusConnection {
            let conn = Self::connect().unwrap();
            conn.add_filter(move |conn, message, incoming| {
                if !incoming || message.message_type() != gio::DBusMessageType::MethodCall {
                    return Some(message.clone());
                }
                let reply = match answer(message) {
                    Ok(body) => {
                        let reply = message.new_method_reply();
                        if let Some(body) = body {
                            reply.set_body(&body);
                        }
                        reply
                    }
                    Err((name, text)) => message.new_method_error_literal(name, text),
                };
                let _ = conn.send_message(&reply, gio::DBusSendMessageFlags::NONE);
                None
            });
            conn.call_sync(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&(name, 0u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
            .unwrap();
            conn
        }

        /// The answer to GetManagedObjects, from its text form.
        pub fn objects(text: &str) -> Option<glib::Variant> {
            let kind = glib::VariantTy::new("(a{oa{sa{sv}}})").unwrap();
            Some(glib::Variant::parse(Some(kind), &format!("({text},)")).unwrap())
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// When the sliders in `root` take the wheel.
    pub fn wheel(root: &impl IsA<gtk::Widget>) -> Vec<gtk::PropagationPhase> {
        let sliders = find::<gtk::Scale>(root).into_iter();
        let controllers = sliders.flat_map(|slider| {
            let all = slider.observe_controllers();
            all.iter::<glib::Object>().flatten().collect::<Vec<_>>()
        });
        let wheels = controllers.filter_map(|c| c.downcast::<gtk::EventControllerScroll>().ok());
        wheels.map(|wheel| wheel.propagation_phase()).collect()
    }

    /// The first row of type `T` called `title`.
    pub fn row<T: IsA<adw::PreferencesRow>>(root: &impl IsA<gtk::Widget>, title: &str) -> T {
        let rows = find::<adw::PreferencesRow>(root).into_iter();
        let mut rows = rows.filter(|row| row.title() == title);
        rows.find_map(|row| row.downcast().ok()).expect(title)
    }

    /// Runs the main loop for `time`.
    pub fn settle(time: Duration) {
        let end = Instant::now() + time;
        wait(|| Instant::now() > end);
    }

    /// Clicks the button in `root` that says `label`.
    pub fn press(root: &impl IsA<gtk::Widget>, label: &str) {
        let mut buttons = find::<gtk::Button>(root).into_iter();
        let button = buttons.find(|b| b.label().is_some_and(|text| text == label));
        button.expect(label).emit_clicked();
    }

    /// Types `text` in the search of `row`, which is in `window`, then presses
    /// Down and Enter.
    pub fn pick_by_search(window: &impl IsA<gtk::Window>, row: &adw::ComboRow, text: &str) {
        let search = find::<gtk::SearchEntry>(row).remove(0);
        let popover = find::<gtk::Popover>(row).remove(0);
        let list = find::<gtk::ListView>(&popover).remove(0);
        search.grab_focus();
        search.set_text(text);
        search.emit_by_name::<()>("search-changed", &[]);
        let focus = || gtk::prelude::GtkWindowExt::focus(window).unwrap();
        assert!(focus().is_ancestor(&search), "{text:?}");
        assert!(list.child_focus(gtk::DirectionType::Down));
        assert!(focus().activate());
    }

    /// Opens `page` in a window that never comes on the screen: the page is
    /// mapped, so it runs what it does on a visit, and keys work.
    pub fn open(page: &impl IsA<gtk::Widget>) -> adw::Window {
        let window = adw::Window::builder().content(page).build();
        WidgetExt::realize(&window);
        page.map();
        // As in a window on the screen until somebody presses Tab.
        gtk::prelude::GtkWindowExt::set_focus_visible(&window, false);
        window
    }

    /// `open` for pages that need `Ctx::window`, which is there when `build`
    /// runs.
    pub fn open_app(ctx: &Rc<Ctx>, build: impl FnOnce() -> gtk::Widget) -> adw::ApplicationWindow {
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build(); // without an id it stays off the session bus
        app.register(gio::Cancellable::NONE).unwrap();
        let window = adw::ApplicationWindow::new(&app);
        ctx.window.set(Some(&window));
        let page = build();
        window.set_content(Some(&page));
        WidgetExt::realize(&window);
        page.map();
        gtk::prelude::GtkWindowExt::set_focus_visible(&window, false);
        window
    }

    /// Presses Enter on `control`; a button clicks a moment later. A switch
    /// row and a button row take it, too.
    pub fn enter(control: &impl IsA<gtk::Widget>) {
        let control = control.upcast_ref::<gtk::Widget>();
        assert!(control.is_sensitive(), "cannot be used");
        assert!(control.grab_focus(), "cannot have the focus");
        assert!(
            focus(control).expect("the focus").activate(),
            "takes no key"
        );
    }

    /// The dialog over the window of `page`, once it is there.
    pub fn dialog(page: &impl IsA<gtk::Widget>) -> adw::AlertDialog {
        let open = || visible_dialog(page).and_downcast::<adw::AlertDialog>();
        assert!(wait(|| open().is_some()), "no dialog");
        open().unwrap()
    }

    fn visible_dialog(page: &impl IsA<gtk::Widget>) -> Option<adw::Dialog> {
        match page.root()?.downcast::<adw::ApplicationWindow>() {
            Ok(window) => window.visible_dialog(),
            Err(root) => root.downcast::<adw::Window>().ok()?.visible_dialog(),
        }
    }

    /// Whether `page` has no dialog over it, after it had time to open.
    pub fn no_dialog(page: &impl IsA<gtk::Widget>) -> bool {
        wait(|| visible_dialog(page).is_none())
    }

    /// What has the focus in the window of `widget`.
    pub fn focus(widget: &impl IsA<gtk::Widget>) -> Option<gtk::Widget> {
        let window = widget.root().and_downcast::<gtk::Window>()?;
        gtk::prelude::GtkWindowExt::focus(&window)
    }

    /// The button in `root` with this label or tooltip.
    pub fn button(root: &impl IsA<gtk::Widget>, text: &str) -> gtk::Button {
        let mut buttons = find::<gtk::Button>(root).into_iter();
        let text = Some(text);
        let button =
            buttons.find(|b| b.label().as_deref() == text || b.tooltip_text().as_deref() == text);
        button.unwrap_or_else(|| panic!("no button {text:?}"))
    }

    /// Puts the pointer on the rows around `row`, or takes it away.
    pub fn point(row: &impl IsA<gtk::Widget>, on: bool) {
        let list = row.ancestor(gtk::ListBox::static_type()).expect("a list");
        match on {
            true => list.set_state_flags(gtk::StateFlags::PRELIGHT, false),
            false => list.unset_state_flags(gtk::StateFlags::PRELIGHT),
        }
    }

    /// Says that something changed at `path`, as iwd and BlueZ do.
    pub fn signal(from: &gio::DBusConnection, path: &str) {
        let changes = glib::Variant::parse(None, "('x', @a{sv} {}, @as [])").unwrap();
        let interface = "org.freedesktop.DBus.Properties";
        let sent = from.emit_signal(None, path, interface, "PropertiesChanged", Some(&changes));
        sent.unwrap();
    }

    /// Names that are hard to show: 60 letters without a space, right to
    /// left, emoji, and what would be markup.
    pub const NAMES: [&str; 5] = [
        "Extraordinarily_Long_Name_Of_Sixty_Letters_Without_One_Space",
        "Coffee House Upstairs, the Second Floor on the Garden Side 5",
        "بيت الجبل",
        "🎧🏠 Zoë",
        "AT&T <guest>",
    ];

    /// Lays `page` out as wide as in the narrowest window, 360 px, and checks
    /// that every text can be read and nothing goes over the edge.
    #[track_caller]
    pub fn fits_narrow(page: &impl IsA<gtk::Widget>) {
        const WIDTH: i32 = 360;
        crate::style::install();
        page.add_css_class("narrow");
        let width = page.measure(gtk::Orientation::Horizontal, -1).0;
        assert!(width <= WIDTH, "needs {width} px");
        page.allocate(WIDTH, 9000, -1, None);
        let on_page = |widget: &gtk::Widget| {
            let bounds = widget.compute_bounds(page).filter(|b| b.width() > 0.0);
            bounds.filter(|_| widget.is_mapped())
        };
        for label in find::<gtk::Label>(page) {
            let Some(bounds) = on_page(label.upcast_ref()) else {
                continue;
            };
            let text = label.text();
            let (left, right) = (bounds.x(), bounds.x() + bounds.width());
            assert!(
                left >= 0.0 && right <= WIDTH as f32,
                "{text}: {left} to {right}"
            );
            assert!(!label.layout().is_ellipsized(), "{text}: cut");
            let (height, lines) = (label.layout().pixel_size().1, label.layout().line_count());
            assert!(
                height <= label.height(),
                "{text}: {height} px in {}",
                label.height()
            );
            // Room for a few letters on a line.
            let most = 1 + text.chars().count() as i32 / 6;
            assert!(
                lines <= most,
                "{text}: {lines} lines in {} px",
                label.width()
            );
        }
        page.remove_css_class("narrow");
    }

    /// Picks the item `text` in the list of `row`, as a click or Enter there.
    pub fn pick(row: &adw::ComboRow, text: &str) {
        assert!(row.is_sensitive(), "cannot be used");
        let items = row.model().and_downcast::<gtk::StringList>().unwrap();
        let mut indices = 0..items.n_items();
        let index = indices.find(|index| items.string(*index).as_deref() == Some(text));
        let index = index.expect(text);
        let popover = find::<gtk::Popover>(row).remove(0); // the row has a list, too
        let list = find::<gtk::ListView>(&popover).remove(0);
        // Both of them select the item first.
        let selection = list.model().and_downcast::<gtk::SingleSelection>();
        selection.unwrap().set_selected(index);
        list.emit_by_name::<()>("activate", &[&index]);
    }

    /// The item that `row` shows.
    pub fn picked(row: &adw::ComboRow) -> String {
        let item = row.selected_item().and_downcast::<gtk::StringObject>();
        item.expect("an item").string().into()
    }

    /// Moves the slider in `row` with a key: an arrow is a step.
    pub fn slide(row: &impl IsA<gtk::Widget>, key: gtk::ScrollType) {
        let scale = find::<gtk::Scale>(row).remove(0);
        assert!(scale.is_sensitive() && scale.grab_focus());
        scale.emit_by_name::<()>("move-slider", &[&key]);
    }

    /// An answer of `stub_session` for `hyprctl`: keeps what it last had to
    /// evaluate, for `sets_option`.
    pub const KEEP_LIVE: &str = "case \"$1\" in eval) echo \"$2\" > \"$HOME/live\";; esac; echo ok";

    /// The options in Lua of the app, as `input.touchpad.drag_lock = 0`.
    pub fn options(lua: &str) -> Vec<String> {
        let (mut tables, mut options) = (Vec::new(), Vec::new());
        for line in lua.lines().map(|line| line.trim().trim_end_matches(',')) {
            if let Some(table) = line.strip_suffix(" = {") {
                tables.push(table);
            } else if line == "}" {
                tables.pop();
            } else if !tables.is_empty() && line.contains(" = ") {
                options.push(format!("{}.{line}", tables.join(".")));
            }
        }
        options
    }

    /// Runs `change`, and checks that Hyprland gets `option` and no other
    /// new value, now and at its next start.
    #[track_caller]
    pub fn sets_option(option: &str, change: impl FnOnce()) {
        let home = crate::system::home_dir();
        let read = |path: &str| {
            let text = std::fs::read_to_string(home.join(path));
            options(&text.unwrap_or_default())
        };
        const FILE: &str = "config/hypr/generated.lua";
        let before = read(FILE);
        let _ = std::fs::remove_file(home.join("live"));
        change();
        let has = |options: &[String]| options.iter().any(|line| line == option);
        assert!(wait(|| has(&read("live"))), "{option}: {:?}", read("live"));
        let after = read(FILE);
        assert_eq!(after, read("live"));
        if before.is_empty() {
            return; // the first change writes all of them
        }
        assert_eq!(after.len(), before.len());
        let changed = after.iter().zip(&before).filter(|(now, was)| now != was);
        let changed: Vec<_> = changed.map(|(now, _)| now.as_str()).collect();
        assert_eq!(changed, [option]);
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

    use super::testing;
    use super::*;

    /// A slider fails on every step, and a change is tried again.
    #[test]
    fn toasts_do_not_pile_up() {
        let dir = crate::system::scratch_dir("toasts");
        crate::system::gtk_child("pages::tests::child_toasts", &dir);
    }

    #[test]
    #[ignore = "run in a child process by toasts_do_not_pile_up"]
    fn child_toasts() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let shown = || testing::toast(&toasts);
        let close = || {
            let buttons = testing::find::<gtk::Button>(&toasts);
            buttons.last().expect("a toast").emit_clicked();
        };

        ctx.error("Volume: pactl failed");
        let first = toasts.first_child();
        for _ in 0..30 {
            ctx.error("Volume: pactl failed");
        }
        assert_eq!(toasts.first_child(), first, "flashes");
        assert_eq!(shown().as_deref(), Some("Volume: pactl failed"));
        let held = TOASTS.with_borrow(|toasts| toasts[0].1.upgrade()); // as by GTK
        close();
        assert_eq!(shown(), None, "the same again");

        // The second error is about the last try; the third is something else,
        // and the newest. A message that is no error waits.
        ctx.toast("Default saved: Files");
        ctx.error("Could not connect to Home: wrong");
        ctx.error("Could not connect to Home: too far");
        ctx.error("Volume: pactl failed");
        for text in [
            "Volume: pactl failed",
            "Could not connect to Home: too far",
            "Default saved: Files",
        ] {
            assert_eq!(shown().as_deref(), Some(text));
            close();
        }
        drop(held);
        assert_eq!(shown(), None);

        // A long one is whole in the narrowest window: the overlay takes the
        // height that fits the natural width.
        let long = "Default apps: /home/someone/.config/mimeapps.list could not be saved, and \
                    /home/someone/.config/mimeapps.list.new was left there: Permission denied \
                    (os error 13)";
        ctx.error(long);
        let label = testing::find::<gtk::Label>(&toasts).remove(0);
        let toast = toasts.first_child().unwrap();
        let (width, height) = (
            toast.measure(gtk::Orientation::Horizontal, -1).1,
            toast.measure(gtk::Orientation::Vertical, -1).1,
        );
        assert!(width <= 360, "{width} px");
        toast.allocate(width, height, -1, None);
        assert!(!label.layout().is_ellipsized() && label.layout().line_count() > 1);
        assert!(label.layout().pixel_size().1 <= label.height());
    }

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

    /// Every page listed for a search: what is typed starts a word, or is in
    /// the middle of one where nothing starts with it.
    #[test]
    fn search_prefers_the_start_of_a_word() {
        for (query, ids) in [
            ("dar", "appearance"), // not "calendar"
            ("star", "startup"),   // not "restart"
            ("lock screen", "wallpaper power"),
            ("sync", "display datetime"), // "g-sync"
            ("phone", "bluetooth sound"), // "headphones"
            ("touch pad", "trackpad"),    // "touchpad"
            ("full screen", "notifications"),
            ("up time", "notifications about"),
            ("change the wallpaper", "wallpaper"),
            ("open files with", "apps"),
            ("lock the screen after", "wallpaper power"),
            ("two-finger tap", "trackpad"),
            ("disk (/)", "apps about"),
            ("colour temperature", "display"),
            ("nothing like it", ""),
        ] {
            let listed = PAGES.iter().filter(|page| page.matches(query));
            let listed: Vec<_> = listed.map(|page| page.id).collect();
            assert_eq!(listed.join(" "), ids, "{query}");
        }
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
            ("wifi", "wireless network, internet"),
            ("bluetooth", "headset, headphones, pair, controller"),
            (
                "display",
                "screen resolution, refresh rate, scaling, freesync, g-sync, blue light, \
                 color temperature, brightness",
            ),
            ("sound", "output device, input device, microphone, volume"),
            (
                "power",
                "screen timeout, turn off screen, shutdown, shut down, logout, sign out, \
                 auto lock, sleep",
            ),
            ("notifications", "pop-ups, popups, alerts, do not disturb"),
            (
                "keybinds",
                "keyboard shortcuts, key bindings, keybindings, hotkeys",
            ),
        ] {
            for query in queries.split(", ") {
                let first = PAGES.iter().find(|page| page.matches(query));
                assert_eq!(first.map(|page| page.id), Some(id), "{query}");
            }
        }
    }
}
