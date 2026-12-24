//! Appearance: glass and window decoration (Hyprland, applied live through
//! generated.lua), the shell's accent colour (Quickshell reads settings.json)
//! and the toolkit look (gsettings `org.gnome.desktop.interface`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Once;
use std::time::Duration;

use adw::prelude::*;
use gtk::{glib, pango};

use super::{Ctx, Page};
use crate::hypr::{self, validate};
use crate::store::{Appearance, DEFAULT_ACCENT};
use crate::task::{self, Latest};
use crate::{gsettings, style, ui};

pub const PAGE: Page = Page {
    id: "appearance",
    title: "Appearance",
    icon: "preferences-desktop-appearance-symbolic",
    keywords: &[
        "frosted glass",
        "blur size",
        "blur passes",
        "noise",
        "vibrancy",
        "transparency",
        "transparent",
        "shell opacity",
        "themes",
        "style",
        "dark mode",
        "light mode",
        "gaps between windows",
        "gaps at screen edges",
        "active window border",
        "inactive window borders",
        "width",
        "rounding",
        "rounded corners",
        "radius",
        "cursor",
        "pointer",
        "size",
        "interface fonts",
        "text",
        "icons",
        "animations",
        "effects",
        "shadows",
        "accent",
        "custom colours",
        "colors",
        "color scheme",
        "highlight",
        "gtk",
        "reset",
        "defaults",
    ],
    build,
};

/// The groups on the page.
type Shown = Rc<RefCell<Vec<adw::PreferencesGroup>>>;

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let shown = Shown::default();
    fill(ctx, &page, &shown);
    ui::own(&page, shown);
    page.upcast()
}

/// (Re)creates the page content; reset calls it again to show defaults.
fn fill(ctx: &Rc<Ctx>, page: &adw::PreferencesPage, shown: &Shown) {
    let a = ctx.store.get().appearance.clone();
    let groups = vec![
        glass_group(ctx, &a),
        accent_group(ctx, &a),
        windows_group(ctx, &a),
        style_group(ctx, &a),
        reset_group(ctx, page, shown),
    ];
    for group in shown.take() {
        page.remove(&group);
    }
    for group in &groups {
        page.add(group);
    }
    shown.replace(groups);
}

/// Saves a Hyprland-side change and applies it (debounced).
fn set_hypr(ctx: &Rc<Ctx>, change: impl FnOnce(&mut Appearance)) {
    if ctx.store.update(|s| change(&mut s.appearance)) {
        ctx.apply_hyprland();
    }
}

fn hypr_slider(ctx: &Rc<Ctx>, set: fn(&mut Appearance, f64)) -> impl Fn(f64) + 'static {
    let ctx = ctx.clone();
    move |value| set_hypr(&ctx, |a| set(a, value))
}

fn hypr_switch(ctx: &Rc<Ctx>, set: fn(&mut Appearance, bool)) -> impl Fn(bool) + 'static {
    let ctx = ctx.clone();
    move |on| set_hypr(&ctx, |a| set(a, on))
}

fn glass_group(ctx: &Rc<Ctx>, a: &Appearance) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Glass")
        .description("Frosted blur behind the bar, panels and translucent apps")
        .build();
    let g = &a.glass;
    let enabled = ui::switch_row(
        "Frosted glass",
        None,
        g.enabled,
        hypr_switch(ctx, |a, on| a.glass.enabled = on),
    );
    group.add(&enabled);

    let rows = [
        ui::slider_row(
            "Blur size",
            None,
            (1.0, 20.0, 1.0),
            0,
            g.blur_size.into(),
            hypr_slider(ctx, |a, v| a.glass.blur_size = v.round() as u32),
        ),
        ui::slider_row(
            "Blur passes",
            Some("More passes blur more and cost more GPU"),
            (1.0, 8.0, 1.0),
            0,
            g.blur_passes.into(),
            hypr_slider(ctx, |a, v| a.glass.blur_passes = v.round() as u32),
        ),
        ui::slider_row(
            "Noise",
            Some("Grain that makes the blur look frosted"),
            (0.0, 0.3, 0.005),
            3,
            g.noise,
            hypr_slider(ctx, |a, v| a.glass.noise = v),
        ),
        ui::slider_row(
            "Vibrancy",
            Some("Colour saturation of the blurred background"),
            (0.0, 1.0, 0.01),
            2,
            g.vibrancy,
            hypr_slider(ctx, |a, v| a.glass.vibrancy = v),
        ),
        {
            // Read by Quickshell; nothing to send to Hyprland.
            let ctx = ctx.clone();
            ui::slider_row(
                "Shell opacity",
                Some("Background of the bar and panels"),
                (0.2, 1.0, 0.01),
                2,
                g.shell_opacity,
                move |v| {
                    ctx.store.update(|s| s.appearance.glass.shell_opacity = v);
                },
            )
        },
    ];
    for row in &rows {
        enabled
            .bind_property("active", row, "sensitive")
            .sync_create()
            .build();
        group.add(row);
    }
    group
}

/// Accent presets: name, colour, GSettings `accent-color`. The first is the
/// shell's own; the rest are libadwaita's `AdwAccentColor`s (see the tests).
const ACCENTS: [(&str, &str, Option<&str>); 10] = [
    ("Default", DEFAULT_ACCENT, None),
    ("Blue", "#3584e4", Some("blue")),
    ("Teal", "#2190a4", Some("teal")),
    ("Green", "#3a944a", Some("green")),
    ("Yellow", "#c88800", Some("yellow")),
    ("Orange", "#ed5b00", Some("orange")),
    ("Red", "#e62d42", Some("red")),
    ("Pink", "#d56199", Some("pink")),
    ("Purple", "#9141ac", Some("purple")),
    ("Slate", "#6f8396", Some("slate")),
];

/// Quickshell's `Theme.solid` and `Theme.text`.
const DARK_TEXT: &str = "#181818";
const LIGHT_TEXT: &str = "#f8f8f8";

/// WCAG 2 relative luminance of `#rrggbb`.
fn luminance(hex: &str) -> f64 {
    let rgba = ui::hex_to_rgba(hex);
    let linear = |v: f32| {
        let v = f64::from(v);
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgba.red()) + 0.7152 * linear(rgba.green()) + 0.0722 * linear(rgba.blue())
}

/// WCAG 2 contrast ratio, 1 - 21.
fn contrast(a: &str, b: &str) -> f64 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

/// Text on `hex`: dark or light, whichever contrasts more. Same rule as
/// Quickshell's `Theme.accentText`.
fn text_on(hex: &str) -> &'static str {
    if contrast(hex, DARK_TEXT) >= contrast(hex, LIGHT_TEXT) {
        DARK_TEXT
    } else {
        LIGHT_TEXT
    }
}

/// The GSettings accent of a GNOME preset; `None` for the default and
/// custom colours.
fn gnome_accent(hex: &str) -> Option<&'static str> {
    ACCENTS
        .iter()
        .find(|(_, preset, _)| *preset == hex)
        .and_then(|(_, _, gnome)| *gnome)
}

/// Swatch colours, from `ACCENTS`; layout is in style.css.
fn install_swatch_css() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let css: String = ACCENTS
            .iter()
            .enumerate()
            .map(|(i, (_, hex, _))| {
                format!(
                    ".accent-swatch.accent-{i} {{ background-color: {hex}; }}\n\
                     .accent-swatch.accent-{i} image {{ color: {}; }}\n",
                    text_on(hex)
                )
            })
            .collect();
        style::add(&css);
    });
}

fn accent_group(ctx: &Rc<Ctx>, a: &Appearance) -> adw::PreferencesGroup {
    install_swatch_css();
    let group = adw::PreferencesGroup::builder()
        .title("Accent colour")
        .description(
            "On toggles, active buttons and highlights in the Control Center, dashboard and \
             panels. Presets after Default are GNOME's and also set the GTK accent colour.",
        )
        .build();

    let swatches = adw::WrapBox::builder()
        .child_spacing(12)
        .line_spacing(12)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let buttons: Vec<gtk::ToggleButton> = ACCENTS
        .iter()
        .enumerate()
        .map(|(i, (name, _, _))| {
            let button = gtk::ToggleButton::builder()
                .child(&gtk::Image::from_icon_name("object-select-symbolic"))
                .tooltip_text(*name)
                .valign(gtk::Align::Center)
                .build();
            button.add_css_class("accent-swatch");
            button.add_css_class(&format!("accent-{i}"));
            button.update_property(&[gtk::accessible::Property::Label(&format!(
                "{name} accent colour"
            ))]);
            swatches.append(&button);
            button
        })
        .collect();
    for button in &buttons[1..] {
        button.set_group(Some(&buttons[0]));
    }
    group.add(
        &adw::PreferencesRow::builder()
            .child(&swatches)
            .activatable(false)
            .focusable(false)
            .build(),
    );

    let dialog = gtk::ColorDialog::builder()
        .title("Accent colour")
        .with_alpha(false)
        .modal(true)
        .build();
    let custom = gtk::ColorDialogButton::builder()
        .dialog(&dialog)
        .rgba(&ui::hex_to_rgba(&a.accent_color))
        .valign(gtk::Align::Center)
        .build();
    custom.update_property(&[gtk::accessible::Property::Label("Custom accent colour")]);
    ui::keep_focus(&custom);
    let custom_check = gtk::Image::from_icon_name("object-select-symbolic");
    let custom_row = adw::ActionRow::builder()
        .title("Custom…")
        .subtitle("Any colour; GTK apps keep theirs")
        .activatable_widget(&custom)
        .build();
    custom_row.add_suffix(&custom_check);
    custom_row.add_suffix(&custom);
    group.add(&custom_row);

    // Marks `hex` as chosen: its swatch, or the custom row. The custom
    // button always holds the current colour, so its dialog starts there and
    // picking the previous custom colour after a preset still changes it.
    // Weak references: the handlers below hold this.
    let show = {
        let buttons: Vec<_> = buttons.iter().map(ObjectExt::downgrade).collect();
        let custom = custom.downgrade();
        let custom_check = custom_check.downgrade();
        move |hex: &str| {
            let preset = ACCENTS.iter().position(|(_, preset, _)| *preset == hex);
            for (i, button) in buttons.iter().enumerate() {
                if let Some(button) = button.upgrade() {
                    button.set_active(preset == Some(i));
                }
            }
            if let Some(check) = custom_check.upgrade() {
                check.set_visible(preset.is_none());
            }
            if let Some(custom) = custom.upgrade()
                && ui::rgba_to_hex(&custom.rgba()) != hex
            {
                custom.set_rgba(&ui::hex_to_rgba(hex));
            }
        }
    };
    show(&a.accent_color);

    // Saves a pick. Widgets set by `show` call this again with the same
    // colour, which changes nothing and stops there.
    let pick = {
        let ctx = ctx.clone();
        Rc::new(move |hex: String| {
            if !ctx.store.update(|s| s.appearance.accent_color = hex) {
                return;
            }
            let hex = ctx.store.get().appearance.accent_color.clone();
            // Only where the key exists (gsettings-desktop-schemas 47+).
            if let Some(name) = gnome_accent(&hex)
                && gsettings::get_string("accent-color").is_some()
            {
                check(&ctx, gsettings::set_string("accent-color", name));
            }
            show(&hex);
        })
    };
    for (button, (_, hex, _)) in buttons.iter().zip(ACCENTS) {
        let pick = pick.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                pick(hex.to_owned());
            }
        });
    }
    custom.connect_rgba_notify(move |button| pick(ui::rgba_to_hex(&button.rgba())));
    group
}

fn windows_group(ctx: &Rc<Ctx>, a: &Appearance) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title("Windows").build();
    group.add(&ui::slider_row(
        "Gaps between windows",
        None,
        (0.0, 40.0, 1.0),
        0,
        a.gaps_in.into(),
        hypr_slider(ctx, |a, v| a.gaps_in = v.round() as u32),
    ));
    group.add(&ui::slider_row(
        "Gaps at screen edges",
        None,
        (0.0, 80.0, 1.0),
        0,
        a.gaps_out.into(),
        hypr_slider(ctx, |a, v| a.gaps_out = v.round() as u32),
    ));
    group.add(&ui::slider_row(
        "Border width",
        None,
        (0.0, 10.0, 1.0),
        0,
        a.border_size.into(),
        hypr_slider(ctx, |a, v| a.border_size = v.round() as u32),
    ));
    group.add(&ui::slider_row(
        "Corner rounding",
        None,
        (0.0, 30.0, 1.0),
        0,
        a.rounding.into(),
        hypr_slider(ctx, |a, v| a.rounding = v.round() as u32),
    ));

    // Active border: the ends of a gradient at the stored angle. Colours
    // between them (from an edited settings.json) stay.
    let colors = &a.active_border.colors;
    let first = colors.first().cloned().unwrap_or_default();
    let last = colors.last().cloned().unwrap_or_default();
    let set_stop = |end: bool| {
        let ctx = ctx.clone();
        move |color: String| {
            set_hypr(&ctx, |a| {
                let colors = &mut a.active_border.colors;
                if colors.len() < 2 {
                    let fill = colors.first().cloned().unwrap_or_else(|| color.clone());
                    colors.resize(2, fill);
                }
                let index = if end { colors.len() - 1 } else { 0 };
                colors[index] = color;
            })
        }
    };
    let pair = gtk::Box::builder().spacing(6).build();
    pair.add_css_class("color-pair");
    pair.append(&ui::color_button(
        "Active border start colour",
        &first,
        set_stop(false),
    ));
    pair.append(&ui::color_button(
        "Active border end colour",
        &last,
        set_stop(true),
    ));
    let active = adw::ActionRow::builder()
        .title("Active border")
        .subtitle("Gradient start and end")
        .build();
    active.add_suffix(&pair);
    group.add(&active);

    let inactive = adw::ActionRow::builder().title("Inactive border").build();
    let c = ctx.clone();
    inactive.add_suffix(&ui::color_button(
        "Inactive border colour",
        &a.inactive_border,
        move |color| set_hypr(&c, |a| a.inactive_border = color),
    ));
    group.add(&inactive);

    group.add(&ui::switch_row(
        "Animations",
        None,
        a.animations,
        hypr_switch(ctx, |a, on| a.animations = on),
    ));
    group.add(&ui::switch_row(
        "Shadows",
        None,
        a.shadows,
        hypr_switch(ctx, |a, on| a.shadows = on),
    ));
    group
}

const SCHEMES: [(&str, &str); 3] = [
    ("default", "Default"),
    ("prefer-dark", "Dark"),
    ("prefer-light", "Light"),
];

/// The row of `SCHEMES` for a GSettings `color-scheme`.
fn scheme_index(scheme: &str) -> usize {
    SCHEMES
        .iter()
        .position(|(id, _)| *id == scheme)
        .unwrap_or(1)
}

/// The keys behind the Style rows.
const STYLE_KEYS: [&str; 6] = [
    "color-scheme",
    "gtk-theme",
    "icon-theme",
    "cursor-theme",
    "cursor-size",
    "font-name",
];

/// Current toolkit value: gsettings when available (it is what apps use),
/// otherwise the stored one.
fn current_string(key: &str, stored: &str) -> String {
    gsettings::get_string(key)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| stored.to_owned())
}

/// Shows the error of `result`, if any.
fn check(ctx: &Rc<Ctx>, result: Result<(), String>) {
    if let Err(err) = result {
        ctx.error(&err);
    }
}

thread_local! {
    /// `hyprctl setcursor` runs one at a time, so the newest value lands
    /// last however fast the size or theme changes.
    static CURSOR: Latest = Latest::new(Duration::from_millis(50));
}

/// Sets the stored cursor theme and size in Hyprland, off the main thread.
fn apply_cursor(ctx: &Rc<Ctx>) {
    let (theme, size) = {
        let a = &ctx.store.get().appearance;
        (a.cursor_theme.clone(), a.cursor_size)
    };
    let ctx = Rc::downgrade(ctx);
    CURSOR.with(|cursor| {
        cursor.run(
            move || hypr::set_cursor(&theme, size),
            move |err| {
                if let Some(ctx) = ctx.upgrade() {
                    ctx.error(&err);
                }
            },
        );
    });
}

/// The cursor size apps use, as `current_string`.
fn current_cursor_size(stored: u32) -> u32 {
    gsettings::get_int("cursor-size")
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(stored)
}

/// Saves and applies a new cursor theme or size, together with the other
/// one of the two as shown: another tool may have changed that one since
/// it was stored, and Hyprland takes both at once.
fn set_cursor(ctx: &Rc<Ctx>, change: impl FnOnce(&mut Appearance)) {
    let changed = ctx.store.update(|s| {
        let a = &mut s.appearance;
        let theme = current_string("cursor-theme", &a.cursor_theme);
        if validate::theme_name(&theme) {
            a.cursor_theme = theme;
        }
        a.cursor_size = current_cursor_size(a.cursor_size);
        change(a);
    });
    if changed {
        ctx.apply_hyprland(); // generated.lua sets the cursor at login
    }
}

fn style_group(ctx: &Rc<Ctx>, a: &Appearance) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Style")
        .description("Colours, themes and fonts for apps")
        .build();
    // Set while a row shows what another program changed: its handler must
    // not write that back.
    let updating = Rc::new(Cell::new(false));

    let selected = scheme_index(&current_string("color-scheme", &a.color_scheme));
    let labels: Vec<&str> = SCHEMES.iter().map(|(_, label)| *label).collect();
    let (c, u) = (ctx.clone(), updating.clone());
    let scheme = ui::combo_row("Style", &labels, selected, move |index| {
        if u.get() {
            return;
        }
        let id = SCHEMES[index].0;
        c.store.update(|s| s.appearance.color_scheme = id.into());
        check(&c, gsettings::set_string("color-scheme", id));
    });
    group.add(&scheme);

    let c = ctx.clone();
    let gtk_theme = theme_row(
        ctx,
        &updating,
        "GTK theme",
        current_string("gtk-theme", &a.gtk_theme),
        themes::gtk,
        move |name| {
            c.store.update(|s| s.appearance.gtk_theme = name.clone());
            check(&c, gsettings::set_string("gtk-theme", &name));
        },
    );
    group.add(&gtk_theme);

    let c = ctx.clone();
    let icon_theme = theme_row(
        ctx,
        &updating,
        "Icon theme",
        current_string("icon-theme", &a.icon_theme),
        themes::icons,
        move |name| {
            c.store.update(|s| s.appearance.icon_theme = name.clone());
            check(&c, gsettings::set_string("icon-theme", &name));
        },
    );
    group.add(&icon_theme);

    let c = ctx.clone();
    let cursor_theme = theme_row(
        ctx,
        &updating,
        "Cursor theme",
        current_string("cursor-theme", &a.cursor_theme),
        themes::cursors,
        move |name| {
            set_cursor(&c, |a| a.cursor_theme = name.clone());
            check(&c, gsettings::set_string("cursor-theme", &name));
            apply_cursor(&c);
        },
    );
    group.add(&cursor_theme);

    let cursor_size = adw::SpinRow::with_range(16.0, 128.0, 8.0);
    cursor_size.set_title("Cursor size");
    // Text that is no size leaves the size, instead of setting the smallest.
    cursor_size.set_update_policy(gtk::SpinButtonUpdatePolicy::IfValid);
    cursor_size.set_value(current_cursor_size(a.cursor_size).into());
    let (c, u) = (ctx.clone(), updating.clone());
    cursor_size.connect_value_notify(move |row| {
        if u.get() {
            return;
        }
        let size = row.value().round() as u32;
        set_cursor(&c, |a| a.cursor_size = size);
        check(&c, gsettings::set_int("cursor-size", size as i32));
        apply_cursor(&c);
    });
    group.add(&cursor_size);

    let font = current_string("font-name", &a.font);
    let dialog = gtk::FontDialog::builder()
        .title("Interface font")
        .modal(true)
        .build();
    let font_button = gtk::FontDialogButton::builder()
        .dialog(&dialog)
        .font_desc(&pango::FontDescription::from_string(&font))
        .level(gtk::FontLevel::Font)
        .valign(gtk::Align::Center)
        .build();
    font_button.update_property(&[gtk::accessible::Property::Label("Interface font")]);
    ui::keep_focus(&font_button);
    let (c, u) = (ctx.clone(), updating.clone());
    font_button.connect_font_desc_notify(move |button| {
        let Some(desc) = button.font_desc().filter(|_| !u.get()) else {
            return;
        };
        let name = desc.to_string();
        if validate::font(&name) {
            c.store.update(|s| s.appearance.font = name.clone());
            check(&c, gsettings::set_string("font-name", &name));
        }
    });
    let font_row = adw::ActionRow::builder().title("Interface font").build();
    font_row.add_suffix(&font_button);
    group.add(&font_row);

    let show = {
        let ctx = ctx.clone();
        // Weak: the group keeps this closure.
        let [scheme, gtk_theme, icon_theme, cursor_theme] =
            [scheme, gtk_theme, icon_theme, cursor_theme].map(|row| row.downgrade());
        let (cursor_size, font_button) = (cursor_size.downgrade(), font_button.downgrade());
        move |key: &str| {
            let a = ctx.store.get().appearance.clone();
            let show_theme = |row: &glib::WeakRef<adw::ComboRow>, stored: &str| {
                if let Some(row) = row.upgrade() {
                    show_theme(&row, &current_string(key, stored));
                }
            };
            updating.set(true);
            match key {
                "color-scheme" => {
                    if let Some(row) = scheme.upgrade() {
                        let index = scheme_index(&current_string(key, &a.color_scheme));
                        row.set_selected(index as u32);
                    }
                }
                "gtk-theme" => show_theme(&gtk_theme, &a.gtk_theme),
                "icon-theme" => show_theme(&icon_theme, &a.icon_theme),
                "cursor-theme" => show_theme(&cursor_theme, &a.cursor_theme),
                "cursor-size" => {
                    if let Some(row) = cursor_size.upgrade() {
                        row.set_value(current_cursor_size(a.cursor_size).into());
                    }
                }
                "font-name" => {
                    if let Some(button) = font_button.upgrade() {
                        let font = current_string(key, &a.font);
                        button.set_font_desc(&pango::FontDescription::from_string(&font));
                    }
                }
                _ => {}
            }
            updating.set(false);
        }
    };
    if let Some(watch) = gsettings::watch(&STYLE_KEYS, show) {
        ui::own(&group, watch);
    }
    group
}

/// Selects a theme, which is added if it is not in the list.
fn show_theme(row: &adw::ComboRow, name: &str) {
    let Some(names) = row.model().and_downcast::<gtk::StringList>() else {
        return;
    };
    let index = (0..names.n_items()).find(|i| names.string(*i).is_some_and(|n| n == name));
    if index.is_none() {
        names.splice(0, 0, &[name]);
    }
    row.set_selected(index.unwrap_or(0));
}

/// A combo row listing installed themes. The list is read off the main
/// thread; until then only the current value is shown.
fn theme_row(
    ctx: &Rc<Ctx>,
    updating: &Rc<Cell<bool>>,
    title: &str,
    current: String,
    list: fn() -> Vec<String>,
    on_pick: impl Fn(String) + 'static,
) -> adw::ComboRow {
    let model = gtk::StringList::new(&[current.as_str()]);
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&model)
        .sensitive(false)
        .build();
    ui::search_by_string(&row);
    ui::show_whole_items(&row); // themes of a family differ at the end
    let weak = row.downgrade();
    let (ctx, updating) = (ctx.clone(), updating.clone());
    task::read(
        move || Ok(list()),
        move |names: Result<Vec<String>, String>| {
            let Some(row) = weak.upgrade() else { return };
            // Not `current`: it can have changed since.
            let shown = row.selected_item().and_downcast::<gtk::StringObject>();
            let current = shown.map_or(current, |item| item.string().to_string());
            let mut names = names.unwrap_or_default();
            if !names.contains(&current) {
                names.insert(0, current.clone());
            }
            ui::set_combo_items(&row, &names);
            let index = names.iter().position(|n| *n == current).unwrap_or(0);
            row.set_selected(index as u32);
            row.set_sensitive(true);
            row.connect_selected_item_notify(move |row| {
                if updating.get() {
                    return;
                }
                let Some(item) = row.selected_item().and_downcast::<gtk::StringObject>() else {
                    return;
                };
                let name = item.string().to_string();
                if validate::theme_name(&name) {
                    on_pick(name);
                } else {
                    ctx.error(&format!("Theme name {name:?} is not supported"));
                }
            });
        },
    );
    row
}

fn reset_group(ctx: &Rc<Ctx>, page: &adw::PreferencesPage, shown: &Shown) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    let button = adw::ButtonRow::builder().title("Reset to Defaults").build();
    button.add_css_class("destructive-action");
    let ctx = ctx.clone();
    // Weak: both hold the button.
    let (page, shown) = (page.downgrade(), Rc::downgrade(shown));
    button.connect_activated(move |button| {
        let ctx = ctx.clone();
        let (page, shown) = (page.clone(), shown.clone());
        ui::confirm(
            button,
            "Reset appearance?",
            "Glass, accent colour, gaps, borders, themes, cursor and font go back to the defaults. \
             The GTK accent colour stays.",
            "Reset",
            move || {
                if let (Some(page), Some(shown)) = (page.upgrade(), shown.upgrade()) {
                    reset(&ctx, &page, &shown);
                }
            },
        );
    });
    group.add(&button);
    group
}

fn reset(ctx: &Rc<Ctx>, page: &adw::PreferencesPage, shown: &Shown) {
    let defaults = Appearance::default();
    ctx.store.update(|s| s.appearance = defaults.clone());
    ctx.apply_hyprland();
    for (key, value) in [
        ("color-scheme", &defaults.color_scheme),
        ("gtk-theme", &defaults.gtk_theme),
        ("icon-theme", &defaults.icon_theme),
        ("cursor-theme", &defaults.cursor_theme),
        ("font-name", &defaults.font),
    ] {
        check(ctx, gsettings::set_string(key, value));
    }
    check(
        ctx,
        gsettings::set_int("cursor-size", defaults.cursor_size as i32),
    );
    apply_cursor(ctx);
    ui::keep_place(page, || fill(ctx, page, shown));
    ctx.toast("Appearance reset to defaults");
}

/// Installed themes, read from the usual folders. Blocking.
mod themes {
    use std::path::PathBuf;

    use crate::hypr::validate;
    use crate::system;

    /// `(name, path)` of every folder inside `bases`.
    fn folders(bases: &[PathBuf]) -> Vec<(String, PathBuf)> {
        bases
            .iter()
            .filter_map(|base| std::fs::read_dir(base).ok())
            .flatten()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
            .collect()
    }

    /// Valid names, case-insensitively sorted, without duplicates (the
    /// tie-break keeps equal names next to each other for `dedup`).
    fn finish(mut names: Vec<String>) -> Vec<String> {
        names.retain(|n| validate::theme_name(n));
        names.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then(a.cmp(b)));
        names.dedup();
        names
    }

    fn bases(legacy: &str, sub: &str) -> Vec<PathBuf> {
        let mut bases = vec![system::home_dir().join(legacy)];
        bases.extend(system::data_dirs().into_iter().map(|d| d.join(sub)));
        bases
    }

    pub fn gtk() -> Vec<String> {
        let mut names = vec!["Adwaita".to_owned(), "Adwaita-dark".to_owned()];
        for (name, path) in folders(&bases(".themes", "themes")) {
            // Some have key bindings only.
            let styles = ["gtk-4.0/gtk.css", "gtk-3.0/gtk.css"];
            if styles.iter().any(|css| path.join(css).is_file()) {
                names.push(name);
            }
        }
        finish(names)
    }

    pub fn icons() -> Vec<String> {
        let mut names = Vec::new();
        for (name, path) in folders(&bases(".icons", "icons")) {
            if matches!(name.as_str(), "default" | "hicolor" | "locolor") {
                continue;
            }
            let Ok(index) = std::fs::read_to_string(path.join("index.theme")) else {
                continue;
            };
            let has_icons = index
                .lines()
                .any(|l| l.trim_start().starts_with("Directories="));
            let hidden = index
                .lines()
                .any(|l| l.trim().eq_ignore_ascii_case("Hidden=true"));
            if has_icons && !hidden {
                names.push(name);
            }
        }
        finish(names)
    }

    pub fn cursors() -> Vec<String> {
        let mut names = Vec::new();
        for (name, path) in folders(&bases(".icons", "icons")) {
            if name != "default"
                && (path.join("cursors").is_dir() || path.join("manifest.hl").is_file())
            {
                names.push(name);
            }
        }
        finish(names)
    }
}

#[cfg(test)]
mod tests {
    use gtk::gdk;
    use gtk::prelude::GtkWindowExt;

    use super::super::screen::{self, Screen, Shown, calls};
    use super::super::testing::{self, find, settle, stub, wait};
    use super::*;
    use crate::system;

    /// A theme of each kind, called `name`.
    fn theme(home: &std::path::Path, name: &str) {
        for (file, text) in [
            ("themes/NAME/gtk-4.0/gtk.css", ""),
            (
                "icons/NAME/index.theme",
                "[Icon Theme]\nDirectories=16x16\n",
            ),
            ("icons/NAME/cursors/default", ""),
        ] {
            let file = home.join("data").join(file.replace("NAME", name));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    /// A child of its own with the page on a private screen.
    fn child(name: &str) {
        let dir = system::scratch_dir(&format!("look-{name}"));
        screen::commands(&dir);
        for name in ["Made-up", "Another"] {
            theme(&dir, name);
        }
        system::gtk_child(&format!("pages::appearance::tests::child_{name}"), &dir);
    }

    fn scale(shown: &Shown, title: &str) -> gtk::Scale {
        let row: adw::ActionRow = testing::row(&shown.page, title);
        find::<gtk::Scale>(&row).remove(0)
    }

    fn generated() -> String {
        std::fs::read_to_string(system::hypr_dir().join("generated.lua")).unwrap_or_default()
    }

    /// Every slider and switch of Glass and Windows, by keyboard and by mouse:
    /// the settings, generated.lua and Hyprland get the value on the page.
    #[test]
    fn sliders_and_switches_set_what_they_show() {
        child("sliders");
    }

    #[test]
    #[ignore = "run in a child process by sliders_and_switches_set_what_they_show"]
    fn child_sliders() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("appearance", 800);
        let settings = || serde_json::to_value(&shown.ctx.store.get().appearance).unwrap();
        for (title, key, value, text, lua) in [
            ("Blur size", "/glass/blur_size", 9.0, "9", "size = 9"),
            ("Blur passes", "/glass/blur_passes", 4.0, "4", "passes = 4"),
            ("Noise", "/glass/noise", 0.045, "0.045", "noise = 0.045"),
            (
                "Vibrancy",
                "/glass/vibrancy",
                0.21,
                "0.21",
                "vibrancy = 0.21",
            ),
            ("Shell opacity", "/glass/shell_opacity", 0.46, "0.46", ""),
            ("Gaps between windows", "/gaps_in", 6.0, "6", "gaps_in = 6"),
            (
                "Gaps at screen edges",
                "/gaps_out",
                21.0,
                "21",
                "gaps_out = 21",
            ),
            ("Border width", "/border_size", 3.0, "3", "border_size = 3"),
            ("Corner rounding", "/rounding", 2.0, "2", "rounding = 2"),
        ] {
            let scale = scale(&shown, title);
            screen.scroll_to(scale.upcast_ref());
            scale.grab_focus();
            screen.key(gdk::Key::Right);
            let saved = settings().pointer(key).and_then(serde_json::Value::as_f64);
            assert!(
                saved.is_some_and(|saved| (saved - value).abs() < 1e-9),
                "{title}: {saved:?}"
            );
            let label = scale.prev_sibling().and_downcast::<gtk::Label>().unwrap();
            assert_eq!(label.label(), text, "{title}");
            assert!(
                wait(|| generated().contains(lua)),
                "{title}: {}",
                generated()
            );
            assert_eq!(shown.focused(), title);
        }
        // To the end: the page offers less than the settings take.
        screen.key(gdk::Key::End);
        assert_eq!(settings()["rounding"], 30);

        for (title, key, on, lua) in [
            (
                "Animations",
                "/animations",
                true,
                "animations = { enabled = true",
            ),
            ("Shadows", "/shadows", true, "shadow = { enabled = true"),
            (
                "Frosted glass",
                "/glass/enabled",
                false,
                "blur = { enabled = false",
            ),
        ] {
            let row: adw::SwitchRow = testing::row(&shown.page, title);
            assert_eq!(row.is_active(), !on);
            screen.click(&row);
            assert_eq!(row.is_active(), on, "{title}");
            assert_eq!(settings().pointer(key), Some(&on.into()));
            let one_line = || generated().split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                wait(|| one_line().contains(lua)),
                "{title}: {}",
                generated()
            );
        }
        // Without glass its sliders have no effect, and cannot be moved.
        for title in [
            "Blur size",
            "Blur passes",
            "Noise",
            "Vibrancy",
            "Shell opacity",
        ] {
            assert!(!scale(&shown, title).is_sensitive(), "{title}");
        }
        // Five fast clicks: on, and Hyprland hears that last.
        let glass: adw::SwitchRow = testing::row(&shown.page, "Frosted glass");
        screen.click_fast(&find::<gtk::Switch>(&glass)[0]);
        assert!(glass.is_active() && scale(&shown, "Noise").is_sensitive());
        settle(Duration::from_millis(400));
        let sent = calls("").concat();
        let last = sent.rsplit("blur = {").next().unwrap();
        assert!(last.trim_start().starts_with("enabled = true"), "{last}");
        assert_eq!(shown.toast(), None);
    }

    /// The accent swatches, and the colour choosers with their buttons.
    #[test]
    fn colours_are_picked_from_swatches_and_choosers() {
        child("colours");
    }

    #[test]
    #[ignore = "run in a child process by colours_are_picked_from_swatches_and_choosers"]
    fn child_colours() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("appearance", 800);
        let accent = || shown.ctx.store.get().appearance.accent_color.clone();
        let gnome = || gsettings::get_string("accent-color").unwrap();
        let buttons = find::<gtk::ToggleButton>(&shown.page).into_iter();
        let swatches: Vec<_> = buttons
            .filter(|b| b.has_css_class("accent-swatch"))
            .collect();
        let custom: adw::ActionRow = testing::row(&shown.page, "Custom…");
        let check = find::<gtk::Image>(&custom).into_iter();
        let mut check = check.filter(|i| i.icon_name().is_some_and(|n| n.contains("select")));
        let check = check.next().unwrap();
        let chosen = || {
            let on = swatches.iter().filter(|swatch| swatch.is_active());
            let names = on.map(|swatch| swatch.tooltip_text().unwrap().to_string());
            let custom = check.is_visible().then(|| "Custom".to_owned());
            names.chain(custom).collect::<Vec<_>>().join(", ")
        };
        assert_eq!((swatches.len(), chosen().as_str()), (10, "Default"));
        // Back to the first at the end: that leaves GTK's accent.
        for (swatch, (name, hex, gtk)) in swatches.iter().zip(ACCENTS).rev() {
            screen.click(swatch);
            assert_eq!((accent().as_str(), chosen().as_str()), (hex, name));
            assert_eq!(gnome(), gtk.unwrap_or("blue"));
            // Again: it stays on.
            screen.click(swatch);
            assert_eq!(chosen(), name);
        }

        // Every button that opens the chooser: Cancel leaves the colour, and
        // Select takes the one that was clicked.
        let pick = |row: &str, index: usize, response: &str| {
            let row: adw::ActionRow = testing::row(&shown.page, row);
            let button = find::<gtk::ColorDialogButton>(&row).remove(index);
            screen.scroll_to(row.upcast_ref());
            button.child_focus(gtk::DirectionType::TabForward);
            screen.key(gdk::Key::Return);
            let chooser = shown.chooser();
            let all = find::<gtk::Widget>(&chooser).into_iter();
            let mut colours = all.filter(|w| w.type_().name() == "GtkColorSwatch" && w.is_mapped());
            screen.click(&colours.nth(7).unwrap());
            let buttons = find::<gtk::Button>(&chooser).into_iter();
            let mut buttons = buttons.filter(|b| b.label().is_some_and(|l| l == response));
            screen.click(&buttons.next().expect(response));
            assert!(wait(|| !chooser.is_mapped()));
            button.rgba()
        };
        let border = || {
            let a = shown.ctx.store.get().appearance.clone();
            [a.active_border.colors, vec![a.inactive_border]].concat()
        };
        let before = (accent(), border());
        for (row, index) in [
            ("Custom…", 0),
            ("Active border", 0),
            ("Active border", 1),
            ("Inactive border", 0),
        ] {
            pick(row, index, "_Cancel");
            assert_eq!((accent(), border()), before, "{row}");
            assert_eq!(shown.focused(), row);
        }
        let colour = pick("Custom…", 0, "_Select");
        assert_eq!(accent(), ui::rgba_to_hex(&colour));
        assert_ne!(accent(), before.0);
        assert_eq!((chosen().as_str(), gnome().as_str()), ("Custom", "blue"));
        for (index, (row, button)) in [
            ("Active border", 0),
            ("Active border", 1),
            ("Inactive border", 0),
        ]
        .into_iter()
        .enumerate()
        {
            let colour = pick(row, button, "_Select");
            assert!(
                border()[index].contains(&ui::rgba_to_hex(&colour)[1..]),
                "{:?}",
                border()
            );
            assert_ne!(border()[index], before.1[index]);
        }
        assert!(wait(|| border()
            .iter()
            .all(|colour| generated().contains(colour))));
        // From a custom colour back to a preset.
        screen.click(&swatches[0]);
        assert_eq!(
            (accent().as_str(), chosen().as_str()),
            (DEFAULT_ACCENT, "Default")
        );
    }

    /// Themes, cursor size and font: typed, picked and stepped.
    #[test]
    fn themes_cursor_and_font_are_picked() {
        child("themes");
    }

    #[test]
    #[ignore = "run in a child process by themes_cursor_and_font_are_picked"]
    fn child_themes() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("appearance", 800);
        let look = || shown.ctx.store.get().appearance.clone();
        let gsetting = |key: &str| gsettings::get_string(key).unwrap();

        let style: adw::ComboRow = testing::row(&shown.page, "Style");
        for (key, label, scheme) in [
            (gdk::Key::Down, "Dark", "prefer-dark"),
            (gdk::Key::End, "Light", "prefer-light"),
            (gdk::Key::Home, "Default", "default"),
        ] {
            screen.open_list(&style);
            screen.key(key);
            screen.key(gdk::Key::Return);
            let item = style.selected_item().and_downcast::<gtk::StringObject>();
            assert_eq!(item.unwrap().string(), label);
            assert_eq!(look().color_scheme, scheme);
            assert_eq!(gsetting("color-scheme"), scheme);
            assert_eq!(shown.focused(), "Style");
        }

        for (title, key) in [
            ("GTK theme", "gtk-theme"),
            ("Icon theme", "icon-theme"),
            ("Cursor theme", "cursor-theme"),
        ] {
            let row: adw::ComboRow = testing::row(&shown.page, title);
            assert!(wait(|| row.is_sensitive()));
            for name in ["Made-up", "Another"] {
                screen.open_list(&row);
                screen.type_text(&name[1..4]); // the middle of the name
                screen.key(gdk::Key::Down);
                screen.key(gdk::Key::Return);
                assert_eq!(gsetting(key), name, "{title}");
                assert_eq!(shown.focused(), title);
            }
            // Given up with Escape: at once, and after a search without a match.
            for text in ["", "zzz"] {
                screen.open_list(&row);
                screen.type_text(text);
                screen.key(gdk::Key::Escape);
                let popover = find::<gtk::Popover>(&row).remove(0);
                assert!(!popover.is_mapped(), "{title} {text:?}");
                assert_eq!(shown.focused(), title);
            }
            assert_eq!(gsetting(key), "Another");
        }
        let a = look();
        assert_eq!([a.gtk_theme, a.icon_theme, a.cursor_theme], ["Another"; 3]);
        assert!(wait(|| calls("setcursor")
            .last()
            .is_some_and(|c| c == "hyprctl setcursor Another 24")));

        // The size by its buttons and typed; too much ends at the most.
        let size: adw::SpinRow = testing::row(&shown.page, "Cursor size");
        let buttons = find::<gtk::Button>(&size);
        for (button, value) in [(1, 32), (0, 24), (0, 16)] {
            screen.click(&buttons[button]);
            assert_eq!(look().cursor_size, value);
        }
        assert!(!buttons[0].is_sensitive());
        for (typed, value) in [("40", 40), ("999", 40), ("x", 40), ("", 40), ("128", 128)] {
            screen.click(&find::<gtk::Text>(&size)[0]);
            screen.key_with(gdk::ModifierType::CONTROL_MASK, gdk::Key::a);
            screen.type_text(typed);
            screen.key(gdk::Key::Return);
            assert_eq!(look().cursor_size, value, "{typed}");
            assert_eq!(gsettings::get_int("cursor-size"), Some(value as i32));
        }
        assert!(wait(|| calls("setcursor")
            .last()
            .is_some_and(|c| c == "hyprctl setcursor Another 128")));

        // The font.
        let row: adw::ActionRow = testing::row(&shown.page, "Interface font");
        let button = find::<gtk::FontDialogButton>(&row).remove(0);
        let before = look().font;
        for (response, changes) in [("_Cancel", false), ("_Select", true)] {
            screen.click(&button);
            let chooser = shown.chooser();
            let mut lists = find::<gtk::ListView>(&chooser).into_iter();
            let list = lists.find(|list| list.is_mapped()).unwrap();
            screen.click_at(&list, 0.3, 0.5);
            let buttons = find::<gtk::Button>(&chooser).into_iter();
            let mut buttons = buttons.filter(|b| b.label().is_some_and(|l| l == response));
            screen.click(&buttons.next().expect(response));
            assert!(wait(|| !chooser.is_mapped()));
            assert_eq!(look().font != before, changes, "{response}");
        }
        assert_eq!(gsetting("font-name"), look().font);
        assert_eq!(button.font_desc().unwrap().to_string(), look().font);
        assert_eq!(shown.toast(), None);
    }

    /// 60 characters.
    const LONG: &str = "A theme with a name of sixty characters that goes on and on1";

    /// The page at 360 px with the longest names, with a Hyprland that takes
    /// nothing, and "Reset to Defaults" refused and confirmed.
    #[test]
    fn a_narrow_page_reports_errors_and_resets() {
        let dir = system::scratch_dir("look-narrow");
        screen::commands(&dir);
        stub(&dir, "hyprctl", "echo 'no Hyprland here' >&2; exit 1");
        for name in [LONG, "🎨 Farben", "ערכת נושא"] {
            theme(&dir, name);
        }
        let settings = serde_json::json!({ "appearance": { "rounding": 9 } });
        let config = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join("settings.json"), settings.to_string()).unwrap();
        system::gtk_child("pages::appearance::tests::child_narrow", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_narrow_page_reports_errors_and_resets"]
    fn child_narrow() {
        let Some(screen) = Screen::start() else {
            return;
        };
        gsettings::set_string("gtk-theme", LONG).unwrap();
        let shown = screen.open("appearance", 360);
        let themes: adw::ComboRow = testing::row(&shown.page, "GTK theme");
        assert!(wait(|| themes.is_sensitive()));
        let names = |row: &adw::ComboRow| {
            let model = row.model().unwrap();
            let items = model.iter::<glib::Object>().map(|item| item.unwrap());
            let items = items.map(|item| item.downcast::<gtk::StringObject>().unwrap().string());
            items.map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(
            names(&themes),
            [LONG, "Adwaita", "Adwaita-dark", "HighContrast"]
        );
        shown.assert_nothing_is_cut();

        // Hyprland is not there: that is said, and the page keeps the change.
        let row: adw::SwitchRow = testing::row(&shown.page, "Animations");
        let was = row.is_active();
        screen.click(&row);
        assert_eq!(row.is_active(), !was);
        assert_eq!(shown.ctx.store.get().appearance.animations, !was);
        shown.close_toast("hyprctl failed: no Hyprland here");

        // Left and entered again: the same.
        let before = shown.ctx.store.get().appearance.clone();
        shown.leave();
        shown.enter();
        assert!(shown.ctx.store.get().appearance == before);

        let button: adw::ButtonRow = testing::row(&shown.page, "Reset to Defaults");
        screen.scroll_to(button.upcast_ref());
        button.grab_focus();
        for key in [gdk::Key::Return, gdk::Key::Escape] {
            screen.key(gdk::Key::Return);
            assert!(wait(|| shown.window.visible_dialog().is_some()));
            settle(Duration::from_millis(50));
            screen.key(key);
            assert!(wait(|| shown.window.visible_dialog().is_none()), "{key:?}");
            assert_eq!(shown.ctx.store.get().appearance.rounding, 9);
            assert_eq!(shown.focused(), "Reset to Defaults");
        }
        screen.click(&button);
        let dialog = shown.window.visible_dialog().unwrap();
        settle(Duration::from_millis(50));
        let mut buttons = find::<gtk::Button>(&dialog).into_iter();
        let reset = buttons.find(|b| b.label().is_some_and(|l| l == "Reset"));
        screen.click(&reset.unwrap());
        assert!(wait(|| shown.window.visible_dialog().is_none()));
        assert!(shown.ctx.store.get().appearance == Appearance::default());
        assert_eq!(shown.focused(), "Reset to Defaults");
        let themes: adw::ComboRow = testing::row(&shown.page, "GTK theme");
        assert!(wait(|| themes.is_sensitive()));
        assert_eq!(names(&themes), ["Adwaita", "Adwaita-dark", "HighContrast"]);
        // Between what Hyprland has to say about each of the changes.
        assert!(wait(|| match shown.toast() {
            Some(toast) if toast != "Appearance reset to defaults" => {
                shown.close_toast("hyprctl failed");
                false
            }
            toast => toast.is_some(),
        }));
        shown.assert_nothing_is_cut();
    }

    /// The end colour of a border with three is the last one, and a new
    /// cursor size goes to Hyprland with the theme the page shows, not the
    /// one stored before another tool changed it.
    #[test]
    fn changes_build_on_what_is_shown() {
        let dir = system::scratch_dir("appearance");
        let config = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&config).unwrap();
        let settings = serde_json::json!({ "appearance": {
            "active_border": { "colors": ["rgba(110000ff)", "rgba(220000ff)", "rgba(330000ff)"] },
            "cursor_theme": "Stored"
        }});
        std::fs::write(config.join("settings.json"), settings.to_string()).unwrap();
        stub(
            &dir,
            "hyprctl",
            "echo \"$@\" >> \"$XDG_CONFIG_HOME/log\"; echo ok",
        );
        system::gtk_child("pages::appearance::tests::child_changes", &dir);
    }

    #[test]
    #[ignore = "run in a child process by changes_build_on_what_is_shown"]
    fn child_changes() {
        let ctx = testing::ctx();
        let appearance = ctx.store.get().appearance.clone();
        let windows = windows_group(&ctx, &appearance);
        let border: adw::ActionRow = testing::row(&windows, "Active border");
        let ends = find::<gtk::ColorDialogButton>(&border);
        assert_eq!(ui::rgba_to_hex(&ends[1].rgba()), "#330000");
        ends[1].set_rgba(&gdk::RGBA::WHITE);
        assert_eq!(
            ctx.store.get().appearance.active_border.colors,
            ["rgba(110000ff)", "rgba(220000ff)", "rgba(ffffffff)"]
        );

        gsettings::set_string("cursor-theme", "Shown").unwrap();
        let style = style_group(&ctx, &appearance);
        testing::row::<adw::SpinRow>(&style, "Cursor size").set_value(48.0);
        assert_eq!(ctx.store.get().appearance.cursor_theme, "Shown");
        let log = std::env::var("XDG_CONFIG_HOME").unwrap() + "/log";
        let sent = || std::fs::read_to_string(&log).unwrap_or_default();
        assert!(wait(|| sent().contains("setcursor Shown 48\n")));
    }

    /// What another program sets is shown at once, also a theme that is not
    /// in the list, and nothing is written: not to the settings, not back to
    /// GSettings, and no cursor goes to Hyprland.
    #[test]
    fn the_style_rows_follow_gsettings() {
        let dir = system::scratch_dir("appearance-follow");
        stub(&dir, "hyprctl", "echo \"$@\" >> \"$XDG_CONFIG_HOME/log\"");
        system::gtk_child("pages::appearance::tests::child_follow", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_style_rows_follow_gsettings"]
    fn child_follow() {
        let ctx = testing::ctx();
        let before = ctx.store.get().appearance.clone();
        let style = style_group(&ctx, &before);
        let shown = |title: &str| {
            let row: adw::ComboRow = testing::row(&style, title);
            let item = row.selected_item().and_downcast::<gtk::StringObject>();
            item.unwrap().string().to_string()
        };
        let set = |key: &str, value: &str| gsettings::set_string(key, value).unwrap();
        let listed = || testing::row::<adw::ComboRow>(&style, "Icon theme").is_sensitive();

        // Before the list of themes is there, and after.
        assert!(!listed());
        set("icon-theme", "First");
        assert_eq!(shown("Icon theme"), "First");
        assert!(wait(listed));
        assert_eq!(shown("Icon theme"), "First");
        set("icon-theme", "Second");
        assert_eq!(shown("Icon theme"), "Second");

        set("gtk-theme", "Adwaita-dark");
        assert_eq!(shown("GTK theme"), "Adwaita-dark");
        set("cursor-theme", "Arrows");
        assert_eq!(shown("Cursor theme"), "Arrows");
        set("color-scheme", "prefer-light");
        assert_eq!(shown("Style"), "Light");
        gsettings::set_int("cursor-size", 144).unwrap(); // more than the row has
        let size: adw::SpinRow = testing::row(&style, "Cursor size");
        assert_eq!(size.value(), 128.0);
        set("font-name", "Sans 17");
        let font = &find::<gtk::FontDialogButton>(&style)[0];
        assert_eq!(font.font_desc().unwrap().to_string(), "Sans 17");

        assert!(ctx.store.get().appearance == before);
        assert_eq!(gsettings::get_int("cursor-size"), Some(144));
        testing::settle(Duration::from_millis(200));
        let log = std::env::var("XDG_CONFIG_HOME").unwrap() + "/log";
        assert!(!std::path::Path::new(&log).exists());

        // The rows still write what the user picks.
        testing::row::<adw::ComboRow>(&style, "Style").set_selected(1);
        assert_eq!(
            gsettings::get_string("color-scheme").as_deref(),
            Some("prefer-dark")
        );
        size.set_value(48.0);
        assert_eq!(gsettings::get_int("cursor-size"), Some(48));
        assert_eq!(ctx.store.get().appearance.cursor_theme, "Arrows");
    }

    /// "Reset to Defaults" is at the end of the page, and stays in view with
    /// the focus on it while the rows above show the defaults.
    #[test]
    fn a_reset_keeps_the_place_on_the_page() {
        let dir = system::scratch_dir("appearance-reset");
        stub(&dir, "hyprctl", "echo ok");
        system::gtk_child("pages::appearance::tests::child_reset", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_reset_keeps_the_place_on_the_page"]
    fn child_reset() {
        let ctx = testing::ctx();
        ctx.store.update(|s| s.appearance.rounding = 9);
        let page = build(&ctx);
        let window = adw::Window::builder().content(&page).build(); // never shown
        // Mapped, or libadwaita's dialog does not give the focus back.
        WidgetExt::realize(&window);
        page.map();
        let lay_out = || {
            page.measure(gtk::Orientation::Vertical, 500);
            page.allocate(500, 600, -1, None);
        };
        lay_out();
        let scroll = || find::<gtk::ScrolledWindow>(&page)[0].vadjustment();
        let end = scroll().upper() - scroll().page_size();
        assert!(end > 600.0, "{end}");
        scroll().set_value(end);

        let button: adw::ButtonRow = testing::row(&page, "Reset to Defaults");
        button.grab_focus();
        button.emit_by_name::<()>("activated", &[]);
        testing::press(&window.visible_dialog().unwrap(), "Reset");
        assert!(wait(|| window.visible_dialog().is_none()));
        lay_out();
        assert_eq!(scroll().value(), end);
        let button: adw::ButtonRow = testing::row(&page, "Reset to Defaults");
        let focus = GtkWindowExt::focus(&window);
        assert_eq!(focus.as_ref(), Some(button.upcast_ref()));
        let rounding: adw::ActionRow = testing::row(&page, "Corner rounding");
        assert_eq!(find::<gtk::Scale>(&rounding)[0].value(), 1.0);
        let titles = find::<adw::PreferencesGroup>(&page).into_iter();
        let titles: Vec<_> = titles.map(|group| group.title()).collect();
        assert_eq!(titles, ["Glass", "Accent colour", "Windows", "Style", ""]);
    }

    /// Checked against the installed libadwaita (`adw_accent_color_to_rgba`).
    /// Its enum nicks are GSettings' `accent-color` values too.
    #[test]
    fn presets_are_libadwaitas_accents() {
        let class = glib::EnumClass::new::<adw::AccentColor>();
        let gnome = ACCENTS.iter().filter(|(_, _, gnome)| gnome.is_some());
        assert_eq!(class.values().len(), gnome.count());
        for value in class.values() {
            // The binding wants GTK initialised (a display); the C function
            // only parses a colour string.
            let mut c = gdk::ffi::GdkRGBA {
                red: 0.0,
                green: 0.0,
                blue: 0.0,
                alpha: 0.0,
            };
            unsafe { adw::ffi::adw_accent_color_to_rgba(value.value(), &mut c) };
            let hex = ui::rgba_to_hex(&gdk::RGBA::new(c.red, c.green, c.blue, c.alpha));
            assert_eq!(gnome_accent(&hex), Some(value.nick()), "{hex}");
        }
        assert_eq!(gnome_accent(DEFAULT_ACCENT), None);
        assert_eq!(gnome_accent("#123456"), None);
    }

    #[test]
    fn text_on_an_accent_contrasts_most() {
        // The default keeps the dark text it had before the setting.
        assert_eq!(text_on(DEFAULT_ACCENT), DARK_TEXT);
        assert_eq!(text_on("#ffffff"), DARK_TEXT);
        assert_eq!(text_on("#000000"), LIGHT_TEXT);
        assert_eq!(text_on("#9141ac"), LIGHT_TEXT);
        assert_eq!(text_on("#3a944a"), DARK_TEXT);
    }
}
