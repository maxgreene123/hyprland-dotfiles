//! hyprland-settings: the settings app for this Hyprland desktop.
//!
//! Single instance: a second launch forwards its command line (including
//! `--page <id>`) to the running window and exits.

mod autostart;
mod dbus;
mod defaults;
mod gamma;
mod gsettings;
mod hypr;
mod hypridle;
mod hyprpaper;
mod pactl;
mod pages;
mod places;
mod store;
mod style;
mod system;
mod task;
mod thumbnails;
mod ui;
mod window;
#[cfg(test)]
mod wiring;
mod xkb;

use adw::prelude::*;
use gtk::{gio, glib};

const APP_ID: &str = "io.github.maxgreene123.Settings";

fn main() -> glib::ExitCode {
    application().run()
}

fn application() -> adw::Application {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    // Without a default icon GtkApplication looks for one with the app's id,
    // which reads the whole icon theme; libadwaita and the resource path then
    // add folders to it, and each drops what was read. The app has no
    // resources.
    app.set_resource_base_path(None);
    // SAFETY: before GTK is initialized there are no windows to update: this
    // only keeps a copy of the name. The binding insists on an initialized GTK.
    unsafe { gtk::ffi::gtk_window_set_default_icon_name(c"preferences-system".as_ptr()) };
    app.add_main_option(
        "page",
        glib::Char::from(b'p'),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Open a page: wifi, bluetooth, wallpaper, appearance, display, sound, input, trackpad, power, notifications, apps, keybinds, startup, datetime, about",
        Some("ID"),
    );
    app.connect_startup(window::startup);
    app.connect_shutdown(window::shutdown);
    // Runs in the primary instance for local and forwarded launches alike.
    app.connect_command_line(|app, cmdline| {
        let page = cmdline
            .options_dict()
            .lookup::<String>("page")
            .ok()
            .flatten();
        window::present(app, page.as_deref());
        glib::ExitCode::SUCCESS
    });
    app.connect_activate(|app| window::present(app, None));
    app
}
