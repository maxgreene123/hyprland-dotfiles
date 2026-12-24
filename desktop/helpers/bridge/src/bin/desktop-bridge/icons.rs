//! App icon files by name, after the icon theme specification. For the names
//! that the shell's Qt does not know: it reads the list of icons in a theme's
//! folder only once, so those of an app installed since are missing there.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::{env, iter};

use gio::prelude::*;
use glib::{KeyFile, KeyFileFlags};

/// The size that the shell loads the icons of its lists with.
const SIZE: i32 = 52;
const DESKTOP: &str = "org.gnome.desktop.interface";

/// The `file:` URL of each of the `names` that has an icon. After a `#` it has
/// the time of the file's last change: Qt keeps the picture of a URL.
pub fn find(names: Vec<String>) -> HashMap<String, String> {
    let folders = Folders::new(&theme_in_use());
    let find = |name: String| {
        let file = folders.icon(&name)?;
        let changed = file.metadata().ok()?.ctime();
        let url = glib::filename_to_uri(file, None).ok()?;
        Some((name, format!("{url}#{changed}")))
    };
    names.into_iter().filter_map(find).collect()
}

/// Quickshell's own choice, or the desktop's, as Qt reads it. Empty when there
/// is none: GLib aborts on settings that are not installed.
fn theme_in_use() -> String {
    env::var("QS_ICON_THEME").unwrap_or_else(|_| {
        gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(DESKTOP, true))
            .map(|_| gio::Settings::new(DESKTOP).string("icon-theme").into())
            .unwrap_or_default()
    })
}

/// The folders to look in, those of the theme in use first, then those of the
/// themes it inherits, hicolor and the ones without a theme.
struct Folders {
    /// Where themes are.
    bases: Vec<PathBuf>,
    themes: Vec<String>,
    found: Vec<Folder>,
}

struct Folder {
    path: PathBuf,
    /// Its theme's place among the themes.
    theme: usize,
    /// How many pixels its icons are from SIZE.
    distance: i32,
}

impl Folders {
    fn new(theme: &str) -> Self {
        let data = || iter::once(glib::user_data_dir()).chain(glib::system_data_dirs());
        let mut folders = Folders {
            bases: iter::once(glib::home_dir().join(".icons"))
                .chain(data().map(|folder| folder.join("icons")))
                .collect(),
            themes: Vec::new(),
            found: Vec::new(),
        };
        folders.add_theme(theme);
        folders.add_theme("hicolor");
        for path in folders.bases.clone() {
            folders.add(path, 0);
        }
        for folder in data() {
            folders.add(folder.join("pixmaps"), 0);
        }
        folders
    }

    /// Adds a folder of the last theme, or one without a theme.
    fn add(&mut self, path: PathBuf, distance: i32) {
        if path.is_dir() {
            self.found.push(Folder {
                path,
                theme: self.themes.len(),
                distance,
            });
        }
    }

    fn add_theme(&mut self, name: &str) {
        if self.themes.iter().any(|known| known == name) {
            return;
        }
        let index = KeyFile::new();
        let read = |base: &PathBuf| {
            let file = base.join(name).join("index.theme");
            index.load_from_file(file, KeyFileFlags::NONE).is_ok()
        };
        if !self.bases.iter().any(read) {
            return;
        }
        let list = |key| {
            let text = index.string("Icon Theme", key).unwrap_or_default();
            let parts = text.split(',').map(|part| part.trim().to_owned());
            parts.collect::<Vec<_>>()
        };
        for folder in [list("Directories"), list("ScaledDirectories")].concat() {
            if let Some(distance) = distance(&index, &folder) {
                for base in self.bases.clone() {
                    self.add(base.join(name).join(&folder), distance);
                }
            }
        }
        self.themes.push(name.to_owned());
        for parent in list("Inherits") {
            if parent != "hicolor" {
                self.add_theme(&parent);
            }
        }
    }

    /// The icon's file from the first theme that has one: an SVG before other
    /// kinds, then the nearest size.
    fn icon(&self, name: &str) -> Option<PathBuf> {
        if name.contains('/') {
            return None;
        }
        let files = self.found.iter().flat_map(|folder| {
            ["svg", "png", "xpm"].map(|kind| {
                let rank = (folder.theme, kind != "svg", folder.distance);
                (rank, folder.path.join(format!("{name}.{kind}")))
            })
        });
        let (_, file) = files
            .filter(|(_, file)| file.is_file())
            .min_by_key(|(rank, _)| *rank)?;
        Some(file)
    }
}

/// How many pixels the icons in a theme's folder are from SIZE; None for a
/// folder that the theme's index does not describe.
fn distance(index: &KeyFile, folder: &str) -> Option<i32> {
    let number = |key| index.integer(folder, key).ok();
    let size = number("Size")?;
    let kind = index.string(folder, "Type").unwrap_or_default();
    let (least, most) = match kind.as_str() {
        "Fixed" => (size, size),
        "Scalable" => (
            number("MinSize").unwrap_or(size),
            number("MaxSize").unwrap_or(size),
        ),
        _ => {
            let threshold = number("Threshold").unwrap_or(2);
            (size - threshold, size + threshold)
        }
    };
    let scale = number("Scale").unwrap_or(1);
    Some((least * scale - SIZE).max(SIZE - most * scale).max(0))
}
