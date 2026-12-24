//! Trackpad: scrolling, tapping, dragging and workspace swipes
//! (`input.touchpad.*`, `input.gestures.*`), applied live through
//! generated.lua.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::gio;

use super::input::{set, slider, switch};
use super::{Ctx, Page};
use crate::store::Input;
use crate::task::{self, Debounce};
use crate::ui;

pub const PAGE: Page = Page {
    id: "trackpad",
    title: "Trackpad",
    icon: "input-touchpad-symbolic",
    keywords: &[
        "touchpad",
        "laptop",
        "natural scrolling",
        "scroll speed",
        "direction",
        "tap to click",
        "right click",
        "middle click",
        "drag lock",
        "drag with more fingers",
        "gestures",
        "swipe distance",
        "switch workspaces",
        "new workspace at the end",
        "two fingers",
        "three fingers",
        "four fingers",
        "disable while typing",
        "palm rejection",
    ],
    build,
};

/// What a tap with two fingers clicks.
const TAP_MAP: [(&str, &str); 2] = [("lrm", "Right click"), ("lmr", "Middle click")];
const DRAG_LOCK: [&str; 3] = ["Off", "For a moment", "Until the next tap"];
const FINGER_DRAG: [&str; 3] = ["Off", "Three fingers", "Four fingers"];
/// The fingers behind the "Switch workspaces" choices.
const SWIPE: [(u32, &str); 3] = [
    (0, "Off"),
    (3, "Three-finger swipe"),
    (4, "Four-finger swipe"),
];

/// Descriptions of the first group (markup).
const SPEED: &str = "Pointer speed and acceleration are in Mouse &amp; Keyboard.";
const MISSING: &str = "No trackpad is connected; these apply when one is. \
                       Pointer speed and acceleration are in Mouse &amp; Keyboard.";

/// udev's device records, which libinput goes by too.
const UDEV_DATA: &str = "/run/udev/data";

/// udev writes several records for one device.
const HOTPLUG_DELAY: Duration = Duration::from_millis(300);

/// Whether udev counts an input device as a touchpad. By its record, not its
/// name: one behind a wireless receiver is called after the receiver.
fn has_trackpad(udev_data: &Path) -> Result<bool, String> {
    let entries = std::fs::read_dir(udev_data).map_err(|e| e.to_string())?;
    Ok(entries.flatten().any(|entry| {
        // Character devices of the input subsystem.
        entry.file_name().as_encoded_bytes().starts_with(b"c13:")
            && std::fs::read_to_string(entry.path())
                .is_ok_and(|text| text.lines().any(|line| line == "E:ID_INPUT_TOUCHPAD=1"))
    }))
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    build_with(ctx, Path::new(UDEV_DATA))
}

fn build_with(ctx: &Rc<Ctx>, udev_data: &Path) -> gtk::Widget {
    let input = ctx.store.get().input.clone();
    let page = adw::PreferencesPage::new();
    let general = general_group(ctx, &input);
    page.add(&general);
    page.add(&scroll_group(ctx, &input));
    let (clicks, finger_drag) = click_group(ctx, &input);
    page.add(&clicks);
    page.add(&gesture_group(ctx, &input, &finger_drag));
    // While the page is on screen, also when one is plugged in or out.
    let (general, udev_data) = (general.downgrade(), udev_data.to_owned());
    let folder = gio::File::for_path(&udev_data);
    let look = Rc::new(move || {
        let (general, udev_data) = (general.clone(), udev_data.clone());
        task::read(
            move || has_trackpad(&udev_data),
            move |found| {
                if let Some(general) = general.upgrade() {
                    let missing = found == Ok(false);
                    general.set_description(Some(if missing { MISSING } else { SPEED }));
                }
            },
        );
    });
    let watch = Rc::new(RefCell::new(None));
    let watching = watch.clone();
    let visit = move || {
        look();
        let flags = gio::FileMonitorFlags::WATCH_MOVES;
        let monitor = folder.monitor_directory(flags, gio::Cancellable::NONE);
        if let Ok(monitor) = &monitor {
            let (look, soon) = (look.clone(), Debounce::default());
            monitor.connect_changed(move |_, _, _, _| {
                let look = look.clone();
                soon.schedule(HOTPLUG_DELAY, move || look());
            });
        }
        watching.replace(monitor.ok());
    };
    ui::on_visit(&page, visit, move || drop(watch.take()));
    page.upcast()
}

fn general_group(ctx: &Rc<Ctx>, i: &Input) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Trackpad")
        .description(SPEED)
        .build();
    group.add(&ui::switch_row(
        "Disable while typing",
        Some("Ignores a palm on the trackpad"),
        i.touchpad.disable_while_typing,
        switch(ctx, |i, on| i.touchpad.disable_while_typing = on),
    ));
    group
}

fn scroll_group(ctx: &Rc<Ctx>, i: &Input) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Scrolling").build();
    group.add(&ui::switch_row(
        "Natural scrolling",
        Some("Content moves with the fingers"),
        i.touchpad.natural_scroll,
        switch(ctx, |i, on| i.touchpad.natural_scroll = on),
    ));
    group.add(&ui::slider_row(
        "Scroll speed",
        None,
        (0.1, 3.0, 0.05),
        2,
        i.touchpad.scroll_factor,
        slider(ctx, |i, v| i.touchpad.scroll_factor = v),
    ));
    group
}

/// The group and its "Drag with more fingers" row.
fn click_group(ctx: &Rc<Ctx>, i: &Input) -> (adw::PreferencesGroup, adw::ComboRow) {
    let t = &i.touchpad;
    let group = adw::PreferencesGroup::builder()
        .title("Clicking and Dragging")
        .build();
    let tap = ui::switch_row(
        "Tap to click",
        None,
        t.tap_to_click,
        switch(ctx, |i, on| i.touchpad.tap_to_click = on),
    );
    group.add(&tap);
    let selected = TAP_MAP.iter().position(|(id, _)| *id == t.tap_button_map);
    let c = ctx.clone();
    let tap_map = ui::combo_row(
        "Two-finger tap",
        &TAP_MAP.map(|(_, label)| label),
        selected.unwrap_or(0),
        move |index| set(&c, |i| i.touchpad.tap_button_map = TAP_MAP[index].0.into()),
    );
    tap_map.set_subtitle("Three fingers do the other: middle or right click");
    ui::show_whole_items(&tap_map);
    group.add(&tap_map);
    let tap_drag = ui::switch_row(
        "Tap and drag",
        Some("Tap, then hold and move to drag"),
        t.tap_and_drag,
        switch(ctx, |i, on| i.touchpad.tap_and_drag = on),
    );
    group.add(&tap_drag);
    let c = ctx.clone();
    let lock = ui::combo_row(
        "Drag lock",
        &DRAG_LOCK,
        t.drag_lock.min(2) as usize,
        move |index| set(&c, |i| i.touchpad.drag_lock = index as u32),
    );
    lock.set_subtitle("Keeps dragging after the finger lifts");
    ui::show_whole_items(&lock);
    group.add(&lock);
    let c = ctx.clone();
    let finger_drag = ui::combo_row(
        "Drag with more fingers",
        &FINGER_DRAG,
        t.drag_3fg.min(2) as usize,
        move |index| set(&c, |i| i.touchpad.drag_3fg = index as u32),
    );
    finger_drag.set_subtitle("Moves windows and selects text without a click");
    ui::show_whole_items(&finger_drag);
    group.add(&finger_drag);
    group.add(&ui::switch_row(
        "Click with fingers",
        Some("Two fingers right-click, three middle-click, instead of click areas"),
        t.clickfinger_behavior,
        switch(ctx, |i, on| i.touchpad.clickfinger_behavior = on),
    ));

    // What needs tapping is off with it.
    tap.bind_property("active", &tap_map, "sensitive")
        .sync_create()
        .build();
    tap.bind_property("active", &tap_drag, "sensitive")
        .sync_create()
        .build();
    let update = {
        let (tap, tap_drag) = (tap.downgrade(), tap_drag.downgrade());
        let lock = lock.downgrade();
        move || {
            if let (Some(tap), Some(tap_drag), Some(lock)) =
                (tap.upgrade(), tap_drag.upgrade(), lock.upgrade())
            {
                lock.set_sensitive(tap.is_active() && tap_drag.is_active());
            }
        }
    };
    update();
    let also = update.clone();
    tap.connect_active_notify(move |_| also());
    tap_drag.connect_active_notify(move |_| update());
    (group, finger_drag)
}

/// Says so when dragging has the fingers of the workspace swipe: libinput
/// then reports a swipe only if they move 5 mm in the first 80 ms.
fn swipe_subtitle(i: &Input) -> &'static str {
    match (i.gestures.workspace_swipe_fingers, i.touchpad.drag_3fg) {
        (3, 1) => "Three fingers drag, too: only a quick swipe switches",
        (4, 2) => "Four fingers drag, too: only a quick swipe switches",
        _ => "Swipe left or right for the next workspace",
    }
}

fn gesture_group(ctx: &Rc<Ctx>, i: &Input, finger_drag: &adw::ComboRow) -> adw::PreferencesGroup {
    let g = &i.gestures;
    let group = adw::PreferencesGroup::builder().title("Gestures").build();
    let fingers = SWIPE
        .iter()
        .position(|(fingers, _)| *fingers == g.workspace_swipe_fingers);
    let c = ctx.clone();
    let swipe = ui::combo_row(
        "Switch workspaces",
        &SWIPE.map(|(_, label)| label),
        fingers.unwrap_or(0),
        move |index| {
            set(&c, |i| {
                i.gestures.workspace_swipe_fingers = SWIPE[index].0;
            });
        },
    );
    swipe.set_subtitle(swipe_subtitle(i));
    // Connected after the handlers that save the choices.
    for row in [&swipe, finger_drag] {
        let (ctx, swipe) = (ctx.clone(), swipe.downgrade());
        row.connect_selected_notify(move |_| {
            if let Some(swipe) = swipe.upgrade() {
                swipe.set_subtitle(swipe_subtitle(&ctx.store.get().input));
            }
        });
    }
    ui::show_whole_items(&swipe);
    group.add(&swipe);
    let details: [gtk::Widget; 3] = [
        ui::switch_row(
            "Natural direction",
            Some("Workspaces move with the fingers"),
            g.workspace_swipe_invert,
            switch(ctx, |i, on| i.gestures.workspace_swipe_invert = on),
        )
        .upcast(),
        ui::slider_row(
            "Swipe distance",
            Some("Pixels to swipe for one workspace"),
            (100.0, 1000.0, 50.0),
            0,
            g.workspace_swipe_distance.into(),
            slider(ctx, |i, v| {
                i.gestures.workspace_swipe_distance = v.round() as u32;
            }),
        )
        .upcast(),
        ui::switch_row(
            "New workspace at the end",
            Some("Swiping past the last one opens another"),
            g.workspace_swipe_create_new,
            switch(ctx, |i, on| i.gestures.workspace_swipe_create_new = on),
        )
        .upcast(),
    ];
    for row in &details {
        group.add(row);
        swipe
            .bind_property("selected", row, "sensitive")
            .transform_to(|_, selected: u32| Some(selected != 0))
            .sync_create()
            .build();
    }
    group
}

#[cfg(test)]
mod tests {
    use super::super::testing::{self, row, stub, wait};
    use super::*;
    use crate::system;
    use std::collections::BTreeSet;

    #[test]
    fn a_trackpad_is_known_by_its_udev_record() {
        let dir = system::scratch_dir("udev");
        assert!(has_trackpad(&dir.join("missing")).is_err());
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        write("c13:64", "I:1\nE:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n");
        write("c13:65", "E:ID_INPUT_TOUCHPAD_INTEGRATION=external\n");
        write("+usb:1-1", "E:ID_INPUT_TOUCHPAD=1\n");
        assert_eq!(has_trackpad(&dir), Ok(false));
        write(
            "c13:66",
            "E:ID_INPUT=1\nE:ID_INPUT_TOUCHPAD=1\nE:ID_BUS=usb\n",
        );
        assert_eq!(has_trackpad(&dir), Ok(true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With no trackpad the page says so, not with one or two, also when they
    /// are plugged in and out while it is open.
    #[test]
    fn says_when_no_trackpad_is_connected() {
        let dir = system::scratch_dir("trackpad-missing");
        std::fs::create_dir_all(dir.join("udev")).unwrap();
        std::fs::write(dir.join("udev/c13:64"), "E:ID_INPUT_MOUSE=1\n").unwrap();
        testing::stub_session(&dir, &[("hyprctl", "echo ok")]);
        system::gtk_child("pages::trackpad::tests::child_missing", &dir);
    }

    #[test]
    #[ignore = "run in a child process by says_when_no_trackpad_is_connected"]
    fn child_missing() {
        let ctx = testing::ctx();
        let udev = system::home_dir().join("udev");
        let page = build_with(&ctx, &udev);
        let _window = testing::open(&page);
        let general = testing::find::<adw::PreferencesGroup>(&page).remove(0);
        let says = |text: &str| wait(|| general.description().as_deref() == Some(text));
        assert!(says(MISSING));
        testing::fits_narrow(&page);
        // The rows can be used for the trackpad that comes.
        assert!(row::<adw::SwitchRow>(&page, "Tap to click").is_sensitive());
        // As udev does: a new file, moved into place.
        let plug_in = |name: &str| {
            std::fs::write(udev.join(".new"), "E:ID_INPUT=1\nE:ID_INPUT_TOUCHPAD=1\n").unwrap();
            std::fs::rename(udev.join(".new"), udev.join(name)).unwrap();
        };
        plug_in("c13:65");
        assert!(says(SPEED));
        plug_in("c13:66");
        testing::settle(HOTPLUG_DELAY * 2);
        std::fs::remove_file(udev.join("c13:65")).unwrap();
        testing::settle(HOTPLUG_DELAY * 2);
        assert!(says(SPEED));
        std::fs::remove_file(udev.join("c13:66")).unwrap();
        assert!(says(MISSING));
        // Changes while the page is away show when it is opened again.
        page.unmap();
        plug_in("c13:65");
        testing::settle(HOTPLUG_DELAY * 2);
        assert!(says(MISSING));
        page.map();
        assert!(says(SPEED));
        testing::expect_commands(&["hyprctl"], &[]);
    }

    /// The options the page writes, by their Lua names, with the values that
    /// `hyprctl descriptions` of Hyprland 0.57.2 has for them.
    const OPTIONS: [(&str, &[&str]); 12] = [
        ("input.touchpad.disable_while_typing", &["true", "false"]),
        ("input.touchpad.natural_scroll", &["true", "false"]),
        ("input.touchpad.scroll_factor", &["0.1", "3"]), // 0 to 100
        ("input.touchpad.tap_to_click", &["true", "false"]),
        ("input.touchpad.tap_button_map", &["\"lrm\"", "\"lmr\""]),
        ("input.touchpad.tap_and_drag", &["true", "false"]),
        ("input.touchpad.drag_lock", &["0", "1", "2"]),
        ("input.touchpad.drag_3fg", &["0", "1", "2"]),
        ("input.touchpad.clickfinger_behavior", &["true", "false"]),
        ("gestures.workspace_swipe_invert", &["true", "false"]),
        ("gestures.workspace_swipe_distance", &["100", "1000"]), // 0 to 2000
        ("gestures.workspace_swipe_create_new", &["true", "false"]),
    ];

    /// Every control through all of its values, as a person sets them: the
    /// file and Hyprland get that option, with that value, and no other
    /// option changes.
    #[test]
    fn every_value_is_one_that_hyprland_takes() {
        let dir = system::scratch_dir("trackpad-values");
        testing::stub_session(&dir, &[("hyprctl", testing::KEEP_LIVE)]);
        system::gtk_child("pages::trackpad::tests::child_values", &dir);
    }

    #[test]
    #[ignore = "run in a child process by every_value_is_one_that_hyprland_takes"]
    fn child_values() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let page = build_with(&ctx, &system::home_dir());
        let _window = testing::open(&page);
        testing::fits_narrow(&page);
        let swipe_lines = || {
            let file = system::home_dir().join("config/hypr/generated.lua");
            let text = std::fs::read_to_string(file).unwrap_or_default();
            let lines = text.lines().filter(|line| line.contains("hl.gesture("));
            lines.map(str::to_owned).collect::<Vec<_>>()
        };
        let tried = RefCell::new(BTreeSet::new());
        let check = |option: &'static str, value: &'static str, change: &dyn Fn()| {
            testing::sets_option(&format!("{option} = {value}"), change);
            tried.borrow_mut().insert((option, value));
        };

        let switch = |title: &str| row::<adw::SwitchRow>(&page, title);
        let combo = |title: &str| row::<adw::ComboRow>(&page, title);
        // Its details can be used once the swipe is on.
        testing::pick(&combo("Switch workspaces"), "Three-finger swipe");
        for (title, option) in [
            (
                "Disable while typing",
                "input.touchpad.disable_while_typing",
            ),
            ("Natural scrolling", "input.touchpad.natural_scroll"),
            ("Tap and drag", "input.touchpad.tap_and_drag"),
            ("Click with fingers", "input.touchpad.clickfinger_behavior"),
            ("Natural direction", "gestures.workspace_swipe_invert"),
            (
                "New workspace at the end",
                "gestures.workspace_swipe_create_new",
            ),
            ("Tap to click", "input.touchpad.tap_to_click"),
        ] {
            assert!(switch(title).is_active(), "{title} is on by default");
            for on in ["false", "true"] {
                check(option, on, &|| testing::enter(&switch(title)));
                assert_eq!(switch(title).is_active(), on == "true");
                assert!(ui::has_focus_within(&switch(title)) || switch(title).is_focus());
            }
        }
        const TAP: &str = "input.touchpad.tap_button_map";
        const LOCK: &str = "input.touchpad.drag_lock";
        const FINGERS: &str = "input.touchpad.drag_3fg";
        for (title, label, option, value) in [
            ("Two-finger tap", "Middle click", TAP, "\"lmr\""),
            ("Two-finger tap", "Right click", TAP, "\"lrm\""),
            ("Drag lock", "For a moment", LOCK, "1"),
            ("Drag lock", "Until the next tap", LOCK, "2"),
            ("Drag lock", "Off", LOCK, "0"),
            ("Drag with more fingers", "Three fingers", FINGERS, "1"),
            ("Drag with more fingers", "Four fingers", FINGERS, "2"),
            ("Drag with more fingers", "Off", FINGERS, "0"),
        ] {
            check(option, value, &|| testing::pick(&combo(title), label));
            assert_eq!(testing::picked(&combo(title)), label);
        }
        const SPEED: &str = "input.touchpad.scroll_factor";
        const DISTANCE: &str = "gestures.workspace_swipe_distance";
        for (title, key, option, value) in [
            ("Scroll speed", gtk::ScrollType::Start, SPEED, "0.1"),
            ("Scroll speed", gtk::ScrollType::End, SPEED, "3"),
            ("Swipe distance", gtk::ScrollType::Start, DISTANCE, "100"),
            ("Swipe distance", gtk::ScrollType::End, DISTANCE, "1000"),
        ] {
            let slider = row::<adw::ActionRow>(&page, title);
            check(option, value, &|| testing::slide(&slider, key));
        }
        let all = OPTIONS.iter();
        let all = all.flat_map(|(option, values)| values.iter().map(|value| (*option, *value)));
        assert_eq!(*tried.borrow(), all.collect());

        // The swipe has a line of its own, at most one.
        for (label, fingers) in [
            ("Four-finger swipe", 4),
            ("Three-finger swipe", 3),
            ("Off", 0),
        ] {
            testing::pick(&combo("Switch workspaces"), label);
            let line = format!(
                "hl.gesture({{ fingers = {fingers}, direction = \"horizontal\", action = \"workspace\" }})"
            );
            let lines = if fingers == 0 { vec![] } else { vec![line] };
            assert!(
                wait(|| swipe_lines() == lines),
                "{label}: {:?}",
                swipe_lines()
            );
            for title in ["Natural direction", "New workspace at the end"] {
                assert_eq!(switch(title).is_sensitive(), fingers != 0);
            }
        }
        assert_eq!(testing::toast(&toasts), None);
    }

    /// Every row saves its own key, and the result is written and evaluated.
    #[test]
    fn rows_save_and_apply() {
        let dir = system::scratch_dir("trackpad");
        stub(
            &dir,
            "hyprctl",
            "printf '%s\\n' \"$@\" >> \"$XDG_CONFIG_HOME/evaluated\"; echo ok",
        );
        system::gtk_child("pages::trackpad::tests::child_rows", &dir);
    }

    #[test]
    #[ignore = "run in a child process by rows_save_and_apply"]
    fn child_rows() {
        let ctx = testing::ctx();
        let page = build(&ctx);
        let combo = |title: &str| row::<adw::ComboRow>(&page, title);
        let switch = |title: &str| row::<adw::SwitchRow>(&page, title);
        let saved = || ctx.store.get().input.clone();
        let swipe = combo("Switch workspaces");
        let distance: adw::ActionRow = row(&page, "Swipe distance");
        assert!(!distance.is_sensitive() && !switch("Natural direction").is_sensitive());

        swipe.set_selected(1);
        assert_eq!(saved().gestures.workspace_swipe_fingers, 3);
        assert!(distance.is_sensitive() && switch("Natural direction").is_sensitive());
        let subtitle = || swipe.subtitle().unwrap();
        assert!(subtitle().starts_with("Swipe left"), "{}", subtitle());
        combo("Drag with more fingers").set_selected(1);
        assert_eq!(saved().touchpad.drag_3fg, 1);
        assert!(subtitle().starts_with("Three fingers"), "{}", subtitle());
        swipe.set_selected(2);
        assert_eq!(saved().gestures.workspace_swipe_fingers, 4);
        assert!(subtitle().starts_with("Swipe left"), "{}", subtitle());

        combo("Two-finger tap").set_selected(1);
        combo("Drag lock").set_selected(2);
        assert_eq!(saved().touchpad.tap_button_map, "lmr");
        assert_eq!(saved().touchpad.drag_lock, 2);
        let scale = testing::find::<gtk::Scale>(&row::<adw::ActionRow>(&page, "Scroll speed"));
        scale[0].set_value(0.5);
        assert_eq!(saved().touchpad.scroll_factor, 0.5);

        // Without tapping there is no tap to drag with, or to lock.
        switch("Tap and drag").set_active(false);
        assert!(!combo("Drag lock").is_sensitive());
        switch("Tap and drag").set_active(true);
        assert!(combo("Drag lock").is_sensitive());
        switch("Tap to click").set_active(false);
        for title in ["Two-finger tap", "Drag lock"] {
            assert!(!combo(title).is_sensitive(), "{title}");
        }
        assert!(!switch("Tap and drag").is_sensitive());

        let config = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap());
        let read = |name: &str| std::fs::read_to_string(config.join(name)).unwrap_or_default();
        let gesture =
            "hl.gesture({ fingers = 4, direction = \"horizontal\", action = \"workspace\" })\n";
        assert!(wait(|| read("evaluated").contains(gesture)));
        assert!(!read("evaluated").contains("unset"));
        let file = read("hypr/generated.lua");
        assert!(file.ends_with(gesture), "{file}");
        for line in [
            "scroll_factor = 0.5,",
            "tap_to_click = false,",
            "tap_button_map = \"lmr\",",
            "drag_lock = 2,",
            "drag_3fg = 1,",
        ] {
            assert!(file.contains(line), "{line}: {file}");
        }
    }
}
