//! Small row builders shared by the pages.

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::hypr::validate;
use crate::task::Debounce;

/// Keeps `state` as long as `widget`: it is dropped when the widget is
/// disposed. For page state without a handler of its own to keep it. The
/// state's own widgets must hold it weakly, or the two keep each other alive.
pub fn own<T: 'static>(widget: &impl IsA<gtk::Widget>, state: T) {
    // Not disconnected: the notify runs, and drops `state`, on dispose.
    let _ = widget.add_weak_ref_notify_local(move || drop(state));
}

/// After a monitor is plugged in or out, wait this long for Hyprland.
const HOTPLUG_DELAY: Duration = Duration::from_millis(500);

/// Calls `on_change` shortly after a monitor is plugged in or out, while
/// `widget` is mapped (pages re-read when shown anyway); a burst calls it
/// once. Disconnects when dropped.
pub struct MonitorWatch {
    monitors: gio::ListModel,
    handler: Option<glib::SignalHandlerId>,
}

impl MonitorWatch {
    pub fn new(widget: &impl IsA<gtk::Widget>, on_change: impl Fn() + 'static) -> Option<Self> {
        let monitors = gdk::Display::default()?.monitors();
        let widget = widget.upcast_ref::<gtk::Widget>().downgrade();
        let on_change = Rc::new(on_change);
        let debounce = Debounce::default();
        let handler = monitors.connect_items_changed(move |_, _, _, _| {
            if widget.upgrade().is_some_and(|widget| widget.is_mapped()) {
                let on_change = on_change.clone();
                debounce.schedule(HOTPLUG_DELAY, move || on_change());
            }
        });
        Some(Self {
            monitors,
            handler: Some(handler),
        })
    }
}

impl Drop for MonitorWatch {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.monitors.disconnect(handler);
        }
    }
}

/// Sets a row's title and subtitle as plain text, for text from outside the
/// app. A subtitle given to the row's builder is parsed as markup first,
/// even with `use_markup(false)`, and GTK logs a warning for a `&` or `<`
/// (a title before `use_markup(false)` is not).
pub fn set_plain_text(row: &impl IsA<adw::ActionRow>, title: &str, subtitle: &str) {
    let row = row.upcast_ref();
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(subtitle);
}

/// Stands in for an app without an icon.
pub const APP_ICON: &str = "application-x-executable-symbolic";

/// Shows an app's icon, a serialized `GIcon`; `APP_ICON` if there is none.
pub fn set_app_icon(image: &gtk::Image, icon: &str) {
    match gio::Icon::for_string(icon) {
        Ok(gicon) if !icon.is_empty() => image.set_from_gicon(&gicon),
        _ => image.set_icon_name(Some(APP_ICON)),
    }
}

/// A preferences row with a slider. `on_change` runs on every tick; the
/// callers debounce the expensive part (see `hypr::Applier`).
pub fn slider_row(
    title: &str,
    subtitle: Option<&str>,
    (min, max, step): (f64, f64, f64),
    digits: u32,
    value: f64,
    on_change: impl Fn(f64) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    let adjustment = gtk::Adjustment::new(value, min, max, step, step * 5.0, 0.0);
    let scale = gtk::Scale::builder()
        .adjustment(&adjustment)
        .digits(digits as i32)
        .round_digits(digits as i32)
        .draw_value(false)
        .width_request(220)
        .valign(gtk::Align::Center)
        .build();
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    // The value sits in a fixed-width label so every slider in a group
    // lines up, whatever the number of digits.
    let format = move |v: f64| format!("{v:.prec$}", prec = digits as usize);
    let label = gtk::Label::builder()
        .label(format(value))
        .width_chars(5)
        .xalign(1.0)
        .valign(gtk::Align::Center)
        .build();
    label.add_css_class("dim-label");
    label.add_css_class("numeric");
    let suffix = gtk::Box::builder().spacing(6).build();
    suffix.append(&label);
    suffix.append(&scale);
    scale.connect_value_changed(move |scale| {
        label.set_label(&format(scale.value()));
        on_change(scale.value());
    });
    row.add_suffix(&suffix);
    row
}

/// Replaces the items of a combo row's `StringList` in place. Swapping the
/// whole model leaves `adw::ComboRow` without its dropdown arrow.
pub fn set_combo_items(row: &adw::ComboRow, items: &[&str]) {
    match row.model().and_downcast::<gtk::StringList>() {
        Some(list) => list.splice(0, list.n_items(), items),
        None => row.set_model(Some(&gtk::StringList::new(items))),
    }
}

pub fn switch_row(
    title: &str,
    subtitle: Option<&str>,
    active: bool,
    on_change: impl Fn(bool) + 'static,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(title)
        .active(active)
        .build();
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    row.connect_active_notify(move |row| on_change(row.is_active()));
    row
}

/// Lets `enable_search` match the items of a `StringList` combo row.
pub fn search_by_string(row: &adw::ComboRow) {
    row.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
}

/// A combo row over `labels`; `on_change` gets the selected index.
pub fn combo_row(
    title: &str,
    labels: &[&str],
    selected: usize,
    on_change: impl Fn(usize) + 'static,
) -> adw::ComboRow {
    let model = gtk::StringList::new(labels);
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&model)
        .selected(selected as u32)
        .build();
    row.connect_selected_notify(move |row| {
        let index = row.selected();
        if index != gtk::INVALID_LIST_POSITION {
            on_change(index as usize);
        }
    });
    row
}

fn hypr_to_rgba(color: &str) -> gdk::RGBA {
    let [r, g, b, a] = validate::parse_color(color).unwrap_or([255, 255, 255, 255]);
    gdk::RGBA::new(
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    )
}

/// An RGBA channel (0 - 1) as a byte.
fn byte(channel: f32) -> u8 {
    (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgba_to_hypr(rgba: &gdk::RGBA) -> String {
    validate::format_color([
        byte(rgba.red()),
        byte(rgba.green()),
        byte(rgba.blue()),
        byte(rgba.alpha()),
    ])
}

/// `#rrggbb` as an opaque RGBA; white if invalid.
pub fn hex_to_rgba(hex: &str) -> gdk::RGBA {
    validate::hex_rgb(hex)
        .then(|| gdk::RGBA::parse(hex).ok())
        .flatten()
        .unwrap_or(gdk::RGBA::WHITE)
}

/// `#rrggbb` of an RGBA; alpha is dropped.
pub fn rgba_to_hex(rgba: &gdk::RGBA) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(rgba.red()),
        byte(rgba.green()),
        byte(rgba.blue())
    )
}

/// A colour button bound to a Hyprland colour string.
pub fn color_button(
    label: &str,
    color: &str,
    on_change: impl Fn(String) + 'static,
) -> gtk::ColorDialogButton {
    let dialog = gtk::ColorDialog::builder()
        .title(label)
        .with_alpha(true)
        .modal(true)
        .build();
    let button = gtk::ColorDialogButton::builder()
        .dialog(&dialog)
        .rgba(&hypr_to_rgba(color))
        .valign(gtk::Align::Center)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button.connect_rgba_notify(move |button| on_change(rgba_to_hypr(&button.rgba())));
    button
}

/// A stack of a status page (`"status"`, shown first) and `content`
/// (`"content"`), for pages that load or can fail.
pub fn status_stack(
    content: &impl IsA<gtk::Widget>,
    icon: &str,
    title: &str,
    description: Option<&str>,
) -> (gtk::Stack, adw::StatusPage) {
    let status = adw::StatusPage::builder()
        .icon_name(icon)
        .title(title)
        .build();
    status.set_description(description);
    let stack = gtk::Stack::new();
    stack.add_named(&status, Some("status"));
    stack.add_named(content, Some("content"));
    stack.set_visible_child_name("status");
    (stack, status)
}

/// Shows a message on a `status_stack`; `description` is plain text.
pub fn show_status(
    stack: &gtk::Stack,
    status: &adw::StatusPage,
    icon: Option<&str>,
    title: &str,
    description: &str,
) {
    if let Some(icon) = icon {
        status.set_icon_name(Some(icon));
    }
    status.set_title(title);
    // The description is markup; error texts may contain < or &.
    status.set_description(Some(&glib::markup_escape_text(description)));
    stack.set_visible_child_name("status");
}

/// Asks before a destructive action; `on_confirm` runs on "confirm".
pub fn confirm(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    action: &str,
    on_confirm: impl Fn() + 'static,
) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_responses(&[("cancel", "Cancel"), ("confirm", action)]);
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    dialog.connect_response(None, move |_, response| {
        if response == "confirm" {
            on_confirm();
        }
    });
    dialog.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system;

    #[test]
    fn colour_conversion_round_trips() {
        for color in ["rgba(33ccffee)", "rgba(595959aa)", "rgba(00000000)"] {
            assert_eq!(rgba_to_hypr(&hypr_to_rgba(color)), color);
        }
        assert_eq!(rgba_to_hypr(&hypr_to_rgba("rgb(00ff99)")), "rgba(00ff99ff)");
    }

    #[test]
    fn hex_conversion_round_trips() {
        for hex in ["#7cafc2", "#000000", "#ffffff", "#e62d42"] {
            assert_eq!(rgba_to_hex(&hex_to_rgba(hex)), hex);
        }
        assert_eq!(rgba_to_hex(&hex_to_rgba("#3584E4")), "#3584e4");
        assert_eq!(rgba_to_hex(&hex_to_rgba("nope")), "#ffffff");
        assert_eq!(rgba_to_hex(&gdk::RGBA::new(1.0, 0.0, 0.0, 0.2)), "#ff0000");
    }

    /// `&` and `<` in a name show as they are, and GTK does not try them as
    /// markup.
    #[test]
    fn plain_text_rows_log_no_markup_warning() {
        let dir = system::scratch_dir("plain-text");
        if let Some(stderr) = system::gtk_child("ui::tests::child_plain_text_rows", &dir) {
            assert!(!stderr.contains("markup"), "{stderr}");
        }
    }

    #[test]
    #[ignore = "run in a child process by plain_text_rows_log_no_markup_warning"]
    fn child_plain_text_rows() {
        adw::init().expect("a display");
        let row = adw::ActionRow::new();
        set_plain_text(&row, "AT&T <guest>", "a & b");
        assert_eq!(row.title(), "AT&T <guest>");
        assert_eq!(row.subtitle().as_deref(), Some("a & b"));
        assert!(!row.uses_markup());
        let row = adw::SwitchRow::builder().active(true).build();
        set_plain_text(&row, "Wi-Fi", "Connected to AT&T");
        assert_eq!(row.subtitle().as_deref(), Some("Connected to AT&T"));
    }
}
