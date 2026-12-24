//! Notifications: do not disturb and popups, saved in settings.json
//! where Quickshell's `Settings.qml` reads them. Do not disturb has a saved
//! value (this page) and a live one in the shell, which the quick
//! controls and `quickshell ipc call shell dnd` change; the shell follows
//! the saved value whenever it changes (desktop/quickshell/README.md).

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;

use super::{Ctx, Page};
use crate::task::{self, Latest};
use crate::{hypridle, system, ui};

pub const PAGE: Page = Page {
    id: "notifications",
    title: "Notifications",
    icon: "preferences-system-notifications-symbolic",
    keywords: &[
        "do not disturb",
        "dnd",
        "show popups",
        "popups at once",
        "pop-ups",
        "alerts",
        "banners",
        "timeout",
        "hide in fullscreen",
        "games",
        "send test notification",
    ],
    build,
};

const DND_SUBTITLE: &str = "Popups stay hidden; notifications still collect in the list";

/// The live do-not-disturb value from `quickshell ipc call shell status`.
fn live_dnd() -> Result<bool, String> {
    let out = system::run("quickshell", &["ipc", "call", "shell", "status"])?;
    let status: serde_json::Value =
        serde_json::from_str(out.trim()).map_err(|e| format!("quickshell status: {e}"))?;
    status["dnd"]
        .as_bool()
        .ok_or_else(|| "quickshell status has no dnd".into())
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let n = ctx.store.get().notifications.clone();
    let page = adw::PreferencesPage::new();

    let dnd_group = adw::PreferencesGroup::new();
    let c = ctx.clone();
    let latest = Latest::new(Duration::from_millis(40));
    let dnd = ui::switch_row("Do not disturb", Some(DND_SUBTITLE), n.dnd, move |on| {
        if !c.store.update(|s| s.notifications.dnd = on) {
            return;
        }
        // The shell follows the saved value when the file changes; tell
        // it directly too, in case it is not watching the file.
        // `Latest`: a quick on, off ends off.
        let value = if on { "true" } else { "false" };
        latest.run(
            move || system::run("quickshell", &["ipc", "call", "shell", "dnd", value]).map(|_| ()),
            c.report("Do not disturb"),
        );
    });
    // The shell has the new value now; drop a "now … in the shell" suffix
    // read before it, or about to be.
    let reads = Rc::new(ui::Reads::default());
    let r = reads.clone();
    dnd.connect_active_notify(move |row| {
        r.start();
        row.set_subtitle(DND_SUBTITLE);
    });
    dnd_group.add(&dnd);
    page.add(&dnd_group);

    let popups = adw::PreferencesGroup::builder()
        .title("Popups")
        .description("Critical notifications stay until dismissed")
        .build();
    let c = ctx.clone();
    popups.add(&ui::slider_row(
        "Show popups for",
        Some("Seconds"),
        (1.0, 60.0, 1.0),
        0,
        f64::from(n.popup_timeout_ms) / 1000.0,
        move |seconds| {
            c.store
                .update(|s| s.notifications.popup_timeout_ms = (seconds.round() as u32) * 1000);
        },
    ));
    let max = adw::SpinRow::with_range(1.0, 20.0, 1.0);
    max.set_title("Popups at once");
    max.set_subtitle("Per screen; older ones wait in the list");
    // Text that is no number leaves the number, instead of setting the least.
    max.set_update_policy(gtk::SpinButtonUpdatePolicy::IfValid);
    max.set_value(n.max_popups.into());
    let c = ctx.clone();
    max.connect_value_notify(move |row| {
        c.store
            .update(|s| s.notifications.max_popups = row.value().round() as u32);
    });
    popups.add(&max);
    let c = ctx.clone();
    popups.add(&ui::switch_row(
        "Hide popups in fullscreen",
        Some("Critical ones still show; the others wait in the list"),
        n.quiet_fullscreen,
        move |on| {
            c.store.update(|s| s.notifications.quiet_fullscreen = on);
        },
    ));
    page.add(&popups);

    let test_group = adw::PreferencesGroup::new();
    let test = adw::ButtonRow::builder()
        .title("Send Test Notification")
        .start_icon_name("mail-send-symbolic")
        .build();
    let c = ctx.clone();
    test.connect_activated(move |_| {
        let seconds = c.store.get().notifications.popup_timeout_ms / 1000;
        let body = format!("Popups stay for {}.", hypridle::duration_text(seconds));
        c.run("Could not send a notification", move || {
            system::run(
                "notify-send",
                &[
                    "--app-name=Settings",
                    "--icon=preferences-system-notifications",
                    "Test notification",
                    &body,
                ],
            )
        });
    });
    test_group.add(&test);
    page.add(&test_group);

    // Show the shell's live value whenever the page is shown.
    let weak = dnd.downgrade();
    let saved = ctx.clone();
    let visit = move || {
        let weak = weak.clone();
        let saved = saved.clone();
        let (reads, read) = (reads.clone(), reads.start());
        task::read(live_dnd, move |result| {
            let Some(row) = weak.upgrade().filter(|_| reads.is_newest(read)) else {
                return;
            };
            let stored = saved.store.get().notifications.dnd;
            let live = match result {
                Ok(live) if live == stored => String::new(),
                Ok(live) => format!(
                    " · now {} in the shell (changed from quick controls)",
                    if live { "on" } else { "off" }
                ),
                Err(_) => " · Quickshell is not running".into(),
            };
            row.set_subtitle(&format!("{DND_SUBTITLE}{live}"));
        });
    };
    ui::on_visit(&page, visit, || {});
    page.upcast()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gtk::gdk;

    use super::super::screen::{self, Screen, calls};
    use super::super::testing::{find, row, settle, stub, wait};
    use super::*;

    /// Every control, by mouse and keyboard, with a shell that follows and
    /// one that is gone.
    #[test]
    fn notifications_are_set() {
        let dir = system::scratch_dir("notify");
        screen::commands(&dir);
        system::gtk_child("pages::notifications::tests::child_set", &dir);
    }

    #[test]
    #[ignore = "run in a child process by notifications_are_set"]
    fn child_set() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let home = system::home_dir();
        std::fs::write(home.join("shell"), "{\"dnd\":true}").unwrap();
        let shown = screen.open("notifications", 360);
        let saved = || shown.ctx.store.get().notifications.clone();
        let dnd: adw::SwitchRow = row(&shown.page, "Do not disturb");
        let says = |text: &str| wait(|| dnd.subtitle().is_some_and(|s| s.ends_with(text)));
        // The shell has another value than the file.
        assert!(says("now on in the shell (changed from quick controls)"));
        assert!(!dnd.is_active());
        shown.assert_nothing_is_cut();

        screen.click(&dnd);
        assert!(dnd.is_active() && saved().dnd);
        assert_eq!(dnd.subtitle().unwrap(), DND_SUBTITLE);
        assert!(wait(|| calls("shell dnd true").len() == 1));
        assert_eq!(shown.focused(), "Do not disturb");
        for _ in 0..5 {
            screen.key(gdk::Key::space);
        }
        assert!(!dnd.is_active() && !saved().dnd);
        settle(Duration::from_millis(300));
        assert_eq!(
            calls("shell dnd").last().unwrap(),
            "quickshell ipc call shell dnd false"
        );

        let slider: adw::ActionRow = row(&shown.page, "Show popups for");
        let slider = find::<gtk::Scale>(&slider).remove(0);
        let seconds = slider.value();
        slider.grab_focus();
        screen.key(gdk::Key::Right);
        assert_eq!(
            f64::from(saved().popup_timeout_ms),
            (seconds + 1.0) * 1000.0
        );
        screen.key(gdk::Key::End);
        assert_eq!(saved().popup_timeout_ms, 60_000);
        let label = slider.prev_sibling().and_downcast::<gtk::Label>().unwrap();
        assert_eq!(label.label(), "60");

        let most: adw::SpinRow = row(&shown.page, "Popups at once");
        for (typed, value) in [("7", 7), ("", 7), ("many", 7), ("99", 7), ("20", 20)] {
            screen.click(&find::<gtk::Text>(&most)[0]);
            screen.key_with(gdk::ModifierType::CONTROL_MASK, gdk::Key::a);
            screen.key(gdk::Key::BackSpace);
            screen.type_text(typed);
            screen.key(gdk::Key::Return);
            assert_eq!(
                (saved().max_popups, most.value()),
                (value, value.into()),
                "{typed}"
            );
        }
        assert!(!find::<gtk::Button>(&most)[1].is_sensitive());
        screen.click(&find::<gtk::Button>(&most)[0]);
        assert_eq!(saved().max_popups, 19);

        let fullscreen: adw::SwitchRow = row(&shown.page, "Hide popups in fullscreen");
        let was = fullscreen.is_active();
        screen.click(&fullscreen);
        assert_eq!(
            (fullscreen.is_active(), saved().quiet_fullscreen),
            (!was, !was)
        );

        let test: adw::ButtonRow = row(&shown.page, "Send Test Notification");
        screen.click(&test);
        assert!(wait(|| calls("notify-send").len() == 1));
        let sent = "notify-send --app-name=Settings --icon=preferences-system-notifications \
                    Test notification Popups stay for 1 minute.";
        assert_eq!(calls("notify-send"), [sent]);
        assert_eq!(
            (shown.focused().as_str(), shown.toast()),
            ("Send Test Notification", None)
        );
        for name in ["quickshell", "notify-send"] {
            stub(&home, name, "echo 'nobody there' >&2; exit 1");
        }
        screen.key(gdk::Key::Return);
        shown.close_toast("Could not send a notification: notify-send failed: nobody there");
        screen.click(&dnd);
        shown.close_toast("Do not disturb: quickshell failed: nobody there");
        assert!(dnd.is_active() && saved().dnd);
        shown.leave();
        shown.enter();
        assert!(says(" · Quickshell is not running"));
        shown.assert_nothing_is_cut();
        assert_eq!(shown.toast(), None);
    }
}
