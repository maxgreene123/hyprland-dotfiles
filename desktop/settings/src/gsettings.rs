//! `org.gnome.desktop.interface` through GSettings (what `gsettings set`
//! does, without a subprocess).

use gtk::gio;
use gtk::prelude::*;

const INTERFACE: &str = "org.gnome.desktop.interface";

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

/// Calls `on_change` with a key's name after any program changed one of
/// `keys`, as long as the returned object is kept.
pub fn watch(keys: &[&str], on_change: impl Fn(&str) + 'static) -> Option<gio::Settings> {
    let settings = interface()?;
    settings.connect_changed(None, move |_, key| on_change(key));
    // Only a key read after that is reported.
    for key in keys.iter().filter(|key| has_key(&settings, key)) {
        settings.value(key);
    }
    Some(settings)
}

/// The settings object to write `key` with.
fn writable(key: &str) -> Result<gio::Settings, String> {
    let settings = interface().ok_or_else(|| format!("schema {INTERFACE} is not installed"))?;
    if has_key(&settings, key) {
        Ok(settings)
    } else {
        Err(format!("{INTERFACE} has no key {key}"))
    }
}

pub fn set_string(key: &str, value: &str) -> Result<(), String> {
    writable(key)?
        .set_string(key, value)
        .map_err(|e| format!("gsettings {key}: {e}"))
}

pub fn set_int(key: &str, value: i32) -> Result<(), String> {
    writable(key)?
        .set_int(key, value)
        .map_err(|e| format!("gsettings {key}: {e}"))
}

/// Makes sure pending writes reach dconf before the process exits.
pub fn sync() {
    gio::Settings::sync();
}
