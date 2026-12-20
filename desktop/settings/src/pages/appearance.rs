//! Appearance: glass and window decoration (Hyprland, applied live through
//! generated.lua) and the toolkit look (gsettings `org.gnome.desktop.interface`).

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib, pango};

use super::{Ctx, Page};
use crate::store::Appearance;
use crate::{gsettings, hypr, ui};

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
        .description("Frosted blur behind the bar, panels, this window and translucent apps")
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
            // Read by Quickshell and by this window's stylesheet; nothing
            // to send to Hyprland.
            let ctx = ctx.clone();
            ui::slider_row(
                "Shell opacity",
                Some("Background of the bar, panels and this window"),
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

/// Sets the Hyprland cursor off the main thread.
fn apply_cursor(ctx: &Rc<Ctx>, theme: String, size: u32) {
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || hypr::set_cursor(&theme, size))
            .await
            .unwrap_or_else(|_| Err("hyprctl setcursor panicked".into()));
        report(&ctx, result);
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
            apply_cursor(&c, name, c.store.get().appearance.cursor_size);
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
        apply_cursor(&c, c.store.get().appearance.cursor_theme.clone(), size);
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
        if crate::hypr::validate::font(&name) {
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
    glib::spawn_future_local(async move {
        let mut names = gio::spawn_blocking(list).await.unwrap_or_default();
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
            if crate::hypr::validate::theme_name(&name) {
                on_pick(name);
            } else {
                ctx.error(&format!("Theme name {name:?} is not supported"));
            }
        });
    });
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
            "Glass, gaps, borders, themes, cursor and font go back to the defaults.",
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
    apply_cursor(ctx, defaults.cursor_theme.clone(), defaults.cursor_size);
    fill(ctx, holder);
    ctx.toast("Appearance reset to defaults");
}

/// Installed themes, read from the usual folders. Blocking.
mod themes {
    use std::path::PathBuf;

    use crate::hypr::validate;
    use crate::system;

    fn data_dirs() -> Vec<PathBuf> {
        let home = system::home_dir();
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let system_dirs = std::env::var("XDG_DATA_DIRS")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let mut dirs = vec![data_home];
        dirs.extend(
            system_dirs
                .split(':')
                .filter(|d| d.starts_with('/'))
                .map(PathBuf::from),
        );
        dirs
    }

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

    fn finish(mut names: Vec<String>) -> Vec<String> {
        names.retain(|n| validate::theme_name(n));
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    fn bases(legacy: &str, sub: &str) -> Vec<PathBuf> {
        let mut bases = vec![system::home_dir().join(legacy)];
        bases.extend(data_dirs().into_iter().map(|d| d.join(sub)));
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
