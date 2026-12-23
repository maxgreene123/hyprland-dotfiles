//! Power: idle timers (written to hypridle.conf, see `hypridle.rs`) and
//! the session actions: lock, suspend, log out, restart, power off.

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use super::{Ctx, Page};
use crate::hypridle::{self, duration_text};
use crate::store::Power;
use crate::task::{self, Latest};
use crate::{system, ui};

pub const PAGE: Page = Page {
    id: "power",
    title: "Power",
    icon: "system-shutdown-symbolic",
    keywords: &[
        "idle",
        "auto lock",
        "screen timeout",
        "turn off",
        "blank",
        "suspend",
        "sleep",
        "hypridle",
        "log out",
        "logout",
        "sign out",
        "reboot",
        "restart",
        "shut down",
        "shutdown",
        "power off",
    ],
    build,
};

/// Timer choices in seconds; 0 = never.
const TIMES: [u32; 10] = [0, 60, 120, 180, 300, 600, 900, 1800, 3600, 7200];

/// Under a timer that is not shorter than the one for suspend.
const NOT_REACHED: &str = "Not reached: the system suspends by then";

fn time_label(seconds: u32) -> String {
    if seconds == 0 {
        "Never".into()
    } else {
        duration_text(seconds)
    }
}

struct State {
    ctx: Rc<Ctx>,
    writer: Latest,
    /// Weak: the rows' handlers own this state.
    lock_row: glib::WeakRef<adw::ComboRow>,
    screen_off_row: glib::WeakRef<adw::ComboRow>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let power = ctx.store.get().power.clone();
    let state = Rc::new(State {
        ctx: ctx.clone(),
        writer: Latest::new(Duration::from_millis(300)),
        lock_row: glib::WeakRef::new(),
        screen_off_row: glib::WeakRef::new(),
    });
    let page = adw::PreferencesPage::new();
    let banner = adw::Banner::builder()
        .title("Install hypridle to enable idle timers")
        .revealed(false)
        .build();
    page.set_banner(Some(&banner));
    {
        let banner = banner.downgrade();
        task::read(
            || Ok(hypridle::installed()),
            move |installed| {
                if let (Ok(false), Some(banner)) = (installed, banner.upgrade()) {
                    banner.set_revealed(true);
                }
            },
        );
    }

    let idle = adw::PreferencesGroup::builder()
        .title("When Idle")
        .description("Saved to ~/.config/hypr/hypridle.conf; hypridle restarts to pick them up")
        .build();
    let timer_row = |title: &str, current: u32, apply: fn(&mut Power, u32)| {
        let mut times = TIMES.to_vec();
        if !times.contains(&current) {
            times.push(current);
            times.sort_unstable();
        }
        let labels: Vec<String> = times.iter().map(|t| time_label(*t)).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let selected = times.iter().position(|t| *t == current).unwrap_or(0);
        let state = state.clone();
        let row = ui::combo_row(title, &refs, selected, move |index| {
            let seconds = times[index];
            state.set(|p| apply(p, seconds));
        });
        ui::show_whole_items(&row); // beside `NOT_REACHED`
        row
    };
    let lock_row = timer_row("Lock the screen after", power.lock_after, |p, s| {
        p.lock_after = s
    });
    let screen_off_row = timer_row(
        "Turn the screen off after",
        power.screen_off_after,
        |p, s| p.screen_off_after = s,
    );
    state.lock_row.set(Some(&lock_row));
    state.screen_off_row.set(Some(&screen_off_row));
    state.show_order(&power);
    idle.add(&lock_row);
    idle.add(&screen_off_row);
    idle.add(&timer_row("Suspend after", power.suspend_after, |p, s| {
        p.suspend_after = s
    }));
    {
        let state = state.clone();
        idle.add(&ui::switch_row(
            "Lock before sleep",
            Some("Lock the screen whenever the system suspends"),
            power.lock_before_sleep,
            move |on| state.set(|p| p.lock_before_sleep = on),
        ));
    }
    page.add(&idle);
    page.add(&session_group(ctx));
    page.upcast()
}

impl State {
    fn set(self: &Rc<Self>, change: impl FnOnce(&mut Power)) {
        if !self.ctx.store.update(|s| change(&mut s.power)) {
            return;
        }
        let power = self.ctx.store.get().power.clone();
        self.show_order(&power);
        self.writer.run(
            move || hypridle::write_and_restart(&power),
            self.ctx.report("Idle timers"),
        );
    }

    /// Says under a timer that suspend does not wait for it.
    fn show_order(&self, power: &Power) {
        let suspend = power.suspend_after;
        for (row, after) in [
            (&self.lock_row, power.lock_after),
            (&self.screen_off_row, power.screen_off_after),
        ] {
            if let Some(row) = row.upgrade() {
                let late = suspend > 0 && after >= suspend;
                row.set_subtitle(if late { NOT_REACHED } else { "" });
            }
        }
    }
}

/// One session action: the command, and a confirmation for the ones
/// that close apps.
struct Action {
    title: &'static str,
    icon: &'static str,
    argv: &'static [&'static str],
    /// `(heading, body, button)`; `None` runs at once.
    confirm: Option<(&'static str, &'static str, &'static str)>,
    /// Started without waiting (the lock screen runs until unlocked).
    detached: bool,
}

const ACTIONS: [Action; 5] = [
    Action {
        title: "Lock Screen",
        icon: "system-lock-screen-symbolic",
        argv: &["uwsm", "app", "--", "hyprlock"],
        confirm: None,
        detached: true,
    },
    Action {
        title: "Suspend",
        icon: "weather-clear-night-symbolic",
        argv: &["systemctl", "suspend"],
        confirm: None,
        detached: false,
    },
    Action {
        title: "Log Out",
        icon: "system-log-out-symbolic",
        argv: &["uwsm", "stop"],
        confirm: Some((
            "Log out?",
            "All apps close and the Hyprland session ends. Unsaved work is lost.",
            "Log Out",
        )),
        detached: false,
    },
    Action {
        title: "Restart",
        icon: "system-reboot-symbolic",
        argv: &["systemctl", "reboot"],
        confirm: Some((
            "Restart?",
            "All apps close and the computer restarts. Unsaved work is lost.",
            "Restart",
        )),
        detached: false,
    },
    Action {
        title: "Power Off",
        icon: "system-shutdown-symbolic",
        argv: &["systemctl", "poweroff"],
        confirm: Some((
            "Power off?",
            "All apps close and the computer shuts down. Unsaved work is lost.",
            "Power Off",
        )),
        detached: false,
    },
];

fn run_action(ctx: &Rc<Ctx>, action: &'static Action) {
    let (program, args) = (action.argv[0], &action.argv[1..]);
    if action.detached {
        if let Err(err) = system::spawn(program, args) {
            ctx.error(&format!("{}: {err}", action.title));
        }
        return;
    }
    // Suspend, reboot and power off may ask polkit (other sessions,
    // inhibitors).
    ctx.run(action.title, move || system::run_interactive(program, args));
}

fn session_group(ctx: &Rc<Ctx>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Session").build();
    for action in &ACTIONS {
        let row = adw::ActionRow::builder()
            .title(action.title)
            .activatable(true)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(action.icon));
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let ctx = ctx.clone();
        row.connect_activated(move |row| match action.confirm {
            None => run_action(&ctx, action),
            Some((heading, body, button)) => {
                let ctx = ctx.clone();
                ui::confirm(row, heading, body, button, move || run_action(&ctx, action));
            }
        });
        group.add(&row);
    }
    group
}

#[cfg(test)]
mod tests {
    use super::super::testing::{self, row, stub};
    use super::*;

    /// A lock or screen timer that suspend does not wait for says so, for as
    /// long as that is the case. The child's `systemctl` knows no hypridle.
    #[test]
    fn timers_behind_suspend_say_so() {
        let dir = system::scratch_dir("power-order");
        let config = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&config).unwrap();
        let settings = r#"{"power": {"lock_after": 300, "suspend_after": 300}}"#;
        std::fs::write(config.join("settings.json"), settings).unwrap();
        stub(&dir, "systemctl", "exit 1");
        system::gtk_child("pages::power::tests::child_order", &dir);
    }

    #[test]
    #[ignore = "run in a child process by timers_behind_suspend_say_so"]
    fn child_order() {
        let page = build(&testing::ctx());
        let timer = |title: &str| row::<adw::ComboRow>(&page, title);
        let (lock, screen, suspend) = (
            timer("Lock the screen after"),
            timer("Turn the screen off after"),
            timer("Suspend after"),
        );
        let choose = |row: &adw::ComboRow, seconds: u32| {
            let index = TIMES.iter().position(|time| *time == seconds);
            row.set_selected(index.unwrap() as u32);
        };
        let late =
            || [&lock, &screen].map(|row| row.subtitle().is_some_and(|text| text == NOT_REACHED));
        assert_eq!(late(), [true, false], "both after 5 minutes");
        choose(&screen, 600);
        assert_eq!(late(), [true, true]);
        choose(&lock, 180);
        assert_eq!(late(), [false, true]);
        choose(&suspend, 900);
        assert_eq!(late(), [false, false]);
        choose(&suspend, 60);
        assert_eq!(late(), [true, true]);
        choose(&suspend, 0);
        assert_eq!(late(), [false, false]);
        assert!(
            [lock, screen]
                .iter()
                .all(|row| row.subtitle().is_none_or(|text| text.is_empty()))
        );
    }
}
