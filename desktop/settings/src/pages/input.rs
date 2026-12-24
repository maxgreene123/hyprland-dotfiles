//! Mouse & Keyboard: `input.*` but the trackpad's, applied live through
//! generated.lua. Layouts, variants and options come from xkeyboard-config
//! (`xkb.rs`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;

use super::{Ctx, Page};
use crate::hypr::validate;
use crate::store::Input;
use crate::task;
use crate::ui;
use crate::xkb::{self, Xkb};

pub const PAGE: Page = Page {
    id: "input",
    title: "Mouse & Keyboard",
    icon: "input-mouse-symbolic",
    keywords: &[
        "mouse and keyboard",
        "pointer",
        "cursor",
        "speed",
        "sensitivity",
        "dpi",
        "acceleration",
        "left-handed",
        "left handed",
        "buttons",
        "natural scrolling",
        "reverse scroll direction",
        "wheel",
        "window focus follows mouse",
        "keyboard layout",
        "language",
        "variant",
        "xkb options",
        "caps lock",
        "capslock",
        "escape",
        "swap ctrl",
        "compose key",
        "key repeat rate",
        "repeat delay",
        "typing",
        "num lock",
        "numlock",
    ],
    build,
};

const ACCEL: [(&str, &str); 2] = [("flat", "Flat"), ("adaptive", "Adaptive")];
const FOLLOW: [&str; 4] = [
    "Click to focus",
    "Focus follows the mouse",
    "Mouse focus only; clicks move the keyboard",
    "Mouse and keyboard focus apart",
];

/// Saves an input change and applies it (debounced).
pub(super) fn set(ctx: &Rc<Ctx>, change: impl FnOnce(&mut Input)) {
    if ctx.store.update(|s| change(&mut s.input)) {
        ctx.apply_hyprland();
    }
}

pub(super) fn slider(ctx: &Rc<Ctx>, apply: fn(&mut Input, f64)) -> impl Fn(f64) + 'static {
    let ctx = ctx.clone();
    move |v| set(&ctx, |i| apply(i, v))
}

pub(super) fn switch(ctx: &Rc<Ctx>, apply: fn(&mut Input, bool)) -> impl Fn(bool) + 'static {
    let ctx = ctx.clone();
    move |on| set(&ctx, |i| apply(i, on))
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let input = ctx.store.get().input.clone();
    let page = adw::PreferencesPage::new();
    page.add(&mouse_group(ctx, &input));
    page.add(&Keyboard::build(ctx, &input, xkb::load));
    page.upcast()
}

fn mouse_group(ctx: &Rc<Ctx>, i: &Input) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Mouse").build();
    group.add(&ui::slider_row(
        "Pointer speed",
        Some("0 keeps the device's own speed"),
        (-1.0, 1.0, 0.05),
        2,
        i.sensitivity,
        slider(ctx, |i, v| i.sensitivity = v),
    ));
    let labels: Vec<&str> = ACCEL.iter().map(|(_, label)| *label).collect();
    let selected = ACCEL
        .iter()
        .position(|(id, _)| *id == i.accel_profile)
        .unwrap_or(0);
    let c = ctx.clone();
    let accel = ui::combo_row("Acceleration", &labels, selected, move |index| {
        set(&c, |i| i.accel_profile = ACCEL[index].0.into());
    });
    accel.set_subtitle("Flat moves the pointer the same distance at any speed");
    ui::show_whole_items(&accel);
    group.add(&accel);
    group.add(&ui::switch_row(
        "Left-handed",
        Some("Swap the left and right buttons"),
        i.left_handed,
        switch(ctx, |i, on| i.left_handed = on),
    ));
    group.add(&ui::switch_row(
        "Natural scrolling",
        Some("Content moves with the wheel, like on a touchscreen"),
        i.natural_scroll,
        switch(ctx, |i, on| i.natural_scroll = on),
    ));
    let c = ctx.clone();
    let follow = ui::combo_row(
        "Window focus",
        &FOLLOW,
        i.follow_mouse.min(3) as usize,
        move |index| set(&c, |i| i.follow_mouse = index as u32),
    );
    ui::show_whole_items(&follow);
    group.add(&follow);
    group
}

/// The keyboard rows; the layout lists load off the main thread.
struct Keyboard {
    ctx: Rc<Ctx>,
    layout_row: adw::ComboRow,
    variant_row: adw::ComboRow,
    options_row: adw::EntryRow,
    xkb: RefCell<Option<Xkb>>,
    /// Layout names behind `layout_row`'s items.
    layouts: RefCell<Vec<String>>,
    /// Variant names behind `variant_row`'s items ("" = default).
    variants: RefCell<Vec<String>>,
    updating: Cell<bool>,
}

impl Keyboard {
    fn build(ctx: &Rc<Ctx>, i: &Input, load: fn() -> Result<Xkb, String>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Keyboard").build();
        let layout_row = adw::ComboRow::builder()
            .title("Layout")
            .model(&gtk::StringList::new(&[i.kb_layout.as_str()]))
            .sensitive(false)
            .build();
        ui::search_by_string(&layout_row);
        ui::show_whole_items(&layout_row);
        let variant = match i.kb_variant.as_str() {
            "" => "Default",
            variant => variant,
        };
        let variant_row = adw::ComboRow::builder()
            .title("Variant")
            .model(&gtk::StringList::new(&[variant]))
            .sensitive(false)
            .build();
        ui::search_by_string(&variant_row);
        ui::show_whole_items(&variant_row);
        let options_row = adw::EntryRow::builder()
            .title("Options (caps:escape,compose:ralt)")
            .text(&i.kb_options)
            .show_apply_button(true)
            .build();
        group.add(&layout_row);
        group.add(&variant_row);
        group.add(&options_row);
        group.add(&ui::slider_row(
            "Repeat rate",
            Some("Characters per second while a key is held"),
            (5.0, 100.0, 1.0),
            0,
            i.repeat_rate.into(),
            slider(ctx, |i, v| i.repeat_rate = v.round() as u32),
        ));
        group.add(&ui::slider_row(
            "Repeat delay",
            Some("Milliseconds before a held key repeats"),
            (150.0, 1000.0, 10.0),
            0,
            i.repeat_delay.into(),
            slider(ctx, |i, v| i.repeat_delay = v.round() as u32),
        ));
        group.add(&ui::switch_row(
            "Num Lock on at login",
            None,
            i.numlock_by_default,
            switch(ctx, |i, on| i.numlock_by_default = on),
        ));
        let test = adw::EntryRow::builder()
            .title("Type here to test the keyboard")
            .build();
        group.add(&test);

        let keyboard = Rc::new(Keyboard {
            ctx: ctx.clone(),
            layout_row: layout_row.clone(),
            variant_row: variant_row.clone(),
            options_row: options_row.clone(),
            xkb: RefCell::default(),
            layouts: RefCell::default(),
            variants: RefCell::default(),
            updating: Cell::new(false),
        });
        // Weak references: `keyboard` holds these rows; the group owns it.
        {
            let keyboard = Rc::downgrade(&keyboard);
            layout_row.connect_selected_notify(move |_| {
                if let Some(keyboard) = keyboard.upgrade() {
                    keyboard.layout_picked();
                }
            });
        }
        {
            let keyboard = Rc::downgrade(&keyboard);
            variant_row.connect_selected_notify(move |_| {
                if let Some(keyboard) = keyboard.upgrade() {
                    keyboard.variant_picked();
                }
            });
        }
        {
            let keyboard = Rc::downgrade(&keyboard);
            options_row.connect_apply(move |row| {
                if let Some(keyboard) = keyboard.upgrade() {
                    keyboard.options_applied(&row.text());
                }
            });
            options_row.connect_changed(|row| row.remove_css_class("error"));
        }
        let weak = Rc::downgrade(&keyboard);
        task::read(load, move |result| {
            let Some(keyboard) = weak.upgrade() else {
                return;
            };
            match result {
                Ok(xkb) => {
                    keyboard.xkb.replace(Some(xkb));
                    keyboard.fill();
                }
                Err(err) => keyboard
                    .ctx
                    .error(&format!("Could not read keyboard layouts: {err}")),
            }
        });
        ui::own(&group, keyboard);
        group
    }

    /// Fills both combos from the stored layout and variant.
    fn fill(&self) {
        let xkb = self.xkb.borrow();
        let Some(xkb) = xkb.as_ref() else {
            return;
        };
        let input = self.ctx.store.get().input.clone();
        self.updating.set(true);
        let mut names: Vec<String> = Vec::new();
        let mut labels: Vec<String> = Vec::new();
        if input.kb_layout.contains(',') {
            names.push(input.kb_layout.clone());
            labels.push(format!("Several: {}", input.kb_layout));
        }
        for layout in &xkb.layouts {
            names.push(layout.name.clone());
            labels.push(format!("{} ({})", layout.description, layout.name));
        }
        if !names.contains(&input.kb_layout) {
            names.insert(0, input.kb_layout.clone());
            labels.insert(0, input.kb_layout.clone());
        }
        ui::set_combo_items(&self.layout_row, &labels);
        let index = names
            .iter()
            .position(|n| *n == input.kb_layout)
            .unwrap_or(0);
        self.layout_row.set_selected(index as u32);
        self.layout_row.set_sensitive(true);
        self.layouts.replace(names);
        self.fill_variants(xkb, &input.kb_layout, &input.kb_variant);
        self.updating.set(false);
    }

    fn fill_variants(&self, xkb: &Xkb, layout: &str, current: &str) {
        let mut names = vec![String::new()];
        let mut labels = vec!["Default".to_owned()];
        for variant in xkb.variants.get(layout).into_iter().flatten() {
            names.push(variant.name.clone());
            labels.push(variant.description.clone());
        }
        if !names.iter().any(|n| n == current) {
            names.push(current.to_owned());
            labels.push(current.to_owned());
        }
        ui::set_combo_items(&self.variant_row, &labels);
        let index = names.iter().position(|n| n == current).unwrap_or(0);
        self.variant_row.set_selected(index as u32);
        // Several layouts take a matching list of variants: edit them in
        // settings.json.
        self.variant_row.set_sensitive(!layout.contains(','));
        self.variants.replace(names);
    }

    fn layout_picked(&self) {
        if self.updating.get() {
            return;
        }
        let Some(layout) = self
            .layouts
            .borrow()
            .get(self.layout_row.selected() as usize)
            .cloned()
        else {
            return;
        };
        if !validate::xkb_list(&layout) || layout.is_empty() {
            return;
        }
        set(&self.ctx, |i| {
            if i.kb_layout != layout {
                i.kb_layout = layout.clone();
                i.kb_variant = String::new();
            }
        });
        if let Some(xkb) = self.xkb.borrow().as_ref() {
            self.updating.set(true);
            let variant = self.ctx.store.get().input.kb_variant.clone();
            self.fill_variants(xkb, &layout, &variant);
            self.updating.set(false);
        }
    }

    fn variant_picked(&self) {
        if self.updating.get() {
            return;
        }
        let Some(variant) = self
            .variants
            .borrow()
            .get(self.variant_row.selected() as usize)
            .cloned()
        else {
            return;
        };
        if validate::xkb_list(&variant) {
            set(&self.ctx, |i| i.kb_variant = variant);
        }
    }

    fn options_applied(&self, text: &str) {
        let options = text
            .split(',')
            .map(str::trim)
            .filter(|o| !o.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        let unknown: Vec<&str> = match self.xkb.borrow().as_ref() {
            Some(xkb) => options
                .split(',')
                .filter(|o| !o.is_empty() && !xkb.knows_option(o))
                .collect(),
            None => Vec::new(),
        };
        if !validate::xkb_list(&options) || !unknown.is_empty() {
            let what = if unknown.is_empty() {
                options.clone()
            } else {
                unknown.join(", ")
            };
            // The text stays, to be corrected.
            self.options_row.add_css_class("error");
            return self.ctx.error(&format!(
                "Unknown keyboard option: {what}. The valid ones are under \"! option\" in {}",
                xkb::EVDEV_LST
            ));
        }
        set(&self.ctx, |i| i.kb_options = options.clone());
        if options != text {
            self.show_options(&options);
        }
    }

    /// Changes the text of the options row, which shows its Apply button
    /// for any change while it has one.
    fn show_options(&self, options: &str) {
        self.options_row.set_show_apply_button(false);
        self.options_row.set_text(options);
        self.options_row.set_show_apply_button(true);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{self, find, row, sets_option, stub, wait};
    use super::*;
    use crate::system;

    /// Applied options are written back without spaces and empty parts;
    /// that must not count as a new text to apply. Wrong ones stay as they
    /// were typed, and the toast says where the valid ones are.
    #[test]
    fn options_are_tidied_or_left_to_be_corrected() {
        let dir = system::scratch_dir("input");
        stub(&dir, "hyprctl", "echo ok");
        system::gtk_child("pages::input::tests::child_options", &dir);
    }

    #[test]
    #[ignore = "run in a child process by options_are_tidied_or_left_to_be_corrected"]
    fn child_options() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let group = Keyboard::build(&ctx, &Input::default(), xkb::load);
        let layout: adw::ComboRow = testing::row(&group, "Layout");
        assert!(wait(|| layout.is_sensitive())); // the valid options are read
        let row = find::<adw::EntryRow>(&group).remove(0);
        // Never shown. The row offers to apply only what is typed into it,
        // so it needs the focus.
        let _window = adw::Window::builder().content(&group).build();
        assert!(row.grab_focus());
        let apply = || {
            let mut buttons = find::<gtk::Button>(&row).into_iter();
            buttons.find(|b| b.has_css_class("apply-button")).unwrap()
        };
        for (typed, shown, wrong) in [
            ("caps:escape, ", "caps:escape", None),
            ("no spaces!", "no spaces!", Some("no spaces!")),
            (
                "caps:escape,caps:up",
                "caps:escape,caps:up",
                Some("caps:up"),
            ),
            ("caps:escape", "caps:escape", None),
        ] {
            row.set_text(typed);
            assert!(apply().is_child_visible());
            assert!(!row.has_css_class("error"), "before {typed:?}");
            apply().emit_clicked();
            assert_eq!(row.text(), shown);
            assert_eq!(ctx.store.get().input.kb_options, "caps:escape");
            assert!(!apply().is_child_visible(), "Apply stays after {typed:?}");
            assert_eq!(row.has_css_class("error"), wrong.is_some());
            if let Some(wrong) = wrong {
                let text = testing::toast(&toasts).unwrap();
                assert!(text.starts_with(&format!("Unknown keyboard option: {wrong}. ")));
                let list = text.split_whitespace().last().unwrap();
                assert!(std::path::Path::new(list).is_file(), "{text}");
            }
        }
    }

    /// Typing "german", then Down and Enter picks German, the match with the
    /// focus, and not German (Austria).
    #[test]
    fn enter_picks_the_layout_with_the_focus() {
        let dir = system::scratch_dir("input-layout");
        stub(&dir, "hyprctl", "echo ok");
        system::gtk_child("pages::input::tests::child_layout", &dir);
    }

    #[test]
    #[ignore = "run in a child process by enter_picks_the_layout_with_the_focus"]
    fn child_layout() {
        let ctx = testing::ctx();
        let group = Keyboard::build(&ctx, &Input::default(), xkb::load);
        let window = adw::Window::builder().content(&group).build(); // never shown
        let layout: adw::ComboRow = testing::row(&group, "Layout");
        assert!(wait(|| layout.is_sensitive()));
        for (typed, picked) in [("german", "de"), ("span", "es"), ("english (u", "gb")] {
            testing::pick_by_search(&window, &layout, typed);
            assert_eq!(ctx.store.get().input.kb_layout, picked, "{typed:?}");
            let shown = layout.selected_item().and_downcast::<gtk::StringObject>();
            let shown = shown.unwrap().string();
            assert!(shown.ends_with(&format!("({picked})")), "{shown}");
        }
    }

    /// Each control through its values, as a person sets them: the file and
    /// Hyprland get that option, and no other one changes.
    #[test]
    fn every_control_sets_its_option() {
        let dir = system::scratch_dir("input-controls");
        testing::stub_session(&dir, &[("hyprctl", testing::KEEP_LIVE)]);
        system::gtk_child("pages::input::tests::child_controls", &dir);
    }

    #[test]
    #[ignore = "run in a child process by every_control_sets_its_option"]
    fn child_controls() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let page = build(&ctx);
        let _window = testing::open(&page);
        let combo = |title: &str| row::<adw::ComboRow>(&page, title);
        assert!(wait(|| combo("Layout").is_sensitive()));
        testing::fits_narrow(&page);

        for (title, option) in [
            ("Left-handed", "input.left_handed"),
            ("Natural scrolling", "input.natural_scroll"),
            ("Num Lock on at login", "input.numlock_by_default"),
        ] {
            let switch = row::<adw::SwitchRow>(&page, title);
            for on in [true, false] {
                sets_option(&format!("{option} = {on}"), || testing::enter(&switch));
                assert_eq!(switch.is_active(), on);
                assert!(ui::has_focus_within(&switch) || switch.is_focus());
            }
        }
        use gtk::ScrollType::{End, Start, StepBackward, StepForward};
        for (title, key, option) in [
            ("Pointer speed", End, "input.sensitivity = 1"),
            ("Pointer speed", StepBackward, "input.sensitivity = 0.95"),
            ("Pointer speed", Start, "input.sensitivity = -1"),
            ("Repeat rate", StepForward, "input.repeat_rate = 26"),
            ("Repeat rate", End, "input.repeat_rate = 100"),
            ("Repeat rate", Start, "input.repeat_rate = 5"),
            ("Repeat delay", StepForward, "input.repeat_delay = 610"),
            ("Repeat delay", End, "input.repeat_delay = 1000"),
            ("Repeat delay", Start, "input.repeat_delay = 150"),
        ] {
            let slider = row::<adw::ActionRow>(&page, title);
            sets_option(option, || testing::slide(&slider, key));
        }
        for (title, label, option) in [
            (
                "Acceleration",
                "Adaptive",
                "input.accel_profile = \"adaptive\"",
            ),
            ("Acceleration", "Flat", "input.accel_profile = \"flat\""),
            ("Window focus", FOLLOW[0], "input.follow_mouse = 0"),
            ("Window focus", FOLLOW[2], "input.follow_mouse = 2"),
            ("Window focus", FOLLOW[3], "input.follow_mouse = 3"),
            ("Window focus", FOLLOW[1], "input.follow_mouse = 1"),
            ("Layout", "German (de)", "input.kb_layout = \"de\""),
            (
                "Variant",
                "German (no dead keys)",
                "input.kb_variant = \"nodeadkeys\"",
            ),
            ("Variant", "Default", "input.kb_variant = \"\""),
        ] {
            sets_option(option, || testing::pick(&combo(title), label));
            assert_eq!(testing::picked(&combo(title)), label);
        }
        testing::fits_narrow(&page);

        // Another layout has other variants: the chosen one goes.
        testing::pick(&combo("Variant"), "German (no dead keys)");
        testing::pick(&combo("Layout"), "Spanish (es)");
        assert_eq!(testing::picked(&combo("Variant")), "Default");
        let layout = || {
            let input = &ctx.store.get().input;
            (input.kb_layout.clone(), input.kb_variant.clone())
        };
        assert_eq!(layout(), ("es".into(), "".into()));
        testing::expect_commands(&["reload"], &[]);

        // Enter applies the options, as the button does.
        let options = row::<adw::EntryRow>(&page, "Options (caps:escape,compose:ralt)");
        let entry = options.delegate().and_downcast::<gtk::Text>().unwrap();
        entry.grab_focus();
        options.set_text("caps:escape");
        sets_option("input.kb_options = \"caps:escape\"", || {
            entry.emit_activate()
        });
        assert!(entry.is_focus());
        options.set_text("");
        sets_option("input.kb_options = \"\"", || entry.emit_activate());

        // What is typed to test the keys goes nowhere.
        let _ = std::fs::remove_file(system::home_dir().join("commands"));
        let before = ctx.store.snapshot();
        let test = row::<adw::EntryRow>(&page, "Type here to test the keyboard");
        let entry = test.delegate().and_downcast::<gtk::Text>().unwrap();
        entry.grab_focus();
        test.set_text("a test");
        entry.emit_activate();
        testing::expect_commands(&["hyprctl"], &[]);
        assert_eq!(ctx.store.snapshot(), before);
        assert_eq!(testing::toast(&toasts), None);
    }

    /// `hyprctl` that fails until there is a file `works`.
    const FAILS: &str = "[ -e \"$HOME/works\" ] || { echo 'no socket'; exit 1; }";

    /// Without Hyprland a change is saved for its next start, and says what
    /// went wrong. Five quick presses are one change.
    #[test]
    fn a_change_that_hyprland_did_not_get_is_told() {
        let dir = system::scratch_dir("input-fails");
        let answer = format!("{FAILS}\n{}", testing::KEEP_LIVE);
        testing::stub_session(&dir, &[("hyprctl", &answer)]);
        let config = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&config).unwrap();
        let input = r#"{"input": {"kb_layout": "us,de", "kb_variant": ",nodeadkeys"}}"#;
        std::fs::write(config.join("settings.json"), input).unwrap();
        system::gtk_child("pages::input::tests::child_fails", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_change_that_hyprland_did_not_get_is_told"]
    fn child_fails() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let page = build(&ctx);
        let _window = testing::open(&page);
        let layout = row::<adw::ComboRow>(&page, "Layout");
        assert!(wait(|| layout.is_sensitive()));
        let switch = row::<adw::SwitchRow>(&page, "Left-handed");
        for _ in 0..5 {
            testing::enter(&switch);
        }
        assert!(wait(|| switch.is_active()));
        assert!(wait(|| testing::toast(&toasts).is_some()));
        let text = testing::take_toast(&toasts).unwrap();
        assert!(text.contains("no socket"), "{text}");
        let evals = std::fs::read_to_string(system::home_dir().join("commands")).unwrap();
        let evals = evals
            .lines()
            .filter(|line| line.starts_with("hyprctl eval"));
        assert_eq!(evals.count(), 1);
        let file = system::hypr_dir().join("generated.lua");
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("left_handed = true,"));
        assert!(ctx.store.get().input.left_handed);

        // The next change brings the one before along.
        std::fs::write(system::home_dir().join("works"), "").unwrap();
        testing::enter(&row::<adw::SwitchRow>(&page, "Natural scrolling"));
        let live = || std::fs::read_to_string(system::home_dir().join("live")).unwrap_or_default();
        assert!(wait(|| live().contains("natural_scroll = true,")));
        assert!(live().contains("left_handed = true,"));
        assert_eq!(testing::toast(&toasts), None);

        // Several layouts, from settings.json, stay until one is chosen.
        let variant = row::<adw::ComboRow>(&page, "Variant");
        assert_eq!(testing::picked(&layout), "Several: us,de");
        assert_eq!(testing::picked(&variant), ",nodeadkeys");
        assert!(!variant.is_sensitive() && live().contains("kb_layout = \"us,de\""));
        testing::fits_narrow(&page);
        testing::pick(&layout, "German (de)");
        assert!(variant.is_sensitive());
        assert_eq!(testing::picked(&variant), "Default");
        assert!(wait(|| live().contains("kb_layout = \"de\"")));
        assert!(live().contains("kb_variant = \"\""));
    }

    /// Without the list of layouts the page says why, shows the ones in use
    /// and still takes options.
    #[test]
    fn a_missing_list_of_layouts_is_told() {
        let dir = system::scratch_dir("input-no-list");
        testing::stub_session(&dir, &[("hyprctl", testing::KEEP_LIVE)]);
        system::gtk_child("pages::input::tests::child_no_list", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_missing_list_of_layouts_is_told"]
    fn child_no_list() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        ctx.store.update(|settings| {
            settings.input.kb_layout = "de".into();
            settings.input.kb_variant = "nodeadkeys".into();
        });
        let input = ctx.store.get().input.clone();
        let group = Keyboard::build(&ctx, &input, || Err("no such file".into()));
        let _window = testing::open(&group);
        assert!(wait(|| testing::toast(&toasts).is_some()));
        assert_eq!(
            testing::take_toast(&toasts).as_deref(),
            Some("Could not read keyboard layouts: no such file")
        );
        for (title, shown) in [("Layout", "de"), ("Variant", "nodeadkeys")] {
            let combo = row::<adw::ComboRow>(&group, title);
            assert_eq!(testing::picked(&combo), shown);
            assert!(!combo.is_sensitive());
        }
        let options = row::<adw::EntryRow>(&group, "Options (caps:escape,compose:ralt)");
        let entry = options.delegate().and_downcast::<gtk::Text>().unwrap();
        entry.grab_focus();
        options.set_text("caps:escape");
        sets_option("input.kb_options = \"caps:escape\"", || {
            entry.emit_activate()
        });
        assert_eq!(ctx.store.get().input.kb_variant, "nodeadkeys");
        assert_eq!(testing::toast(&toasts), None);
    }
}
