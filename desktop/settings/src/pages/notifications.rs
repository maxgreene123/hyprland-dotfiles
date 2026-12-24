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
