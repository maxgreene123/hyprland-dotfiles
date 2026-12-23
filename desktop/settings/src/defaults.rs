//! Default applications through GIO: the roles, every registered file
//! type with its extensions (from `mime/globs2`), the candidate apps for a
//! set of types, and setting one app as the default for all of them,
//! verified and rolled back on failure.
//!
//! Blocking: call from `gio::spawn_blocking`. GIO objects never leave the
//! worker thread; callers get plain records.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::system;

/// Which apps a role offers, and which of its types the chosen one gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Apps that open the first type get every type: browsers often do not
    /// list XHTML.
    All,
    /// Apps that list the first type get the types they list. An image
    /// viewer that cannot open SVG leaves SVG to the app it has.
    Listed,
    /// The same, also for types an app opens through a parent type: editors
    /// that list only `text/plain` open source code. Every text type has that
    /// parent, unregistered ones too.
    Opens,
}

pub struct Role {
    pub name: &'static str,
    pub rule: Rule,
    /// Renamed types are here under both names: GIO goes by the installed
    /// shared-mime-info, `xdg-open` by what `file` prints.
    pub types: &'static [&'static str],
}

/// The roles on the page, by section. The keybinds' `desktop-bridge
/// --launch-role` starts the default app of the first type of Browser,
/// File manager and Text editor.
pub const ROLES: [(&str, &[Role]); 5] = [
    (
        "Internet",
        &[
            Role {
                name: "Browser",
                rule: Rule::All,
                types: &[
                    "x-scheme-handler/http",
                    "x-scheme-handler/https",
                    "text/html",
                    "application/xhtml+xml",
                ],
            },
            Role {
                name: "Email",
                rule: Rule::All,
                types: &["x-scheme-handler/mailto"],
            },
            Role {
                name: "Calendar",
                rule: Rule::Listed,
                types: &[
                    "text/calendar",
                    "x-scheme-handler/webcal",
                    "x-scheme-handler/webcals",
                ],
            },
            Role {
                name: "Torrents",
                rule: Rule::Listed,
                types: &["x-scheme-handler/magnet", "application/x-bittorrent"],
            },
        ],
    ),
    (
        "Files",
        &[
            Role {
                name: "File manager",
                rule: Rule::All,
                types: &["inode/directory"],
            },
            Role {
                name: "Archives",
                rule: Rule::Listed,
                types: &[
                    "application/zip",
                    "application/x-tar",
                    "application/x-compressed-tar",
                    "application/x-bzip-compressed-tar",
                    "application/x-bzip2-compressed-tar",
                    "application/x-xz-compressed-tar",
                    "application/x-zstd-compressed-tar",
                    "application/x-7z-compressed",
                    "application/vnd.rar",
                    "application/x-rar",
                    "application/gzip",
                    "application/x-bzip",
                    "application/x-bzip2",
                    "application/x-xz",
                    "application/x-lzma",
                    "application/x-lzip",
                    "application/zstd",
                ],
            },
            Role {
                name: "Disk images",
                rule: Rule::Listed,
                types: &[
                    "application/x-cd-image",
                    "application/vnd.efi.iso",
                    "application/x-iso9660-image",
                    "application/x-raw-disk-image",
                    "application/vnd.efi.img",
                ],
            },
        ],
    ),
    (
        "Media",
        &[
            Role {
                name: "Image viewer",
                rule: Rule::Listed,
                types: &[
                    "image/png",
                    "image/jpeg",
                    "image/gif",
                    "image/webp",
                    "image/svg+xml",
                    "image/svg+xml-compressed",
                    "image/avif",
                    "image/heif",
                    "image/heic",
                    "image/jxl",
                    "image/jp2",
                    "image/apng",
                    "image/bmp",
                    "image/tiff",
                    "image/qoi",
                    "image/x-tga",
                    "image/vnd.microsoft.icon",
                    "image/x-icon",
                ],
            },
            Role {
                name: "Video player",
                rule: Rule::Listed,
                types: &[
                    "video/mp4",
                    "video/x-m4v",
                    "video/matroska",
                    "video/x-matroska",
                    "video/webm",
                    "video/quicktime",
                    "video/vnd.avi",
                    "video/x-msvideo",
                    "video/mpeg",
                    "video/mp2t",
                    "video/ogg",
                    "video/x-theora+ogg",
                    "video/x-flv",
                    "video/x-ms-wmv",
                    "video/3gpp",
                    "video/3gpp2",
                ],
            },
            Role {
                name: "Music player",
                rule: Rule::Listed,
                types: &[
                    "audio/mpeg",
                    "audio/flac",
                    "audio/x-flac",
                    "audio/vnd.wave",
                    "audio/x-wav",
                    "audio/mp4",
                    "audio/x-m4a",
                    "audio/aac",
                    "audio/ogg",
                    "audio/x-vorbis+ogg",
                    "audio/x-opus+ogg",
                    "audio/opus",
                    "audio/webm",
                    "audio/matroska",
                    "audio/x-matroska",
                    "audio/x-ms-wma",
                    "audio/x-aiff",
                    "audio/x-mpegurl",
                    "audio/x-scpls",
                ],
            },
        ],
    ),
    (
        "Documents",
        &[
            Role {
                name: "PDF documents",
                rule: Rule::All,
                types: &["application/pdf"],
            },
            Role {
                name: "Word documents",
                rule: Rule::Listed,
                types: &[
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    "application/vnd.ms-word.document.macroEnabled.12",
                    "application/msword",
                    "application/vnd.ms-word",
                    "application/vnd.oasis.opendocument.text",
                    "application/rtf",
                    "text/rtf",
                ],
            },
            Role {
                name: "Spreadsheets",
                rule: Rule::Listed,
                types: &[
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                    "application/vnd.ms-excel.sheet.macroEnabled.12",
                    "application/vnd.ms-excel",
                    "application/vnd.oasis.opendocument.spreadsheet",
                    "text/csv",
                    "text/tab-separated-values",
                ],
            },
            Role {
                name: "Presentations",
                rule: Rule::Listed,
                types: &[
                    "application/vnd.openxmlformats-officedocument.presentationml.presentation",
                    "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
                    "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
                    "application/vnd.ms-powerpoint",
                    "application/vnd.oasis.opendocument.presentation",
                ],
            },
            Role {
                name: "E-books",
                rule: Rule::Listed,
                types: &[
                    "application/epub+zip",
                    "application/x-mobipocket-ebook",
                    "application/vnd.amazon.mobi8-ebook",
                    "application/x-fictionbook+xml",
                ],
            },
        ],
    ),
    (
        "Text",
        &[
            Role {
                name: "Text editor",
                rule: Rule::All,
                types: &["text/plain"],
            },
            Role {
                name: "Markdown",
                rule: Rule::All,
                types: &["text/markdown"],
            },
            Role {
                name: "Source code",
                rule: Rule::Opens,
                types: &[
                    "text/x-python",
                    "text/x-script.python",
                    "text/x-c",
                    "text/x-c++",
                    "text/x-csrc",
                    "text/x-chdr",
                    "text/x-c++src",
                    "text/x-c++hdr",
                    "text/rust",
                    "text/x-go",
                    "text/x-java",
                    "text/x-lua",
                    "text/javascript",
                    "application/javascript",
                    "application/typescript",
                    "text/css",
                    "text/x-shellscript",
                    "application/x-shellscript",
                    "text/x-makefile",
                    "application/json",
                    "application/yaml",
                    "application/toml",
                    "application/xml",
                    "text/xml",
                ],
            },
        ],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRecord {
    /// Desktop file id, such as `firefox.desktop`.
    pub id: String,
    pub name: String,
    /// Serialized `GIcon` (`Icon::for_string` reads it back); may be empty.
    pub icon: String,
}

/// The app's icon as `Icon::for_string` reads it back; empty without one.
pub fn icon_string(app: &gio::AppInfo) -> String {
    app.icon()
        .and_then(|icon| IconExt::to_string(&icon))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn record(app: &gio::AppInfo) -> Option<AppRecord> {
    Some(AppRecord {
        id: app.id()?.to_string(),
        name: app.display_name().to_string(),
        icon: icon_string(app),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    /// The default app for the first type.
    pub selected: Option<AppRecord>,
    /// `selected` is the default for all the types it would get if chosen.
    pub settled: bool,
    /// The names of the default apps for all types, without repeats.
    pub names: Vec<String>,
    /// Candidates, sorted by name.
    pub apps: Vec<AppRecord>,
}

fn valid_types(types: &[String]) -> bool {
    !types.is_empty() && types.iter().all(|t| t.contains('/'))
}

fn default_id(mime: &str) -> Option<glib::GString> {
    gio::AppInfo::default_for_type(mime, false)?.id()
}

/// The apps `rule` counts as opening `mime`.
fn openers(mime: &str, rule: Rule) -> Vec<gio::AppInfo> {
    match rule {
        Rule::Listed => gio::AppInfo::recommended_for_type(mime),
        Rule::All => gio::AppInfo::all_for_type(mime),
        Rule::Opens => {
            let mut apps = gio::AppInfo::all_for_type(mime);
            if mime.starts_with("text/") {
                apps.extend(gio::AppInfo::all_for_type("text/plain"));
            }
            apps
        }
    }
}

/// The types the app `id` gets when it is chosen: always the first.
fn types_for<'a>(types: &'a [String], rule: Rule, id: &str) -> Vec<&'a str> {
    let opens = |mime: &str| {
        let mut apps = openers(mime, rule).into_iter();
        apps.any(|app| app.id().as_deref() == Some(id))
    };
    let types = types.iter().map(String::as_str).enumerate();
    types
        .filter(|(index, mime)| *index == 0 || rule == Rule::All || opens(mime))
        .map(|(_, mime)| mime)
        .collect()
}

/// Whether the app `id` is the default for all of `types`.
fn is_default(types: &[&str], id: &str) -> bool {
    types.iter().all(|t| default_id(t).as_deref() == Some(id))
}

/// Current defaults and candidate apps for `types`.
pub fn get(types: &[String], rule: Rule) -> Result<Details, String> {
    if !valid_types(types) {
        return Err("Choose a valid file type.".into());
    }
    let current: Vec<Option<AppRecord>> = types
        .iter()
        .map(|t| gio::AppInfo::default_for_type(t, false).and_then(|a| record(&a)))
        .collect();
    // Use the first type for choices; browsers often omit XHTML support.
    let mut apps: Vec<AppRecord> = Vec::new();
    let mut add = |app: AppRecord| {
        if !apps.iter().any(|a| a.id == app.id) {
            apps.push(app);
        }
    };
    let candidates = openers(&types[0], rule).into_iter();
    candidates
        .filter(|app| app.should_show())
        .filter_map(|app| record(&app))
        .for_each(&mut add);
    let mut names: Vec<String> = Vec::new();
    for (index, app) in current.iter().enumerate() {
        let name = match app {
            // One that only has some rarer type is no choice for the rest.
            Some(app) => {
                if index == 0 || rule == Rule::All {
                    add(app.clone());
                }
                app.name.as_str()
            }
            // Of many types, some may well have no app.
            None if index > 0 && rule != Rule::All => continue,
            None => "Not set",
        };
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    let selected = current.into_iter().next().flatten();
    let settled = selected
        .as_ref()
        .is_some_and(|app| is_default(&types_for(types, rule, &app.id), &app.id));
    Ok(Details {
        selected,
        settled,
        names,
        apps,
    })
}

/// Where GIO writes the user's associations.
fn mimeapps_path() -> PathBuf {
    glib::user_config_dir().join("mimeapps.list")
}

/// An error when GIO cannot parse the file at `path`: for a change it
/// would start over with an empty one and drop every other association.
fn check_parsable(path: &Path) -> Result<(), String> {
    match glib::KeyFile::new().load_from_file(path, glib::KeyFileFlags::NONE) {
        Err(err) if fs::metadata(path).is_ok_and(|m| m.len() > 0) => Err(format!(
            "Not changed, since other associations would be lost: {}: {}",
            path.display(),
            err.message()
        )),
        _ => Ok(()),
    }
}

/// The types in the file at `path` that are other names of `types`. GIO goes
/// by the first name in the file, so all of them need the same app.
fn saved_aliases(path: &Path, types: &[&str]) -> Vec<String> {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(path, glib::KeyFileFlags::NONE);
    let saved = file.keys("Default Applications");
    let saved = saved.iter().flat_map(|keys| keys.iter());
    let is_alias = |name: &str| {
        !types.contains(&name) && types.iter().any(|t| gio::content_type_equals(name, t))
    };
    saved
        .map(|key| key.to_string())
        .filter(|name| is_alias(name))
        .collect()
}

/// Makes `id` the default for those of `types` it gets by `rule`. On any failure,
/// including another association still winning afterwards, mimeapps.list
/// goes back to its previous bytes (or is removed if there was none).
pub fn set(types: &[String], rule: Rule, id: &str) -> Result<Details, String> {
    if !get(types, rule)?.apps.iter().any(|a| a.id == id) {
        return Err("Application is missing or does not support this file type.".into());
    }
    let Some(app) = gio::AppInfo::all()
        .into_iter()
        .find(|a| a.id().as_deref() == Some(id))
    else {
        return Err("Application is no longer installed.".into());
    };
    let path = mimeapps_path();
    transaction(&path, || {
        check_parsable(&path)?;
        let types_for = types_for(types, rule, id);
        let aliases = saved_aliases(&path, &types_for);
        let names = aliases.iter().map(String::as_str);
        for mime in types_for.iter().copied().chain(names) {
            app.set_as_default_for_type(mime)
                .map_err(|e| format!("Could not save association for {mime}: {e}"))?;
        }
        if !is_default(&types_for, id) {
            return Err("Another desktop association overrides this selection.".to_owned());
        }
        get(types, rule)
    })
}

/// Runs `change` on the file at `path` as one step: on failure the file
/// goes back to its bytes from before. One change at a time (a global
/// lock around snapshot, change, check and restore), so a failing change
/// never restores its snapshot over another one's successful write.
fn transaction<T>(path: &Path, change: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let before = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("{}: {err}", path.display())),
    };
    change().map_err(|err| match restore(path, before.as_deref()) {
        Ok(()) => err,
        Err(restore_err) => format!(
            "{err} Restoring {} also failed: {restore_err}",
            path.display()
        ),
    })
}

/// Puts mimeapps.list back the way it was: the old bytes, written
/// atomically, when they differ, or no file when there was none before.
fn restore(path: &Path, before: Option<&[u8]>) -> std::io::Result<()> {
    match before {
        Some(before) => {
            if path.exists() && fs::read(path)? != before {
                system::atomic_write(path, before)?;
            }
        }
        None => {
            if path.exists() {
                fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileType {
    pub mime: String,
    /// Human description, or the MIME type when there is none.
    pub name: String,
    /// Space-separated, sorted, such as ".htm .html".
    pub extensions: String,
}

impl FileType {
    /// Case-insensitive match on name, MIME type and extensions.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || format!("{} {} {}", self.name, self.mime, self.extensions)
                .to_lowercase()
                .contains(&query)
    }
}

/// Adds the `*.ext` globs of a `globs2` file (`weight:type:glob[:flags]`).
fn parse_globs(text: &str, extensions: &mut HashMap<String, BTreeSet<String>>) {
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut fields = line.split(':');
        let (Some(_weight), Some(mime), Some(pattern)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if pattern.starts_with("*.") {
            extensions
                .entry(mime.to_owned())
                .or_default()
                .insert(pattern[1..].to_owned());
        }
    }
}

fn extensions() -> HashMap<String, BTreeSet<String>> {
    let mut extensions = HashMap::new();
    for root in system::data_dirs() {
        if let Ok(text) = fs::read_to_string(root.join("mime/globs2")) {
            parse_globs(&text, &mut extensions);
        }
    }
    extensions
}

/// Every registered file type, sorted by MIME type.
pub fn types() -> Vec<FileType> {
    let extensions = extensions();
    let mut mimes: Vec<String> = gio::content_types_get_registered()
        .into_iter()
        .map(String::from)
        .collect();
    mimes.sort();
    mimes.dedup();
    mimes
        .into_iter()
        .map(|mime| {
            let description = gio::content_type_get_description(&mime).to_string();
            let extensions = extensions
                .get(&mime)
                .map(|set| set.iter().cloned().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            FileType {
                name: if description.is_empty() {
                    mime.clone()
                } else {
                    description
                },
                mime,
                extensions,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs2_extensions() {
        let text = "# comment\n50:application/pdf:*.pdf\n50:text/html:*.html\n\
                    50:text/html:*.htm\n10:text/x-readme:README*\n\nbroken\n\
                    50:image/jpeg:*.jpg:cs\n";
        let mut map = HashMap::new();
        parse_globs(text, &mut map);
        let joined = |mime: &str| map[mime].iter().cloned().collect::<Vec<_>>().join(" ");
        assert_eq!(joined("application/pdf"), ".pdf");
        assert_eq!(joined("text/html"), ".htm .html");
        assert_eq!(joined("image/jpeg"), ".jpg");
        assert!(!map.contains_key("text/x-readme"));
    }

    /// Old bytes go back (atomically: no temporary file left), a file that
    /// was not there is removed, an unchanged one is not touched, and a
    /// missing one is not created.
    #[test]
    fn restore_puts_mimeapps_list_back() {
        let dir = system::scratch_dir("defaults-restore");
        let path = dir.join("mimeapps.list");
        fs::write(&path, b"changed").unwrap();
        restore(&path, Some(b"original")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "temporary file left"
        );

        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        restore(&path, Some(b"original")).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);

        restore(&path, None).unwrap();
        assert!(!path.exists());
        restore(&path, None).unwrap();
        restore(&path, Some(b"old")).unwrap();
        assert!(!path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Two changes at once: the failing one restores only its own write,
    /// never over the other's. Without the lock both snapshot "original"
    /// and the failure rolls the success back.
    #[test]
    fn concurrent_changes_never_undo_each_other() {
        let dir = system::scratch_dir("defaults-concurrent");
        let path = dir.join("mimeapps.list");
        fs::write(&path, b"original").unwrap();
        let started = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _ = transaction(&path, || {
                    started.wait();
                    fs::write(&path, b"failed").unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    Err::<(), _>("lost".to_owned())
                });
            });
            scope.spawn(|| {
                started.wait();
                transaction(&path, || {
                    fs::write(&path, b"kept").unwrap();
                    Ok(())
                })
                .unwrap();
            });
        });
        assert_eq!(fs::read(&path).unwrap(), b"kept");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Every role has its own types, so one never changes another's app.
    #[test]
    fn roles_share_no_type() {
        let roles = || ROLES.iter().flat_map(|(_, roles)| *roles);
        let mut seen = HashMap::new();
        for role in roles() {
            assert!(!role.types.is_empty(), "{}", role.name);
            for mime in role.types {
                assert!(mime.contains('/'), "{mime}");
                let other = seen.insert(*mime, role.name);
                assert_eq!(other, None, "{mime} is in {}, too", role.name);
            }
        }
        // `desktop-bridge --launch-role` goes by these.
        for (name, mime) in [
            ("Browser", "x-scheme-handler/http"),
            ("Email", "x-scheme-handler/mailto"),
            ("File manager", "inode/directory"),
            ("PDF documents", "application/pdf"),
            ("Text editor", "text/plain"),
        ] {
            let role = roles().find(|role| role.name == name).unwrap();
            assert_eq!(role.types[0], mime);
        }
    }

    #[test]
    fn file_type_search() {
        let t = FileType {
            mime: "application/pdf".into(),
            name: "PDF document".into(),
            extensions: ".pdf".into(),
        };
        assert!(t.matches("") && t.matches(" PDF ") && t.matches(".pdf") && t.matches("appl"));
        assert!(!t.matches("png"));
    }

    const CHILD: &str = "DEFAULTS_TEST_CHILD";

    fn desktop_file(dir: &Path, id: &str, name: &str, types: &str) {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=true %f\nMimeType={types}\n"
        );
        fs::write(dir.join(id), text).unwrap();
    }

    const A: &str = "hyprland-settings-test-a.desktop";
    const B: &str = "hyprland-settings-test-b.desktop";
    const VIEWER: &str = "hyprland-settings-test-viewer.desktop";

    /// `set` for real: GIO writes the association, the result is checked,
    /// and a losing write is rolled back. GLib reads the XDG folders once
    /// per process, so each case runs `child_set` in a child test process
    /// whose XDG folders all point into a scratch directory.
    #[test]
    fn set_writes_verifies_and_rolls_back_in_a_scratch_home() {
        if std::env::var_os(CHILD).is_some() {
            return;
        }
        for case in [
            "success",
            "empty",
            "unparsable",
            "override-existing",
            "override-new",
            "alias",
            "rules",
        ] {
            let dir = system::scratch_dir(&format!("defaults-{case}"));
            let apps = dir.join("data/applications");
            fs::create_dir_all(&apps).unwrap();
            fs::create_dir_all(dir.join("config")).unwrap();
            desktop_file(&apps, A, "Test A", "text/plain;");
            desktop_file(&apps, B, "Test B", "text/plain;image/png;image/gif;");
            desktop_file(&apps, VIEWER, "Viewer", "image/png;");
            fs::create_dir_all(dir.join("data/mime")).unwrap();
            fs::write(
                dir.join("data/mime/subclasses"),
                "text/x-python text/plain\n",
            )
            .unwrap();
            fs::write(dir.join("data/mime/aliases"), "text/x-old text/plain\n").unwrap();
            // GIO maps types to apps through this cache (what
            // update-desktop-database writes).
            fs::write(
                apps.join("mimeinfo.cache"),
                format!(
                    "[MIME Cache]\ntext/plain={A};{B};\nimage/png={B};{VIEWER};\nimage/gif={B};\n"
                ),
            )
            .unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "defaults::tests::child_set",
                    "--ignored",
                    "--test-threads=1",
                ])
                .env(CHILD, case)
                .env("XDG_CONFIG_HOME", dir.join("config"))
                .env("XDG_DATA_HOME", dir.join("data"))
                .env("XDG_CONFIG_DIRS", dir.join("sysconfig"))
                .env("XDG_DATA_DIRS", dir.join("sysdata"))
                .env("XDG_CURRENT_DESKTOP", "hyprlandsettingstest")
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{case}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    #[ignore = "run in a child process by set_writes_verifies_and_rolls_back_in_a_scratch_home"]
    fn child_set() {
        let case = std::env::var(CHILD).expect("only run as a child");
        let path = mimeapps_path();
        assert!(path.starts_with(std::env::var("XDG_CONFIG_HOME").unwrap()));
        let types = vec!["text/plain".to_owned()];
        let before = b"[Default Applications]\ntext/plain=hyprland-settings-test-b.desktop\n";
        if case.starts_with("override") {
            // The desktop-specific list wins over mimeapps.list, so the
            // write cannot take effect and must be undone.
            fs::write(
                path.with_file_name("hyprlandsettingstest-mimeapps.list"),
                "[Default Applications]\ntext/plain=hyprland-settings-test-b.desktop\n",
            )
            .unwrap();
        }
        // The stray line makes GIO start over with an empty file.
        let unparsable =
            "[Default Applications]\nimage/png=viewer.desktop\ntext/html: browser.desktop\n";
        match case.as_str() {
            "override-existing" => fs::write(&path, before).unwrap(),
            "empty" => fs::write(&path, "").unwrap(),
            "unparsable" => fs::write(&path, unparsable).unwrap(),
            // Another name of the type, which comes before the new entry.
            "alias" => fs::write(
                &path,
                format!("[Default Applications]\nimage/gif={B}\ntext/x-old={B}\n"),
            )
            .unwrap(),
            _ => {}
        }
        if case == "rules" {
            return child_rules();
        }
        let details = get(&types, Rule::All).unwrap();
        assert!(details.apps.iter().any(|a| a.id == A), "{details:?}");
        if case == "alias" {
            assert_eq!(details.selected.unwrap().id, B);
        }

        let result = set(&types, Rule::All, A);
        match case.as_str() {
            "success" | "empty" | "alias" => {
                let details = result.unwrap();
                assert!(details.settled);
                assert_eq!(details.selected.unwrap().id, A);
                assert_eq!(details.names, ["Test A"]);
                let written = fs::read_to_string(&path).unwrap();
                assert!(written.contains(&format!("text/plain={A}")), "{written}");
                if case == "alias" {
                    assert!(written.contains(&format!("text/x-old={A}")), "{written}");
                    assert!(written.contains(&format!("image/gif={B}")), "{written}");
                }
            }
            "unparsable" => {
                assert_eq!(fs::read_to_string(&path).unwrap(), unparsable);
                let err = result.unwrap_err();
                assert!(err.contains("mimeapps.list"), "{err}");
            }
            "override-existing" => {
                assert_eq!(
                    result.unwrap_err(),
                    "Another desktop association overrides this selection."
                );
                assert_eq!(fs::read(&path).unwrap(), before);
            }
            "override-new" => {
                assert!(result.is_err());
                assert!(!path.exists(), "mimeapps.list should be removed again");
            }
            other => panic!("unknown case {other}"),
        }
        assert_eq!(
            set(&types, Rule::All, "not-installed.desktop").unwrap_err(),
            "Application is missing or does not support this file type."
        );
    }

    /// Viewer lists PNG, B lists PNG and GIF, nothing lists SVG.
    fn child_rules() {
        let types = |types: &[&str]| types.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        let images = types(&["image/png", "image/gif", "image/svg+xml"]);
        let shown = |details: &Details| {
            let selected = details.selected.as_ref().unwrap().id.clone();
            (selected, details.settled, details.names.join(", "))
        };
        // A type without an app is no gap in a role of many types.
        let details = get(&images, Rule::Listed).unwrap();
        assert_eq!(shown(&details), (B.into(), true, "Test B".into()));
        let names: Vec<&str> = details.apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Test B", "Viewer"]);

        // Only the types it lists; GIF stays with the app that opens it.
        let details = set(&images, Rule::Listed, VIEWER).unwrap();
        assert_eq!(
            shown(&details),
            (VIEWER.into(), true, "Viewer, Test B".into())
        );
        // All of them, listed or not.
        let details = set(&images, Rule::All, VIEWER).unwrap();
        assert_eq!(shown(&details), (VIEWER.into(), true, "Viewer".into()));
        // B lists GIF, which has another app now: choosing B again must work.
        set(&images[..1], Rule::Listed, B).unwrap();
        let details = get(&images, Rule::Listed).unwrap();
        assert_eq!(shown(&details), (B.into(), false, "Test B, Viewer".into()));
        let details = set(&images, Rule::Listed, B).unwrap();
        assert_eq!(shown(&details), (B.into(), true, "Test B, Viewer".into()));
        assert_eq!(default_id("image/gif").as_deref(), Some(B));

        // A lists only plain text, the parent of Python; C++ is not registered.
        let code = types(&["text/plain", "text/x-python", "text/x-c++", "image/svg+xml"]);
        let named = |rule| types_for(&code, rule, A);
        assert_eq!(named(Rule::Listed), ["text/plain"]);
        assert_eq!(named(Rule::Opens), code[..3]);
        assert_eq!(named(Rule::All), code);
    }
}
