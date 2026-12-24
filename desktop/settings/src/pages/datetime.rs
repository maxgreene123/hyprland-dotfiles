//! Date & Time: the current time, time zone and network time through
//! `timedatectl` (changes ask for authorisation through polkit; a cancel
//! or failure puts the rows back), and the bar clock format.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::{Ctx, Page};
use crate::{system, task, ui};

pub const PAGE: Page = Page {
    id: "datetime",
    title: "Date & Time",
    icon: "preferences-system-time-symbolic",
    keywords: &[
        "clock format",
        "time zone",
        "timezone",
        "ntp",
        "network time",
        "internet time",
        "automatically",
        "now",
        "synchronize",
        "12h",
        "24h",
        "12-hour",
        "24-hour",
        "am/pm",
        "date and time",
    ],
    build,
};

/// The time zone chooser's item while the system's zone has no name.
const NO_ZONE: &str = "Not set";

/// Seconds between two looks at whether the clock is synchronized.
const SYNC_CHECK: u32 = if cfg!(test) { 1 } else { 10 };

const FORMATS: [(&str, &str); 2] = [("12h", "12-hour (1:30 PM)"), ("24h", "24-hour (13:30)")];

/// The fields of `timedatectl show` the page uses.
#[derive(Debug, Clone, Default, PartialEq)]
struct TimeState {
    timezone: String,
    can_ntp: bool,
    ntp: bool,
    synchronized: bool,
}

impl TimeState {
    fn waits_for_sync(&self) -> bool {
        self.ntp && !self.synchronized
    }
}

/// Parses `timedatectl show` (`Key=value` lines).
fn parse_show(text: &str) -> TimeState {
    let mut state = TimeState::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let yes = value.trim() == "yes";
        match key.trim() {
            "Timezone" => state.timezone = value.trim().to_owned(),
            "CanNTP" => state.can_ntp = yes,
            "NTP" => state.ntp = yes,
            "NTPSynchronized" => state.synchronized = yes,
            _ => {}
        }
    }
    state
}

/// A time zone name `timedatectl set-timezone` can take: `Area/City`
/// style, no spaces or leading dashes.
fn valid_zone(zone: &str) -> bool {
    !zone.is_empty()
        && zone.len() <= 64
        && zone.starts_with(|c: char| c.is_ascii_alphabetic())
        && zone
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

/// Puts `current` in front of `zones` if it is not one of them. timedated
/// gives no name when /etc/localtime is not a link: then an empty one is
/// listed (`NO_ZONE`). The combo always shows an item, and the one it shows
/// cannot be picked, so that must not be another zone.
fn include_zone(zones: &mut Vec<String>, current: &str) {
    zones.retain(|zone| !zone.is_empty());
    if !zones.iter().any(|zone| zone == current) {
        zones.insert(0, current.to_owned());
    }
}

/// A zone as the chooser lists it. With spaces: its search must find
/// "new york".
fn zone_label(zone: &str) -> String {
    match zone {
        "" => NO_ZONE.to_owned(),
        zone => zone.replace('_', " "),
    }
}

fn load() -> Result<TimeState, String> {
    system::run("timedatectl", &["show"]).map(|text| parse_show(&text))
}

fn zones() -> Result<Vec<String>, String> {
    let text = system::run("timedatectl", &["list-timezones"])?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|z| valid_zone(z))
        .map(str::to_owned)
        .collect())
}

struct State {
    ctx: Rc<Ctx>,
    now: adw::ActionRow,
    ntp: adw::SwitchRow,
    zone: adw::ComboRow,
    /// The zones behind `zone`'s items; empty for `NO_ZONE`.
    zones: RefCell<Vec<String>>,
    current: RefCell<TimeState>,
    updating: Cell<bool>,
    /// A `timedatectl` change is running (maybe waiting on polkit): the
    /// rows stay locked and keep the choice, even if the page is shown
    /// again meanwhile. Its end reads the real state.
    changing: Cell<bool>,
    /// The row that had the focus when a change locked it.
    focused: RefCell<Option<gtk::Widget>>,
    reads: ui::Reads,
    ticker: RefCell<Option<glib::SourceId>>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let (page, state) = new_page(ctx);
    // Read and tick whenever the page is shown; the handler owns the state.
    let weak = Rc::downgrade(&state);
    let visit = move || {
        state.load(false);
        state.start_ticker();
    };
    ui::on_visit(&page, visit, move || {
        if let Some(id) = weak.upgrade().and_then(|state| state.ticker.take()) {
            id.remove();
        }
    });
    page.upcast()
}

fn new_page(ctx: &Rc<Ctx>) -> (adw::PreferencesPage, Rc<State>) {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder()
        .title("Date &amp; Time")
        .build();
    let now = adw::ActionRow::builder().title("Now").build();
    now.add_css_class("property");
    let ntp = adw::SwitchRow::builder()
        .title("Set time automatically")
        .sensitive(false)
        .build();
    let zone = adw::ComboRow::builder()
        .title("Time zone")
        .model(&gtk::StringList::new(&[]))
        .sensitive(false)
        .build();
    ui::search_by_string(&zone);
    ui::show_whole_items(&zone); // "America/Argentina/Buenos Aires"
    group.add(&now);
    group.add(&ntp);
    group.add(&zone);
    page.add(&group);

    let clock = adw::PreferencesGroup::builder()
        .title("Clock")
        .description("The clock on the bar and in the dashboard")
        .build();
    let format = ctx.store.get().clock.format.clone();
    let labels: Vec<&str> = FORMATS.iter().map(|(_, l)| *l).collect();
    let selected = FORMATS
        .iter()
        .position(|(id, _)| *id == format)
        .unwrap_or(0);
    let state = Rc::new(State {
        ctx: ctx.clone(),
        now,
        ntp: ntp.clone(),
        zone: zone.clone(),
        zones: RefCell::default(),
        current: RefCell::default(),
        updating: Cell::new(false),
        changing: Cell::new(false),
        focused: RefCell::default(),
        reads: ui::Reads::default(),
        ticker: RefCell::default(),
    });
    // Weak references: the state holds these rows, and the page's map
    // handler owns it.
    {
        let state = Rc::downgrade(&state);
        clock.add(&ui::combo_row("Format", &labels, selected, move |index| {
            let Some(state) = state.upgrade() else { return };
            state
                .ctx
                .store
                .update(|s| s.clock.format = FORMATS[index].0.into());
            state.tick();
        }));
    }
    page.add(&clock);

    {
        let state = Rc::downgrade(&state);
        ntp.connect_active_notify(move |row| {
            if let Some(state) = state.upgrade()
                && !state.updating.get()
            {
                state.set_ntp(row.is_active());
            }
        });
    }
    {
        let state = Rc::downgrade(&state);
        zone.connect_selected_notify(move |row| {
            let Some(state) = state.upgrade() else { return };
            if state.updating.get() {
                return;
            }
            let zone = state.zones.borrow().get(row.selected() as usize).cloned();
            if let Some(zone) = zone {
                state.set_zone(zone);
            }
        });
    }
    (page, state)
}

impl State {
    fn start_ticker(self: &Rc<Self>) {
        self.tick();
        if self.ticker.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let mut seconds = 0;
        let id = glib::timeout_add_seconds_local(1, move || {
            let Some(state) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            state.tick();
            seconds += 1;
            // The first answer from a time server can take a while.
            if seconds >= SYNC_CHECK {
                seconds = 0;
                if state.current.borrow().waits_for_sync() {
                    state.load(true);
                }
            }
            glib::ControlFlow::Continue
        });
        self.ticker.replace(Some(id));
    }

    /// Shows the time in the system's zone (GLib caches the zone it
    /// started with, so ask for the current one by name).
    fn tick(&self) {
        let zone = self.current.borrow().timezone.clone();
        let tz = if valid_zone(&zone) {
            glib::TimeZone::new(Some(zone.as_str()))
        } else {
            glib::TimeZone::local()
        };
        let Ok(now) = glib::DateTime::now(&tz) else {
            return;
        };
        let time = if self.ctx.store.get().clock.format == "24h" {
            "%H:%M:%S"
        } else {
            "%-I:%M:%S %p"
        };
        let text = now
            .format(&format!("%A, %-d %B %Y · {time}"))
            .map(|s| s.to_string())
            .unwrap_or_default();
        self.now.set_subtitle(&text);
    }

    /// Reads `timedatectl show` and, the first time, the zone list. While
    /// a change runs, nothing is read: its end does that. `again` is for
    /// repeated reads, which report no error.
    fn load(self: &Rc<Self>, again: bool) {
        if self.changing.get() {
            return;
        }
        let read = self.reads.start();
        let need_zones = self.zones.borrow().is_empty();
        let weak = Rc::downgrade(self);
        task::read(
            move || {
                let state = load()?;
                let zones = if need_zones { zones()? } else { Vec::new() };
                Ok((state, zones))
            },
            move |result| {
                let Some(state) = weak.upgrade() else { return };
                if !state.reads.is_newest(read) {
                    return;
                }
                match result {
                    Ok((current, zones)) => {
                        if !zones.is_empty() {
                            state.zones.replace(zones);
                        }
                        state.show(current);
                    }
                    Err(_) if again => {}
                    Err(err) => state.ctx.error(&format!("Date & time: {err}")),
                }
            },
        );
    }

    /// Sets the rows from `current`.
    fn show(&self, current: TimeState) {
        self.updating.set(true);
        self.ntp.set_active(current.ntp);
        self.ntp.set_sensitive(current.can_ntp);
        self.ntp
            .set_subtitle(match (current.can_ntp, current.ntp, current.synchronized) {
                (false, _, _) => "No network time service is available",
                (_, true, true) => "Network time (NTP) · synchronized",
                (_, true, false) => "Network time (NTP) · not synchronized yet",
                (_, false, _) => "Network time (NTP)",
            });
        let mut zones = self.zones.borrow_mut();
        let before = zones.first().cloned();
        include_zone(&mut zones, &current.timezone);
        let items = self.zone.model().map_or(0, |m| m.n_items()) as usize;
        if items != zones.len() || zones.first() != before.as_ref() {
            let labels: Vec<String> = zones.iter().map(|zone| zone_label(zone)).collect();
            ui::set_combo_items(&self.zone, &labels);
        }
        let index = zones.iter().position(|zone| *zone == current.timezone);
        self.zone.set_selected(index.unwrap_or(0) as u32);
        self.zone.set_sensitive(zones.len() > 1);
        drop(zones);
        self.current.replace(current);
        self.updating.set(false);
        if let Some(row) = self.focused.take() {
            ui::focus_again(&row);
        }
        self.tick();
    }

    /// Runs a `timedatectl` change; polkit may ask for a password, which
    /// can take a while (`run_interactive` waits up to 2 minutes).
    /// Afterwards (also on cancel or timeout) the rows show the real state
    /// again.
    fn change(self: &Rc<Self>, args: Vec<String>, what: &'static str) {
        if self.changing.replace(true) {
            return; // the rows are locked; nothing should get here
        }
        // The rows stay locked until the change ends.
        self.reads.start();
        let rows: [&gtk::Widget; 2] = [self.ntp.upcast_ref(), self.zone.upcast_ref()];
        let focused = rows.into_iter().find(|row| ui::has_focus_within(*row));
        self.focused.replace(focused.cloned());
        self.ntp.set_sensitive(false);
        self.zone.set_sensitive(false);
        let weak = Rc::downgrade(self);
        task::run(
            move || system::run_interactive("timedatectl", &args),
            move |result| {
                let Some(state) = weak.upgrade() else { return };
                state.changing.set(false);
                if let Err(err) = result {
                    state.ctx.error(&format!("{what}: {err}"));
                }
                state.load(false);
            },
        );
    }

    fn set_ntp(self: &Rc<Self>, on: bool) {
        let value = if on { "true" } else { "false" };
        self.change(
            vec!["set-ntp".into(), value.into()],
            "Could not change network time",
        );
    }

    fn set_zone(self: &Rc<Self>, zone: String) {
        if zone == self.current.borrow().timezone || !valid_zone(&zone) {
            return;
        }
        self.change(
            vec!["set-timezone".into(), zone],
            "Could not change the time zone",
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gtk::gdk;

    use super::super::screen::{self, Screen, calls};
    use super::super::testing::{self, settle, stub, wait};
    use super::*;

    /// The page sees the clock synchronize while it stays open, and stops
    /// looking then. A read that fails in between changes nothing.
    #[test]
    fn an_open_page_waits_for_the_time_server() {
        let dir = system::scratch_dir("clock");
        stub(
            &dir,
            "timedatectl",
            "cd \"$XDG_CONFIG_HOME\"\necho \"$1\" >> log\ncase \"$1\" in\n\
             list-timezones) echo UTC; echo Europe/Paris;;\n\
             *) printf 'Timezone=UTC\\nCanNTP=yes\\nNTP=yes\\n'; cat synced;;\nesac",
        );
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config/synced"), "NTPSynchronized=no").unwrap();
        system::gtk_child("pages::datetime::tests::child_sync", &dir);
    }

    #[test]
    #[ignore = "run in a child process by an_open_page_waits_for_the_time_server"]
    fn child_sync() {
        let (_page, state) = new_page(&testing::ctx());
        let config = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap());
        let synced = config.join("synced");
        let reads = || {
            let log = std::fs::read_to_string(config.join("log")).unwrap_or_default();
            log.lines().filter(|line| *line == "show").count()
        };
        let says = |text: &str| state.ntp.subtitle().is_some_and(|s| s.contains(text));
        state.load(false);
        assert!(wait(|| says("not synchronized yet")));
        assert_eq!(state.zones.borrow().len(), 2);

        std::fs::remove_file(&synced).unwrap(); // fails now
        state.start_ticker();
        assert!(wait(|| reads() >= 2));
        std::fs::write(&synced, "NTPSynchronized=yes").unwrap();
        assert!(wait(|| says("· synchronized")));
        let before = reads();
        testing::settle(Duration::from_millis(1500));
        assert_eq!(reads(), before);
        assert!(state.ntp.is_active() && state.ntp.is_sensitive());
    }

    /// Stands in for `timedatectl`, with a zone it can change.
    fn zones_stub(dir: &std::path::Path) {
        stub(
            dir,
            "timedatectl",
            "cd \"$XDG_CONFIG_HOME\"\ncase \"$1\" in\n\
             list-timezones) echo America/New_York; echo Europe/Paris; echo UTC;;\n\
             set-timezone) echo \"Timezone=$2\" > zone;;\n\
             *) cat zone; printf 'CanNTP=yes\\nNTP=yes\\nNTPSynchronized=yes\\n';;\nesac",
        );
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config/zone"), "Timezone=UTC\n").unwrap();
    }

    /// The rows are locked while a change runs, which drops the focus.
    #[test]
    fn a_changed_zone_keeps_the_focus() {
        let dir = system::scratch_dir("zone-focus");
        zones_stub(&dir);
        system::gtk_child("pages::datetime::tests::child_zone_focus", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_changed_zone_keeps_the_focus"]
    fn child_zone_focus() {
        use gtk::prelude::GtkWindowExt;
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        state.load(true);
        assert!(wait(|| state.zone.is_sensitive()));
        state.zone.grab_focus();
        state.zone.set_selected(1);
        assert!(!state.zone.is_sensitive());
        assert!(wait(|| state.current.borrow().timezone == "Europe/Paris"));
        let focus = GtkWindowExt::focus(&window);
        assert_eq!(focus.as_ref(), Some(state.zone.upcast_ref()));
    }

    /// People type the city, with a space in it.
    #[test]
    fn the_zone_search_finds_cities() {
        let dir = system::scratch_dir("zone-search");
        zones_stub(&dir);
        system::gtk_child("pages::datetime::tests::child_zone_search", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_zone_search_finds_cities"]
    fn child_zone_search() {
        let (_page, state) = new_page(&testing::ctx());
        state.load(true);
        assert!(wait(|| state.zone.is_sensitive()));
        let search = testing::find::<gtk::SearchEntry>(&state.zone).remove(0);
        // The first list view is the current zone in the row.
        let popup = testing::find::<gtk::ListView>(&state.zone).pop().unwrap();
        let listed = || {
            let model = popup.model().unwrap();
            let items = model.iter::<glib::Object>().flatten();
            let items = items.filter_map(|item| item.downcast::<gtk::StringObject>().ok());
            items.map(|i| i.string().to_string()).collect::<Vec<_>>()
        };
        for (text, zone) in [("paris", "Europe/Paris"), ("new york", "America/New York")] {
            search.set_text(text);
            assert!(wait(|| listed() == [zone]), "{text}: {:?}", listed());
        }
    }

    #[test]
    fn parses_timedatectl_show() {
        let text = "Timezone=America/New_York\nLocalRTC=no\nCanNTP=yes\nNTP=yes\n\
                    NTPSynchronized=no\nTimeUSec=Sat 2026-12-19 22:37:54 EST\n";
        assert_eq!(
            parse_show(text),
            TimeState {
                timezone: "America/New_York".into(),
                can_ntp: true,
                ntp: true,
                synchronized: false,
            }
        );
        assert_eq!(parse_show(""), TimeState::default());
    }

    #[test]
    fn the_current_zone_is_always_listed() {
        let mut zones = vec!["Africa/Abidjan".to_owned(), "UTC".to_owned()];
        include_zone(&mut zones, "UTC");
        assert_eq!(zones, ["Africa/Abidjan", "UTC"]);
        include_zone(&mut zones, "");
        assert_eq!(zones, ["", "Africa/Abidjan", "UTC"]);
        include_zone(&mut zones, "");
        assert_eq!(zones.len(), 3);
        include_zone(&mut zones, "Mars/Base");
        assert_eq!(zones, ["Mars/Base", "Africa/Abidjan", "UTC"]);
    }

    #[test]
    fn zone_names() {
        for zone in [
            "UTC",
            "America/New_York",
            "Etc/GMT+5",
            "America/Port-au-Prince",
        ] {
            assert!(valid_zone(zone), "{zone}");
        }
        for zone in ["", "-rf", "Europe/Berlin Paris", "../etc", "a;b"] {
            assert!(!valid_zone(zone), "{zone}");
        }
    }

    /// A child of its own with the page on a private screen. `timedatectl`
    /// answers from `$HOME/time`, which it changes; there are 600 zones. It
    /// waits for `$HOME/wait` to go, as for a password, and refuses while
    /// `$HOME/refuse` is there.
    fn on_screen(name: &str, time: &str) {
        let dir = system::scratch_dir(&format!("time-{name}"));
        screen::commands(&dir);
        stub(
            &dir,
            "timedatectl",
            "cd \"$HOME\"\necho \"timedatectl $*\" >> log\n\
             change() { while [ -e wait ]; do sleep 0.02; done\n\
             [ ! -e refuse ] || { echo 'Failed: Interactive authentication required.' >&2; exit 1; }\n\
             sed -i \"s,^$1=.*,$1=$2,\" time; }\n\
             case \"$1\" in\n\
             list-timezones) cat zones;;\n\
             set-timezone) change Timezone \"$2\";;\n\
             set-ntp) [ $2 = true ] && change NTP yes || change NTP no;;\n\
             show) cat time;;\nesac",
        );
        let mut zones: Vec<_> = (0..600).map(|n| format!("Made/Up_{n:03}")).collect();
        zones.extend([
            "America/Argentina/ComodRivadavia_and_more".into(),
            "Europe/Paris".into(),
        ]);
        std::fs::write(dir.join("zones"), zones.join("\n")).unwrap();
        std::fs::write(dir.join("time"), time).unwrap();
        system::gtk_child(&format!("pages::datetime::tests::child_{name}"), &dir);
    }

    const TIME: &str = "Timezone=Made/Up_000\nCanNTP=yes\nNTP=yes\nNTPSynchronized=yes\n";

    fn shown_zone(row: &adw::ComboRow) -> String {
        let item = row.selected_item().and_downcast::<gtk::StringObject>();
        item.map(|item| item.string().into()).unwrap_or_default()
    }

    /// The switch, the zones and the clock format; a refused password; and
    /// the page left while the password is asked for.
    #[test]
    fn the_time_is_set() {
        on_screen("set", TIME);
    }

    #[test]
    #[ignore = "run in a child process by the_time_is_set"]
    fn child_set() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("datetime", 800);
        let ntp: adw::SwitchRow = testing::row(&shown.page, "Set time automatically");
        let zone: adw::ComboRow = testing::row(&shown.page, "Time zone");
        let now: adw::ActionRow = testing::row(&shown.page, "Now");
        let home = system::home_dir();
        let ready = || assert!(wait(|| zone.is_sensitive()));
        ready();
        assert_eq!(
            (shown_zone(&zone).as_str(), ntp.is_active()),
            ("Made/Up 000", true)
        );

        // By mouse and by keyboard.
        screen.click(&ntp);
        assert!(wait(|| calls("set-ntp false").len() == 1));
        ready();
        assert!(!ntp.is_active());
        assert_eq!(ntp.subtitle().unwrap(), "Network time (NTP)");
        assert_eq!(shown.focused(), "Set time automatically");
        screen.key(gdk::Key::space);
        assert!(wait(|| calls("set-ntp true").len() == 1));
        ready();
        assert!(ntp.is_active());
        assert_eq!(shown.focused(), "Set time automatically");

        screen.open_list(&zone);
        screen.type_text("up 42");
        screen.key(gdk::Key::Down);
        screen.key(gdk::Key::Return);
        assert!(wait(|| calls("set-timezone").len() == 1));
        ready();
        assert_eq!(
            calls("set-timezone"),
            ["timedatectl set-timezone Made/Up_420"]
        );
        assert_eq!(shown_zone(&zone), "Made/Up 420");
        assert_eq!(shown.focused(), "Time zone");

        // Refused, or the password window closed: said, and as before.
        std::fs::write(home.join("refuse"), "").unwrap();
        screen.click(&ntp);
        shown.close_toast("Could not change network time: ");
        ready();
        assert!(ntp.is_active());
        screen.open_list(&zone);
        screen.type_text("paris");
        screen.key(gdk::Key::Down);
        screen.key(gdk::Key::Return);
        shown.close_toast("Could not change the time zone: ");
        ready();
        assert_eq!(shown_zone(&zone), "Made/Up 420");
        assert_eq!(shown.focused(), "Time zone");
        std::fs::remove_file(home.join("refuse")).unwrap();

        // The password is asked for: the rows are locked, five clicks do
        // nothing, and the page can be left and entered again.
        std::fs::write(home.join("wait"), "").unwrap();
        let before = calls("set-").len();
        screen.click_fast(&ntp);
        assert!(!ntp.is_sensitive() && !zone.is_sensitive());
        shown.leave();
        shown.enter();
        settle(Duration::from_millis(100));
        assert!(!ntp.is_sensitive() && !zone.is_sensitive() && !ntp.is_active());
        std::fs::remove_file(home.join("wait")).unwrap();
        ready();
        assert!(!ntp.is_active());
        assert_eq!(calls("set-").len(), before + 1);
        assert_eq!(shown.toast(), None);

        // The bar's clock, and this page's.
        let format: adw::ComboRow = testing::row(&shown.page, "Format");
        let twelve = || now.subtitle().is_some_and(|now| now.ends_with('M'));
        assert!(twelve());
        for (key, id) in [(gdk::Key::End, "24h"), (gdk::Key::Home, "12h")] {
            screen.open_list(&format);
            screen.key(key);
            screen.key(gdk::Key::Return);
            assert_eq!(shown.ctx.store.get().clock.format, id);
            assert_eq!(twelve(), id == "12h");
            assert_eq!(shown.focused(), "Format");
        }

        // Another tool sets the zone: there on the next visit.
        std::fs::write(
            home.join("time"),
            TIME.replace("Made/Up_000", "Europe/Paris"),
        )
        .unwrap();
        shown.leave();
        shown.enter();
        assert!(wait(|| shown_zone(&zone) == "Europe/Paris"));
        assert_eq!(calls("set-").len(), before + 1);
    }

    /// In the narrowest window, without network time and with a zone that is
    /// not in the list; then without an answer.
    #[test]
    fn a_narrow_page_without_network_time() {
        on_screen(
            "narrow",
            "Timezone=Mars/A_base_with_a_name_of_sixty_characters_that_goes_on_1\nCanNTP=no\nNTP=no\n",
        );
    }

    #[test]
    #[ignore = "run in a child process by a_narrow_page_without_network_time"]
    fn child_narrow() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("datetime", 360);
        let ntp: adw::SwitchRow = testing::row(&shown.page, "Set time automatically");
        let zone: adw::ComboRow = testing::row(&shown.page, "Time zone");
        assert!(wait(|| zone.is_sensitive()));
        assert!(!ntp.is_sensitive());
        assert_eq!(
            ntp.subtitle().unwrap(),
            "No network time service is available"
        );
        shown.assert_nothing_is_cut();
        std::fs::write(
            system::home_dir().join("bin/timedatectl"),
            "#!/bin/sh\necho 'no bus' >&2\nexit 1\n",
        )
        .unwrap();
        shown.leave();
        shown.enter();
        shown.close_toast("Date & time: timedatectl failed: no bus");
        // What it was the last time.
        assert_eq!(
            shown_zone(&zone),
            "Mars/A base with a name of sixty characters that goes on 1"
        );
    }
}
