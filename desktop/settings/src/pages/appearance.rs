//! Appearance: glass and window decoration (Hyprland, applied live through
//! generated.lua), the shell's accent colour (Quickshell reads settings.json)
//! and the toolkit look (gsettings `org.gnome.desktop.interface`).

use std::rc::Rc;
use std::sync::Once;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, pango};

use super::{Ctx, Page};
use crate::hypr::{self, validate};
use crate::store::{Appearance, DEFAULT_ACCENT};
use crate::task::{self, Latest};
use crate::{gsettings, ui};

pub const PAGE: Page = Page {
    id: "appearance",
    title: "Appearance",
    icon: "preferences-desktop-appearance-symbolic",
    keywords: &[
        "glass",
        "blur",
        "transparency",
        "opacity",
        "theme",
        "dark",
        "light",
        "gaps",
        "border",
        "rounding",
        "cursor",
        "font",
        "icons",
        "animations",
        "shadows",
        "accent",
        "colour",
        "color",
        "highlight",
    ],
    build,
};

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let holder = adw::Bin::new();
    fill(ctx, &holder);
    holder.upcast()
}

/// (Re)creates the page content; reset calls it again to show defaults.
fn fill(ctx: &Rc<Ctx>, holder: &adw::Bin) {
    let a = ctx.store.get().appearance.clone();
    let page = adw::PreferencesPage::new();
    page.add(&glass_group(ctx, &a));
    page.add(&accent_group(ctx, &a));
    page.add(&windows_group(ctx, &a));
    page.add(&style_group(ctx, &a));
    page.add(&reset_group(ctx, holder));
    holder.set_child(Some(&page));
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
        let Some(display) = gdk::Display::default() else {
            return;
        };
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
        let provider = gtk::CssProvider::new();
        provider.load_from_string(&css);
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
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
                report(&ctx, gsettings::set_string("accent-color", name));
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

    // Active border: a two-colour gradient at the stored angle.
    let colors = &a.active_border.colors;
    let first = colors.first().cloned().unwrap_or_default();
    let second = colors.get(1).cloned().unwrap_or_else(|| first.clone());
    let set_stop = |index: usize| {
        let ctx = ctx.clone();
        move |color: String| {
            set_hypr(&ctx, |a| {
                let colors = &mut a.active_border.colors;
                if colors.len() < 2 {
                    let fill = colors.first().cloned().unwrap_or_else(|| color.clone());
                    colors.resize(2, fill);
                }
                colors[index] = color;
            })
        }
    };
    let pair = gtk::Box::builder().spacing(6).build();
    pair.add_css_class("color-pair");
    pair.append(&ui::color_button(
        "Active border start colour",
        &first,
        set_stop(0),
    ));
    pair.append(&ui::color_button(
        "Active border end colour",
        &second,
        set_stop(1),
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

/// Current toolkit value: gsettings when available (it is what apps use),
/// otherwise the stored one.
fn current_string(key: &str, stored: &str) -> String {
    gsettings::get_string(key)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| stored.to_owned())
}

fn report(ctx: &Rc<Ctx>, result: Result<(), String>) {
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

fn style_group(ctx: &Rc<Ctx>, a: &Appearance) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Style")
        .description("Colours, themes and fonts for apps")
        .build();

    let scheme = current_string("color-scheme", &a.color_scheme);
    let selected = SCHEMES
        .iter()
        .position(|(id, _)| *id == scheme)
        .unwrap_or(1);
    let labels: Vec<&str> = SCHEMES.iter().map(|(_, label)| *label).collect();
    let c = ctx.clone();
    group.add(&ui::combo_row("Style", &labels, selected, move |index| {
        let id = SCHEMES[index].0;
        c.store.update(|s| s.appearance.color_scheme = id.into());
        report(&c, gsettings::set_string("color-scheme", id));
    }));

    let c = ctx.clone();
    group.add(&theme_row(
        ctx,
        "GTK theme",
        current_string("gtk-theme", &a.gtk_theme),
        themes::gtk,
        move |name| {
            c.store.update(|s| s.appearance.gtk_theme = name.clone());
            report(&c, gsettings::set_string("gtk-theme", &name));
        },
    ));

    let c = ctx.clone();
    group.add(&theme_row(
        ctx,
        "Icon theme",
        current_string("icon-theme", &a.icon_theme),
        themes::icons,
        move |name| {
            c.store.update(|s| s.appearance.icon_theme = name.clone());
            report(&c, gsettings::set_string("icon-theme", &name));
        },
    ));

    let c = ctx.clone();
    group.add(&theme_row(
        ctx,
        "Cursor theme",
        current_string("cursor-theme", &a.cursor_theme),
        themes::cursors,
        move |name| {
            if c.store.update(|s| s.appearance.cursor_theme = name.clone()) {
                c.apply_hyprland(); // generated.lua sets the cursor at login
            }
            report(&c, gsettings::set_string("cursor-theme", &name));
            apply_cursor(&c);
        },
    ));

    let size = gsettings::get_int("cursor-size")
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(a.cursor_size);
    let cursor_size = adw::SpinRow::with_range(16.0, 128.0, 8.0);
    cursor_size.set_title("Cursor size");
    cursor_size.set_value(size.into());
    let c = ctx.clone();
    cursor_size.connect_value_notify(move |row| {
        let size = row.value().round() as u32;
        if c.store.update(|s| s.appearance.cursor_size = size) {
            c.apply_hyprland();
        }
        report(&c, gsettings::set_int("cursor-size", size as i32));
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
    let c = ctx.clone();
    font_button.connect_font_desc_notify(move |button| {
        let Some(desc) = button.font_desc() else {
            return;
        };
        let name = desc.to_string();
        if validate::font(&name) {
            c.store.update(|s| s.appearance.font = name.clone());
            report(&c, gsettings::set_string("font-name", &name));
        }
    });
    let font_row = adw::ActionRow::builder().title("Interface font").build();
    font_row.add_suffix(&font_button);
    group.add(&font_row);
    group
}

/// A combo row listing installed themes. The list is read off the main
/// thread; until then only the current value is shown.
fn theme_row(
    ctx: &Rc<Ctx>,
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
        .enable_search(true)
        .build();
    row.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    let weak = row.downgrade();
    let ctx = ctx.clone();
    task::read(
        move || Ok(list()),
        move |names: Result<Vec<String>, String>| {
            let mut names = names.unwrap_or_default();
            if !names.contains(&current) {
                names.insert(0, current.clone());
            }
            let Some(row) = weak.upgrade() else { return };
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            ui::set_combo_items(&row, &refs);
            let index = names.iter().position(|n| *n == current).unwrap_or(0);
            row.set_selected(index as u32);
            row.set_sensitive(true);
            row.connect_selected_item_notify(move |row| {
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

fn reset_group(ctx: &Rc<Ctx>, holder: &adw::Bin) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    let button = adw::ButtonRow::builder().title("Reset to Defaults").build();
    button.add_css_class("destructive-action");
    let ctx = ctx.clone();
    let holder = holder.downgrade();
    button.connect_activated(move |button| {
        let ctx = ctx.clone();
        let holder = holder.clone();
        ui::confirm(
            button,
            "Reset appearance?",
            "Glass, accent colour, gaps, borders, themes, cursor and font go back to the defaults. \
             The GTK accent colour stays.",
            "Reset",
            move || {
                if let Some(holder) = holder.upgrade() {
                    reset(&ctx, &holder);
                }
            },
        );
    });
    group.add(&button);
    group
}

fn reset(ctx: &Rc<Ctx>, holder: &adw::Bin) {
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
        report(ctx, gsettings::set_string(key, value));
    }
    report(
        ctx,
        gsettings::set_int("cursor-size", defaults.cursor_size as i32),
    );
    apply_cursor(ctx);
    fill(ctx, holder);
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
            if path.join("gtk-4.0").is_dir() || path.join("gtk-3.0").is_dir() {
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
    use gtk::glib;

    use super::*;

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
        assert_eq!(ACCENTS[0], ("Default", DEFAULT_ACCENT, None));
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
        // Every colour gets at least 4:1; the worst case is a luminance of
        // about 0.19, where both texts contrast the same.
        let steps = (0..=255u8).step_by(15);
        for r in steps.clone() {
            for g in steps.clone() {
                for b in steps.clone() {
                    let hex = format!("#{r:02x}{g:02x}{b:02x}");
                    let (text, other) = match text_on(&hex) {
                        DARK_TEXT => (DARK_TEXT, LIGHT_TEXT),
                        _ => (LIGHT_TEXT, DARK_TEXT),
                    };
                    assert!(contrast(&hex, text) >= contrast(&hex, other), "{hex}");
                    assert!(contrast(&hex, text) >= 4.0, "{hex}");
                }
            }
        }
    }
}
