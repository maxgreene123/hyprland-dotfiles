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
    page.add(&Keyboard::build(ctx, &input));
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
    fn build(ctx: &Rc<Ctx>, i: &Input) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Keyboard").build();
        let layout_row = adw::ComboRow::builder()
            .title("Layout")
            .model(&gtk::StringList::new(&[i.kb_layout.as_str()]))
            .enable_search(true)
            .sensitive(false)
            .build();
        ui::search_by_string(&layout_row);
        ui::pick_first_match(&layout_row);
        let variant_row = adw::ComboRow::builder()
            .title("Variant")
            .model(&gtk::StringList::new(&["Default"]))
            .enable_search(true)
            .sensitive(false)
            .build();
        ui::search_by_string(&variant_row);
        ui::pick_first_match(&variant_row);
        let options_row = adw::EntryRow::builder()
            .title("Options (comma-separated, e.g. caps:escape)")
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
            .title("Type here to test the layout and repeat")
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
        task::read(xkb::load, move |result| {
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
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        ui::set_combo_items(&self.layout_row, &refs);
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
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        ui::set_combo_items(&self.variant_row, &refs);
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
                "Unknown keyboard option: {what}. The valid ones are under \"! option\" in \
                 /usr/share/X11/xkb/rules/evdev.lst"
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
    use gtk::prelude::GtkWindowExt;

    use super::super::testing::{self, find, stub, wait};
    use super::*;
    use crate::system;

    /// Applied options are written back without spaces and empty parts;
    /// that must not count as a new text to apply. Wrong ones stay as they
    /// were typed, and the toast says where the valid ones are.
    #[test]
    fn options_are_tidied_or_left_to_be_corrected() {
        let dir = system::scratch_dir("input");
        std::fs::create_dir_all(dir.join("config")).unwrap();
        stub(&dir, "hyprctl", "echo ok");
        system::gtk_child("pages::input::tests::child_options", &dir);
    }

    #[test]
    #[ignore = "run in a child process by options_are_tidied_or_left_to_be_corrected"]
    fn child_options() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let group = Keyboard::build(&ctx, &Input::default());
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
        std::fs::create_dir_all(dir.join("config")).unwrap();
        stub(&dir, "hyprctl", "echo ok");
        system::gtk_child("pages::input::tests::child_layout", &dir);
    }

    #[test]
    #[ignore = "run in a child process by enter_picks_the_layout_with_the_focus"]
    fn child_layout() {
        let ctx = testing::ctx();
        let group = Keyboard::build(&ctx, &Input::default());
        let window = adw::Window::builder().content(&group).build(); // never shown
        let layout: adw::ComboRow = testing::row(&group, "Layout");
        assert!(wait(|| layout.is_sensitive()));
        let search = find::<gtk::SearchEntry>(&layout).remove(0);
        let popover = find::<gtk::Popover>(&layout).remove(0);
        let list = find::<gtk::ListView>(&popover).remove(0);
        for (typed, picked) in [("german", "de"), ("span", "es"), ("english (u", "gb")] {
            search.grab_focus();
            search.set_text(typed);
            search.emit_by_name::<()>("search-changed", &[]);
            let focus = || GtkWindowExt::focus(&window).unwrap();
            assert!(focus().is_ancestor(&search), "{typed:?}");
            assert!(list.child_focus(gtk::DirectionType::Down));
            assert!(focus().activate());
            assert_eq!(ctx.store.get().input.kb_layout, picked, "{typed:?}");
            let shown = layout.selected_item().and_downcast::<gtk::StringObject>();
            let shown = shown.unwrap().string();
            assert!(shown.ends_with(&format!("({picked})")), "{shown}");
        }
    }
}
