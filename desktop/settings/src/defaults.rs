//! Default applications through GIO. Port of the `Defaults` class in
//! desktop/quickshell/scripts/desktop_bridge.py: the five roles, every
//! registered file type with its extensions (from `mime/globs2`), the
//! candidate apps for a set of types, and setting one app as the default
//! for all of them, verified and rolled back on failure.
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

pub struct Role {
    pub name: &'static str,
    pub types: &'static [&'static str],
}

/// The roles on the page; `--launch-role` in the bridge uses the first
/// type of each.
pub const ROLES: [Role; 5] = [
    Role {
        name: "Browser",
        types: &[
            "x-scheme-handler/http",
            "x-scheme-handler/https",
            "text/html",
            "application/xhtml+xml",
        ],
    },
    Role {
        name: "Email",
        types: &["x-scheme-handler/mailto"],
    },
    Role {
        name: "File manager",
        types: &["inode/directory"],
    },
    Role {
        name: "PDF documents",
        types: &["application/pdf"],
    },
    Role {
        name: "Text editor",
        types: &["text/plain"],
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRecord {
    /// Desktop file id, such as `firefox.desktop`.
    pub id: String,
    pub name: String,
    /// Serialized `GIcon` (`Icon::for_string` reads it back); may be empty.
    pub icon: String,
}

fn record(app: &gio::AppInfo) -> Option<AppRecord> {
    Some(AppRecord {
        id: app.id()?.to_string(),
        name: app.display_name().to_string(),
        icon: app
            .icon()
            .and_then(|icon| IconExt::to_string(&icon))
            .map(|s| s.to_string())
            .unwrap_or_default(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    /// The default app for each of the types asked for, in the same order.
    pub current: Vec<Option<AppRecord>>,
    /// Candidates, sorted by name.
    pub apps: Vec<AppRecord>,
}

impl Details {
    /// The default of the first type, which a chooser shows as selected.
    pub fn selected(&self) -> Option<&AppRecord> {
        self.current.first()?.as_ref()
    }

    /// The distinct default names, "Not set" for a type without one.
    pub fn current_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for app in &self.current {
            let name = app.as_ref().map_or("Not set", |a| a.name.as_str());
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
        names
    }

    /// True when `id` is already the default for every type.
    pub fn is_default_everywhere(&self, id: &str) -> bool {
        self.current
            .iter()
            .all(|app| app.as_ref().is_some_and(|a| a.id == id))
    }
}

fn valid_types(types: &[String]) -> bool {
    !types.is_empty() && types.iter().all(|t| t.contains('/'))
}

/// Current defaults and candidate apps for `types`.
pub fn get(types: &[String]) -> Result<Details, String> {
    if !valid_types(types) {
        return Err("Choose a valid file type.".into());
    }
    let current = types
        .iter()
        .map(|t| gio::AppInfo::default_for_type(t, false).and_then(|a| record(&a)))
        .collect::<Vec<_>>();
    // Use the first type for choices; browsers often omit XHTML support.
    let mut apps: Vec<AppRecord> = Vec::new();
    let mut add = |app: AppRecord| match apps.iter_mut().find(|a| a.id == app.id) {
        Some(existing) => *existing = app,
        None => apps.push(app),
    };
    for app in gio::AppInfo::all_for_type(&types[0]) {
        if app.should_show()
            && let Some(app) = record(&app)
        {
            add(app);
        }
    }
    for app in current.iter().flatten() {
        add(app.clone());
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    Ok(Details { current, apps })
}

/// Where GIO writes the user's associations.
fn mimeapps_path() -> PathBuf {
    glib::user_config_dir().join("mimeapps.list")
}

/// Makes `id` the default for every one of `types`. On any failure,
/// including another association still winning afterwards, mimeapps.list
/// goes back to its previous bytes (or is removed if there was none).
pub fn set(types: &[String], id: &str) -> Result<Details, String> {
    if !get(types)?.apps.iter().any(|a| a.id == id) {
        return Err("Application is missing or does not support this file type.".into());
    }
    let Some(app) = gio::AppInfo::all()
        .into_iter()
        .find(|a| a.id().as_deref() == Some(id))
    else {
        return Err("Application is no longer installed.".into());
    };
    transaction(&mimeapps_path(), || {
        for mime in types {
            app.set_as_default_for_type(mime)
                .map_err(|e| format!("Could not save association for {mime}: {e}"))?;
        }
        let result = get(types)?;
        if !result.is_default_everywhere(id) {
            return Err("Another desktop association overrides this selection.".to_owned());
        }
        Ok(result)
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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hyprland-settings-defaults-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roles_match_the_bridge() {
        let names: Vec<_> = ROLES.iter().map(|r| r.name).collect();
        assert_eq!(
            names,
            [
                "Browser",
                "Email",
                "File manager",
                "PDF documents",
                "Text editor"
            ]
        );
        assert_eq!(ROLES[0].types[0], "x-scheme-handler/http");
        assert!(
            ROLES
                .iter()
                .all(|r| r.types.iter().all(|t| t.contains('/')))
        );
    }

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

    #[test]
    fn get_rejects_invalid_types_before_touching_gio() {
        assert!(get(&[]).is_err());
        assert_eq!(
            get(&["text".into()]).unwrap_err(),
            "Choose a valid file type."
        );
    }

    #[test]
    fn restore_puts_old_bytes_back() {
        let dir = scratch("restore");
        let path = dir.join("mimeapps.list");
        fs::write(&path, b"changed").unwrap();
        restore(&path, Some(b"original")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "no temporary file left"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_removes_a_file_that_did_not_exist() {
        let dir = scratch("remove");
        let path = dir.join("mimeapps.list");
        fs::write(&path, b"created by the failed attempt").unwrap();
        restore(&path, None).unwrap();
        assert!(!path.exists());
        // Nothing to do when it still does not exist.
        restore(&path, None).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restore_leaves_identical_or_missing_files_alone() {
        let dir = scratch("same");
        let path = dir.join("mimeapps.list");
        fs::write(&path, b"same").unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        restore(&path, Some(b"same")).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
        fs::remove_file(&path).unwrap();
        restore(&path, Some(b"old")).unwrap(); // like the bridge: no file, no restore
        assert!(!path.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Two changes at once: the failing one restores only its own write,
    /// never over the other's. Without the lock both snapshot "original"
    /// and the failure rolls the success back.
    #[test]
    fn concurrent_changes_never_undo_each_other() {
        let dir = scratch("concurrent");
        let path = dir.join("mimeapps.list");
        for _ in 0..5 {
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
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn details_helpers() {
        let app = |id: &str, name: &str| AppRecord {
            id: id.into(),
            name: name.into(),
            icon: String::new(),
        };
        let details = Details {
            current: vec![
                Some(app("f.desktop", "Firefox")),
                None,
                Some(app("f.desktop", "Firefox")),
            ],
            apps: vec![app("f.desktop", "Firefox")],
        };
        assert_eq!(details.selected().unwrap().id, "f.desktop");
        assert_eq!(details.current_names(), ["Firefox", "Not set"]);
        assert!(!details.is_default_everywhere("f.desktop"));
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

    fn desktop_file(dir: &Path, id: &str, name: &str) {
        fs::write(
            dir.join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=true %f\nMimeType=text/plain;\n"
            ),
        )
        .unwrap();
    }

    /// `set` for real: GIO writes the association, the result is checked,
    /// and a losing write is rolled back. GLib reads the XDG folders once
    /// per process, so each case runs `child_set` in a child test process
    /// whose XDG folders all point into a scratch directory.
    #[test]
    fn set_writes_verifies_and_rolls_back_in_a_scratch_home() {
        if std::env::var_os(CHILD).is_some() {
            return;
        }
        for case in ["success", "override-existing", "override-new"] {
            let dir = scratch(case);
            let apps = dir.join("data/applications");
            fs::create_dir_all(&apps).unwrap();
            fs::create_dir_all(dir.join("config")).unwrap();
            desktop_file(&apps, "hyprland-settings-test-a.desktop", "Test A");
            desktop_file(&apps, "hyprland-settings-test-b.desktop", "Test B");
            // GIO maps types to apps through this cache (what
            // update-desktop-database writes).
            fs::write(
                apps.join("mimeinfo.cache"),
                "[MIME Cache]\ntext/plain=hyprland-settings-test-a.desktop;hyprland-settings-test-b.desktop;\n",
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
        if case == "override-existing" {
            fs::write(&path, before).unwrap();
        }
        let ids: Vec<String> = get(&types)
            .unwrap()
            .apps
            .into_iter()
            .map(|a| a.id)
            .collect();
        assert!(
            ids.contains(&"hyprland-settings-test-a.desktop".to_owned()),
            "{ids:?}"
        );

        let result = set(&types, "hyprland-settings-test-a.desktop");
        match case.as_str() {
            "success" => {
                let details = result.unwrap();
                assert!(details.is_default_everywhere("hyprland-settings-test-a.desktop"));
                let written = fs::read_to_string(&path).unwrap();
                assert!(
                    written.contains("text/plain=hyprland-settings-test-a.desktop"),
                    "{written}"
                );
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
            set(&types, "not-installed.desktop").unwrap_err(),
            "Application is missing or does not support this file type."
        );
    }
}
