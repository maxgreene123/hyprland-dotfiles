//! Notifications: do not disturb and popup timing, saved in settings.json
//! where Quickshell's `Settings.qml` reads them. Do not disturb has a saved
//! value (this page) and a live one in the shell, which the quick
//! controls and `quickshell ipc call shell dnd` change; the shell follows
//! the saved value whenever it changes (desktop/quickshell/README.md).

use std::rc::Rc;

use adw::prelude::*;

use super::{Ctx, Page};
use crate::{system, task, ui};

pub const PAGE: Page = Page {
    id: "notifications",
    title: "Notifications",
    icon: "preferences-system-notifications-symbolic",
    keywords: &[
        "do not disturb",
        "dnd",
        "popups",
        "banners",
        "timeout",
        "test",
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
    let dnd = ui::switch_row("Do not disturb", Some(DND_SUBTITLE), n.dnd, move |on| {
        if !c.store.update(|s| s.notifications.dnd = on) {
            return;
        }
        // The shell follows the saved value when the file changes; tell
        // it directly too, in case it is not watching the file.
        let value = if on { "true" } else { "false" };
        let c = c.clone();
        task::run(
            move || system::run_mutating("quickshell", &["ipc", "call", "shell", "dnd", value], ""),
            move |result| {
                if let Err(err) = result {
                    c.error(&format!("Do not disturb: {err}"));
                }
            },
        );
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
    max.set_value(n.max_popups.into());
    let c = ctx.clone();
    max.connect_value_notify(move |row| {
        c.store
            .update(|s| s.notifications.max_popups = row.value().round() as u32);
    });
    popups.add(&max);
    page.add(&popups);

    let test_group = adw::PreferencesGroup::new();
    let test = adw::ButtonRow::builder()
        .title("Send Test Notification")
        .start_icon_name("mail-send-symbolic")
        .build();
    let c = ctx.clone();
    test.connect_activated(move |_| {
        let seconds = c.store.get().notifications.popup_timeout_ms / 1000;
        let body = format!("Popups stay for {seconds} seconds.");
        let c = c.clone();
        task::run(
            move || {
                system::run_mutating(
                    "notify-send",
                    &[
                        "--app-name=Settings",
                        "--icon=preferences-system-notifications",
                        "Test notification",
                        &body,
                    ],
                    "",
                )
            },
            move |result| {
                if let Err(err) = result {
                    c.error(&format!("Could not send a notification: {err}"));
                }
            },
        );
    });
    test_group.add(&test);
    page.add(&test_group);

    // Show the shell's live value whenever the page is shown.
    let weak = dnd.downgrade();
    let saved = ctx.clone();
    page.connect_map(move |_| {
        let weak = weak.clone();
        let saved = saved.clone();
        task::run(live_dnd, move |result| {
            let Some(row) = weak.upgrade() else { return };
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
    });
    page.upcast()
}
