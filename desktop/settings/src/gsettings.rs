//! `org.gnome.desktop.interface` through GSettings (what `gsettings set`
//! does, without a subprocess). Writes honour `MAXSHELL_DRY_RUN`.

use gtk::gio;
use gtk::prelude::*;

use crate::system;

pub const INTERFACE: &str = "org.gnome.desktop.interface";

/// The settings object, or `None` when the schema is not installed
/// (`gio::Settings::new` would abort the process).
fn interface() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    source.lookup(INTERFACE, true)?;
    Some(gio::Settings::new(INTERFACE))
}

fn has_key(settings: &gio::Settings, key: &str) -> bool {
    settings
        .settings_schema()
        .is_some_and(|schema| schema.has_key(key))
}

pub fn get_string(key: &str) -> Option<String> {
    let settings = interface()?;
    has_key(&settings, key).then(|| settings.string(key).to_string())
}

pub fn get_int(key: &str) -> Option<i32> {
    let settings = interface()?;
    has_key(&settings, key).then(|| settings.int(key))
}

pub fn set_string(key: &str, value: &str) -> Result<(), String> {
    if system::dry_run() {
        eprintln!("[dry-run] gsettings set {INTERFACE} {key} {value:?}");
        return Ok(());
    }
    let settings = interface().ok_or_else(|| format!("schema {INTERFACE} is not installed"))?;
    if !has_key(&settings, key) {
        return Err(format!("{INTERFACE} has no key {key}"));
    }
    settings
        .set_string(key, value)
        .map_err(|e| format!("gsettings {key}: {e}"))
}

pub fn set_int(key: &str, value: i32) -> Result<(), String> {
    if system::dry_run() {
        eprintln!("[dry-run] gsettings set {INTERFACE} {key} {value}");
        return Ok(());
    }
    let settings = interface().ok_or_else(|| format!("schema {INTERFACE} is not installed"))?;
    if !has_key(&settings, key) {
        return Err(format!("{INTERFACE} has no key {key}"));
    }
    settings
        .set_int(key, value)
        .map_err(|e| format!("gsettings {key}: {e}"))
}

/// Makes sure pending writes reach dconf before the process exits.
pub fn sync() {
    gio::Settings::sync();
}
