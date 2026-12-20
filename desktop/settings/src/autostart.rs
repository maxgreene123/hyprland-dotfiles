//! Startup apps: XDG autostart entries in `$XDG_CONFIG_HOME/autostart`
//! (default `~/.config/autostart`) and the system folders
//! (`/etc/xdg/autostart`).
//! A system entry is turned off by a same-named user file with
//! `Hidden=true`, as the XDG autostart spec says; uwsm starts the entries
//! through systemd's xdg-autostart generator at login.
//!
//! The text edits are pure and keep every other line byte for byte; the
//! file functions block, so call them from a worker thread.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use gtk::gio;
use gtk::prelude::*;

use crate::system;

const GROUP: &str = "[Desktop Entry]";

/// Line ranges of the `[Desktop Entry]` group: the header index and the
/// index one past its last line.
fn group_bounds(lines: &[&str]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| l.trim() == GROUP)?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);
    Some((start, end))
}

/// The key of a `key=value` line, without a locale suffix check: `Name`
/// and `Name[de]` are different keys.
fn line_key(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return None;
    }
    Some(trimmed.split_once('=')?.0.trim_end())
}

/// The unlocalised value of `key` in the `[Desktop Entry]` group.
pub fn get(text: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let (start, end) = group_bounds(&lines)?;
    lines[start + 1..end]
        .iter()
        .find(|l| line_key(l) == Some(key))
        .and_then(|l| l.split_once('='))
        .map(|(_, v)| v.trim().to_owned())
}

pub fn is_hidden(text: &str) -> bool {
    get(text, "Hidden").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// Sets `Hidden=` in the `[Desktop Entry]` group: the first `Hidden` line
/// is rewritten (later duplicates dropped), or one is added after the
/// group's last non-blank line. Every other line, including comments,
/// other groups, line endings and a missing final newline, is kept.
pub fn set_hidden(text: &str, hidden: bool) -> Result<String, String> {
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let bare: Vec<&str> = lines
        .iter()
        .map(|l| l.trim_end_matches(['\n', '\r']))
        .collect();
    let (start, end) = group_bounds(&bare).ok_or("no [Desktop Entry] group")?;
    let value = format!("Hidden={hidden}");
    let ending = |line: &str| {
        if line.ends_with("\r\n") {
            "\r\n"
        } else if line.ends_with('\n') {
            "\n"
        } else {
            ""
        }
    };
    let found: Vec<usize> = (start + 1..end)
        .filter(|&i| line_key(bare[i]) == Some("Hidden"))
        .collect();
    let mut out = String::with_capacity(text.len() + 16);
    if let Some((&first, rest)) = found.split_first() {
        for (i, line) in lines.iter().enumerate() {
            if i == first {
                out.push_str(&value);
                out.push_str(ending(line));
            } else if !rest.contains(&i) {
                out.push_str(line);
            }
        }
        return Ok(out);
    }
    // Insert after the last non-blank line of the group.
    let after = (start..end)
        .rev()
        .find(|&i| !bare[i].trim().is_empty())
        .unwrap_or(start);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let owned;
    if ending(lines[after]).is_empty() {
        owned = format!("{}{newline}", lines[after]);
        lines[after] = &owned;
    }
    for (i, line) in lines.iter().enumerate() {
        out.push_str(line);
        if i == after {
            out.push_str(&value);
            if i + 1 < lines.len() || text.ends_with('\n') {
                out.push_str(newline);
            }
        }
    }
    Ok(out)
}

/// Drops the `Hidden` lines of the `[Desktop Entry]` group.
fn without_hidden(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let bare: Vec<&str> = lines
        .iter()
        .map(|l| l.trim_end_matches(['\n', '\r']))
        .collect();
    let Some((start, end)) = group_bounds(&bare) else {
        return text.to_owned();
    };
    lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !((start + 1..end).contains(i) && line_key(bare[*i]) == Some("Hidden")))
        .map(|(_, l)| *l)
        .collect()
}

/// True when a user file differs from the system file only in `Hidden`,
/// so deleting it restores the system entry.
pub fn is_plain_override(user: &str, system: &str) -> bool {
    without_hidden(user).trim_end() == without_hidden(system).trim_end()
}

/// Why an entry does not start in this session, if it does not.
pub fn skip_reason(text: &str, desktops: &[String]) -> Option<String> {
    let list = |key: &str| -> Option<Vec<String>> {
        get(text, key).map(|v| {
            v.split(';')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
    };
    let ours = |names: &[String]| {
        names
            .iter()
            .any(|n| desktops.iter().any(|d| d.eq_ignore_ascii_case(n)))
    };
    if get(text, "X-systemd-skip").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        return Some("Skipped under systemd sessions".into());
    }
    if let Some(only) = list("OnlyShowIn")
        && !ours(&only)
    {
        return Some(format!("Only starts in {}", only.join(", ")));
    }
    if let Some(not) = list("NotShowIn")
        && ours(&not)
    {
        return Some("Does not start in this desktop".into());
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// File name, such as `nextcloud.desktop`.
    pub id: String,
    pub name: String,
    pub comment: String,
    pub icon: String,
    /// The user's file, if there is one (it wins over the system one).
    pub user: Option<PathBuf>,
    pub system: Option<PathBuf>,
    pub enabled: bool,
    pub skip: Option<String>,
}

fn desktop_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            (name.ends_with(".desktop") && e.path().is_file()).then(|| (name, e.path()))
        })
        .collect()
}

/// Every entry, the user's file shadowing a system one of the same name.
/// `desktops` is `$XDG_CURRENT_DESKTOP` split at `:`.
pub fn scan(user_dir: &Path, system_dirs: &[PathBuf], desktops: &[String]) -> Vec<Entry> {
    let mut system: BTreeMap<String, PathBuf> = BTreeMap::new();
    for dir in system_dirs {
        for (id, path) in desktop_files(dir) {
            system.entry(id).or_insert(path); // the first folder wins
        }
    }
    let user: BTreeMap<String, PathBuf> = desktop_files(user_dir).into_iter().collect();
    let mut ids: Vec<&String> = system.keys().chain(user.keys()).collect();
    ids.sort();
    ids.dedup();
    let mut entries: Vec<Entry> = ids
        .into_iter()
        .filter_map(|id| {
            let user_path = user.get(id).cloned();
            let system_path = system.get(id).cloned();
            let text = fs::read_to_string(user_path.as_ref().or(system_path.as_ref())?).ok()?;
            let stem = id.trim_end_matches(".desktop").to_owned();
            Some(Entry {
                name: get(&text, "Name").unwrap_or(stem),
                comment: get(&text, "Comment").unwrap_or_default(),
                icon: get(&text, "Icon").unwrap_or_default(),
                enabled: !is_hidden(&text),
                skip: skip_reason(&text, desktops),
                id: id.clone(),
                user: user_path,
                system: system_path,
            })
        })
        .collect();
    entries.sort_by_key(|e| e.name.to_lowercase());
    entries
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    system::atomic_write(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Turns an entry on or off by writing (or removing) the user's file.
pub fn set_enabled(entry: &Entry, user_dir: &Path, enabled: bool) -> Result<(), String> {
    let target = user_dir.join(&entry.id);
    let user_text = entry.user.as_deref().map(read).transpose()?;
    let system_text = entry.system.as_deref().map(read).transpose()?;
    if enabled
        && let (Some(user), Some(system)) = (&user_text, &system_text)
        && is_plain_override(user, system)
        && !is_hidden(system)
    {
        // Only our override: removing it brings back the system entry.
        return fs::remove_file(&target).map_err(|e| format!("{}: {e}", target.display()));
    }
    let source = user_text
        .or(system_text)
        .ok_or_else(|| format!("{} has no file", entry.id))?;
    write(&target, &set_hidden(&source, !enabled)?)
}

/// Deletes a user-only entry.
pub fn remove(entry: &Entry, user_dir: &Path) -> Result<(), String> {
    if entry.system.is_some() || entry.user.is_none() {
        return Err(format!("{} is not a user entry", entry.id));
    }
    let path = user_dir.join(&entry.id);
    fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Copies an app's desktop file into the autostart folder (shown even if
/// it was hidden). Returns the entry's file name.
pub fn add(source: &Path, user_dir: &Path) -> Result<String, String> {
    let id = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| n.ends_with(".desktop"))
        .ok_or_else(|| format!("{} is not a desktop file", source.display()))?
        .to_owned();
    let target = user_dir.join(&id);
    let text = read(if target.exists() { &target } else { source })?;
    let text = if is_hidden(&text) {
        set_hidden(&text, false)?
    } else {
        text
    };
    write(&target, &text)?;
    Ok(id)
}

/// An installed app the "Add" dialog offers.
#[derive(Debug, Clone)]
pub struct App {
    pub name: String,
    /// Serialized `GIcon`, may be empty.
    pub icon: String,
    pub path: PathBuf,
}

/// `applications` folders in XDG data order (user first).
fn application_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| system::home_dir().join(".local/share"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(data_home)
        .chain(
            data_dirs
                .split(':')
                .filter(|d| d.starts_with('/'))
                .map(PathBuf::from),
        )
        .map(|d| d.join("applications"))
        .collect()
}

/// The file behind a desktop file id. Ids name files in subfolders with
/// `-` for `/` (`kde-foo.desktop` may be `kde/foo.desktop`).
fn desktop_file_for(id: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut candidates = vec![id.to_owned()];
    for (i, _) in id.match_indices('-') {
        candidates.push(format!("{}/{}", &id[..i], &id[i + 1..]));
    }
    dirs.iter()
        .flat_map(|dir| candidates.iter().map(move |c| dir.join(c)))
        .find(|path| path.is_file())
}

/// Installed apps that appear in menus, by name. GIO objects stay in this
/// (worker) thread.
pub fn installed_apps() -> Vec<App> {
    let dirs = application_dirs();
    let mut apps: Vec<App> = gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter_map(|app| {
            let id = app.id()?;
            Some(App {
                name: app.display_name().to_string(),
                icon: app
                    .icon()
                    .and_then(|icon| IconExt::to_string(&icon))
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                path: desktop_file_for(&id, &dirs)?,
            })
        })
        .collect();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// `$XDG_CURRENT_DESKTOP` as a list.
pub fn current_desktops() -> Vec<String> {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = "\
[Desktop Entry]
# A comment that must survive
Type=Application
Name=Nextcloud
Name[de]=Nextcloud Desktop
Exec=nextcloud --background
X-GNOME-Autostart-Delay=10

[Desktop Action quit]
Name=Quit
Hidden=keep-me
";

    #[test]
    fn hiding_adds_one_line_and_keeps_the_rest() {
        let hidden = set_hidden(ENTRY, true).unwrap();
        assert_eq!(
            hidden,
            ENTRY.replace(
                "X-GNOME-Autostart-Delay=10\n",
                "X-GNOME-Autostart-Delay=10\nHidden=true\n"
            )
        );
        assert!(is_hidden(&hidden));
        // Another group's Hidden is not ours.
        assert!(!is_hidden(ENTRY));
        assert!(hidden.ends_with("Hidden=keep-me\n"));
    }

    #[test]
    fn showing_rewrites_the_existing_line() {
        let hidden = set_hidden(ENTRY, true).unwrap();
        let shown = set_hidden(&hidden, false).unwrap();
        assert_eq!(shown, hidden.replace("Hidden=true\n", "Hidden=false\n"));
        assert!(!is_hidden(&shown));
        // Rewriting keeps the position and drops duplicates.
        let dup = "[Desktop Entry]\nHidden = false\nName=A\nHidden=true\n";
        assert_eq!(
            set_hidden(dup, true).unwrap(),
            "[Desktop Entry]\nHidden=true\nName=A\n"
        );
    }

    #[test]
    fn keeps_crlf_and_a_missing_final_newline() {
        let crlf = "[Desktop Entry]\r\nName=A\r\nExec=a\r\n";
        assert_eq!(
            set_hidden(crlf, true).unwrap(),
            "[Desktop Entry]\r\nName=A\r\nExec=a\r\nHidden=true\r\n"
        );
        let bare = "[Desktop Entry]\nName=A\nExec=a";
        assert_eq!(
            set_hidden(bare, true).unwrap(),
            "[Desktop Entry]\nName=A\nExec=a\nHidden=true"
        );
        let before_group = "# top\n[Desktop Entry]\nName=A\n\n[Other]\nX=1";
        assert_eq!(
            set_hidden(before_group, true).unwrap(),
            "# top\n[Desktop Entry]\nName=A\nHidden=true\n\n[Other]\nX=1"
        );
        assert!(set_hidden("Name=A\n", true).is_err());
    }

    #[test]
    fn override_detection() {
        let hidden = set_hidden(ENTRY, true).unwrap();
        assert!(is_plain_override(&hidden, ENTRY));
        let edited = hidden.replace("--background", "--quiet");
        assert!(!is_plain_override(&edited, ENTRY));
    }

    #[test]
    fn skip_reasons() {
        let desktops = vec!["Hyprland".to_owned()];
        let gnome = "[Desktop Entry]\nOnlyShowIn=GNOME;Unity;\n";
        assert_eq!(
            skip_reason(gnome, &desktops).as_deref(),
            Some("Only starts in GNOME, Unity")
        );
        assert_eq!(
            skip_reason("[Desktop Entry]\nOnlyShowIn=Hyprland;\n", &desktops),
            None
        );
        assert!(skip_reason("[Desktop Entry]\nNotShowIn=hyprland;\n", &desktops).is_some());
        assert!(skip_reason("[Desktop Entry]\nX-systemd-skip=true\n", &desktops).is_some());
        assert_eq!(skip_reason(ENTRY, &desktops), None);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hyprland-settings-autostart-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("user")).unwrap();
        fs::create_dir_all(dir.join("system")).unwrap();
        dir
    }

    #[test]
    fn disabling_a_system_entry_writes_an_override_and_enabling_removes_it() {
        let dir = scratch("system");
        let (user, system) = (dir.join("user"), dir.join("system"));
        fs::write(system.join("applet.desktop"), ENTRY).unwrap();
        let find = || {
            scan(&user, std::slice::from_ref(&system), &["Hyprland".into()])
                .into_iter()
                .find(|e| e.id == "applet.desktop")
                .unwrap()
        };
        let entry = find();
        assert!(entry.enabled && entry.user.is_none());
        set_enabled(&entry, &user, false).unwrap();
        let written = fs::read_to_string(user.join("applet.desktop")).unwrap();
        assert_eq!(written, set_hidden(ENTRY, true).unwrap());
        let entry = find();
        assert!(!entry.enabled && entry.user.is_some());
        set_enabled(&entry, &user, true).unwrap();
        assert!(!user.join("applet.desktop").exists());
        assert_eq!(
            fs::read_to_string(system.join("applet.desktop")).unwrap(),
            ENTRY
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn user_entries_toggle_in_place_and_can_be_removed() {
        let dir = scratch("user");
        let (user, system) = (dir.join("user"), dir.join("system"));
        fs::write(user.join("mine.desktop"), ENTRY).unwrap();
        let entries = scan(&user, &[system], &[]);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!((entry.name.as_str(), entry.enabled), ("Nextcloud", true));
        set_enabled(entry, &user, false).unwrap();
        set_enabled(entry, &user, true).unwrap();
        assert_eq!(
            fs::read_to_string(user.join("mine.desktop")).unwrap(),
            set_hidden(ENTRY, false).unwrap()
        );
        remove(entry, &user).unwrap();
        assert!(!user.join("mine.desktop").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn desktop_ids_map_to_subfolders() {
        let dir = scratch("ids");
        let apps = dir.join("system");
        fs::create_dir_all(apps.join("kde")).unwrap();
        fs::write(apps.join("kde/foo.desktop"), "[Desktop Entry]\n").unwrap();
        fs::write(apps.join("plain.desktop"), "[Desktop Entry]\n").unwrap();
        let dirs = [dir.join("user"), apps.clone()];
        assert_eq!(
            desktop_file_for("kde-foo.desktop", &dirs),
            Some(apps.join("kde/foo.desktop"))
        );
        assert_eq!(
            desktop_file_for("plain.desktop", &dirs),
            Some(apps.join("plain.desktop"))
        );
        assert_eq!(desktop_file_for("none.desktop", &dirs), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn adding_copies_the_desktop_file() {
        let dir = scratch("add");
        let source = dir.join("system/app.desktop");
        fs::write(&source, "[Desktop Entry]\nName=App\nHidden=true\n").unwrap();
        let id = add(&source, &dir.join("user")).unwrap();
        assert_eq!(id, "app.desktop");
        assert_eq!(
            fs::read_to_string(dir.join("user/app.desktop")).unwrap(),
            "[Desktop Entry]\nName=App\nHidden=false\n"
        );
        assert!(add(&dir.join("system/nope.txt"), &dir.join("user")).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
