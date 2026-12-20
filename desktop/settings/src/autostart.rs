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
fn get(text: &str, key: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let (start, end) = group_bounds(&lines)?;
    lines[start + 1..end]
        .iter()
        .find(|l| line_key(l) == Some(key))
        .and_then(|l| l.split_once('='))
        .map(|(_, v)| v.trim().to_owned())
}

fn is_hidden(text: &str) -> bool {
    get(text, "Hidden").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// Sets `Hidden=` in the `[Desktop Entry]` group: the first `Hidden` line
/// is rewritten (later duplicates dropped), or one is added after the
/// group's last non-blank line. Every other line, including comments,
/// other groups, line endings and a missing final newline, is kept.
fn set_hidden(text: &str, hidden: bool) -> Result<String, String> {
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
fn is_plain_override(user: &str, system: &str) -> bool {
    without_hidden(user).trim_end() == without_hidden(system).trim_end()
}

/// The program an `Exec` value starts: its first word, without double
/// quotes. `None` when that cannot be told without a full parser.
fn exec_program(exec: &str) -> Option<String> {
    let exec = exec.trim_start();
    let program = match exec.strip_prefix('"') {
        Some(rest) => {
            let mut program = String::new();
            let mut chars = rest.chars();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => program.push(chars.next()?),
                    c => program.push(c),
                }
            }
            program
        }
        None => exec.split_whitespace().next()?.to_owned(),
    };
    let plain = !program.is_empty() && !program.contains(['\\', '%', '\'', '"', '=']);
    plain.then_some(program)
}

/// Whether systemd's generator would find `program`: an absolute path must
/// be executable; a bare name is looked up on `PATH` and in the usual bin
/// folders (the generator runs with the user manager's `PATH`, which may
/// differ from ours). Relative paths are not judged.
fn program_exists(program: &str) -> bool {
    if program.starts_with('/') {
        return system::is_executable(Path::new(program));
    }
    program.contains('/')
        || system::which(program).is_some()
        || ["/usr/local/bin", "/usr/bin", "/usr/local/sbin", "/usr/sbin"]
            .iter()
            .any(|dir| system::is_executable(&Path::new(dir).join(program)))
}

/// `X-systemd-skip=true`: the app starts through a systemd unit of its own
/// instead.
fn systemd_skip(text: &str) -> bool {
    get(text, "X-systemd-skip").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// Why an entry does not start in this session, if it does not. The first
/// checks are the ones that make systemd's xdg-autostart generator (262)
/// write no unit at all; `found` tells whether a program exists.
/// `X-GNOME-Autostart-Phase` is not one of them: the generator only adds
/// `NotShowIn=GNOME`, and skips the entry when `OnlyShowIn` is just GNOME,
/// which the `OnlyShowIn` check reports.
fn skip_reason(text: &str, desktops: &[String], found: impl Fn(&str) -> bool) -> Option<String> {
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
    if systemd_skip(text) {
        return Some("Skipped under systemd sessions".into());
    }
    match get(text, "Type") {
        Some(kind) if kind == "Application" => {}
        Some(kind) => return Some(format!("Never starts: Type={kind} is not supported")),
        None => return Some("Never starts: no Type=Application".into()),
    }
    let Some(exec) = get(text, "Exec").filter(|e| !e.is_empty()) else {
        return Some("Never starts: no Exec line".into());
    };
    if let Some(try_exec) = get(text, "TryExec").filter(|t| !t.is_empty())
        && !found(&try_exec)
    {
        return Some(format!(
            "Never starts: {try_exec} (TryExec) is not installed"
        ));
    }
    if let Some(program) = exec_program(&exec)
        && !found(&program)
    {
        return Some(format!("Never starts: {program} is not installed"));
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
                skip: skip_reason(&text, desktops, program_exists),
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

/// Writes the user's entry. A symlink there (to an app's own desktop file,
/// say) is replaced by a regular file: `Hidden=true` written through it
/// would hide the app from the launcher too, or fail on a root-owned file.
fn write(path: &Path, text: &str) -> Result<(), String> {
    system::atomic_replace(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The file's text, `None` when it does not exist.
fn read_if_present(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
}

/// Turns an entry on or off by writing (or removing) the user's file. The
/// user's file is read again here, not taken from `entry`: the list may
/// predate the last change. Nothing is written when the entry already is
/// in that state.
pub fn set_enabled(entry: &Entry, user_dir: &Path, enabled: bool) -> Result<(), String> {
    set_enabled_at(&entry.id, entry.system.as_deref(), user_dir, enabled)
}

/// What turning an entry on or off does to the user's file.
enum Change {
    /// Already in that state.
    Nothing,
    /// Remove the user's override, so the system entry shows through.
    Remove,
    Write(String),
}

/// The change that turns the entry `id` (system file `system`) on or off,
/// and the entry's text afterwards.
fn plan(
    id: &str,
    system: Option<&Path>,
    user_dir: &Path,
    enabled: bool,
) -> Result<(Change, String), String> {
    let user_text = read_if_present(&user_dir.join(id))?;
    let system_text = system.map(read).transpose()?;
    if let (Some(user), Some(system)) = (&user_text, &system_text)
        && is_plain_override(user, system)
        && is_hidden(system) != enabled
    {
        // Only an override: removing it gives the system entry's state.
        return Ok((Change::Remove, system.clone()));
    }
    let source = user_text
        .or(system_text)
        .ok_or_else(|| format!("{id} has no file"))?;
    if is_hidden(&source) != enabled {
        return Ok((Change::Nothing, source));
    }
    let text = set_hidden(&source, !enabled)?;
    Ok((Change::Write(text.clone()), text))
}

fn apply(target: &Path, change: Change) -> Result<(), String> {
    match change {
        Change::Nothing => Ok(()),
        Change::Remove => fs::remove_file(target).map_err(|e| format!("{}: {e}", target.display())),
        Change::Write(text) => write(target, &text),
    }
}

/// `set_enabled` for the entry `id`, whose system file is `system`.
fn set_enabled_at(
    id: &str,
    system: Option<&Path>,
    user_dir: &Path,
    enabled: bool,
) -> Result<(), String> {
    let (change, _) = plan(id, system, user_dir, enabled)?;
    apply(&user_dir.join(id), change)
}

/// Deletes a user-only entry.
pub fn remove(entry: &Entry, user_dir: &Path) -> Result<(), String> {
    if entry.system.is_some() || entry.user.is_none() {
        return Err(format!("{} is not a user entry", entry.id));
    }
    let path = user_dir.join(&entry.id);
    fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
}

/// `text` with `Hidden=false` if it was hidden.
fn shown(text: String) -> Result<String, String> {
    if is_hidden(&text) {
        set_hidden(&text, false)
    } else {
        Ok(text)
    }
}

/// What "Add" did.
#[derive(Debug, PartialEq)]
pub struct Added {
    /// The entry's file name.
    pub id: String,
    /// Why the entry, now on, still does not start here, if it does not.
    pub skip: Option<String>,
}

/// Turns an app on at login. An app with a system autostart entry of the
/// same name gets that entry turned on, as its switch does: an override
/// the user made to turn it off is removed, not replaced by a copy.
/// If that entry does not start here (`OnlyShowIn=GNOME`, say), the
/// app's own desktop file is copied in its place instead, when that copy
/// does start and replaces nothing but such an override; an entry with
/// `X-systemd-skip` is left alone (the app has a systemd unit, a copy
/// would start it twice). Without a system entry the app's desktop file
/// is copied (shown even if it was hidden). `desktops` is
/// `$XDG_CURRENT_DESKTOP` split at `:`.
pub fn add(
    source: &Path,
    user_dir: &Path,
    system_dirs: &[PathBuf],
    desktops: &[String],
) -> Result<Added, String> {
    add_with(source, user_dir, system_dirs, desktops, program_exists)
}

/// `add`; `found` tells whether a program is installed.
fn add_with(
    source: &Path,
    user_dir: &Path,
    system_dirs: &[PathBuf],
    desktops: &[String],
    found: impl Fn(&str) -> bool + Copy,
) -> Result<Added, String> {
    let id = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| n.ends_with(".desktop"))
        .ok_or_else(|| format!("{} is not a desktop file", source.display()))?
        .to_owned();
    let skip = |text: &str| skip_reason(text, desktops, found);
    let target = user_dir.join(&id);
    // The first folder wins, as in `scan`.
    let Some(system) = system_dirs
        .iter()
        .map(|dir| dir.join(&id))
        .find(|path| path.is_file())
    else {
        let text = shown(read(if target.exists() { &target } else { source })?)?;
        write(&target, &text)?;
        return Ok(Added {
            skip: skip(&text),
            id,
        });
    };
    let (change, after) = plan(&id, Some(&system), user_dir, true)?;
    let reason = skip(&after);
    if reason.is_some() && !systemd_skip(&after) {
        let system_text = read(&system)?;
        let replaceable =
            read_if_present(&target)?.is_none_or(|user| is_plain_override(&user, &system_text));
        if replaceable {
            let copy = shown(read(source)?)?;
            if skip(&copy).is_none() {
                write(&target, &copy)?;
                return Ok(Added { id, skip: None });
            }
        }
    }
    apply(&target, change)?;
    Ok(Added { id, skip: reason })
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
    system::data_dirs()
        .into_iter()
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
        let installed = |program: &str| matches!(program, "nextcloud" | "/usr/bin/app" | "app");
        let reason = |extra: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nExec=app --x\n{extra}");
            skip_reason(&text, &desktops, installed)
        };
        assert_eq!(
            reason("OnlyShowIn=GNOME;Unity;\n").as_deref(),
            Some("Only starts in GNOME, Unity")
        );
        assert_eq!(reason("OnlyShowIn=Hyprland;\n"), None);
        assert!(reason("NotShowIn=hyprland;\n").is_some());
        assert!(reason("X-systemd-skip=true\n").is_some());
        // systemd 262 starts phase entries outside GNOME.
        assert_eq!(reason("X-GNOME-Autostart-Phase=Applications\n"), None);
        assert_eq!(skip_reason(ENTRY, &desktops, installed), None);
    }

    /// Entries systemd's xdg-autostart generator writes no unit for
    /// (checked by running it on scratch files).
    #[test]
    fn entries_that_never_start() {
        let installed = |program: &str| matches!(program, "app" | "/usr/bin/app");
        let reason = |text: &str| skip_reason(text, &[], installed);
        let app = "[Desktop Entry]\nType=Application\nExec=app\n";
        assert_eq!(reason(app), None);
        assert_eq!(
            reason(&format!("{app}TryExec=missing-tool\n")).as_deref(),
            Some("Never starts: missing-tool (TryExec) is not installed")
        );
        assert_eq!(reason(&format!("{app}TryExec=/usr/bin/app\n")), None);
        assert_eq!(
            reason("[Desktop Entry]\nType=Application\nExec=\"/opt/my app/run\" %u\n").as_deref(),
            Some("Never starts: /opt/my app/run is not installed")
        );
        assert_eq!(
            reason("[Desktop Entry]\nType=Link\nExec=app\n").as_deref(),
            Some("Never starts: Type=Link is not supported")
        );
        assert!(reason("[Desktop Entry]\nExec=app\n").is_some());
        assert_eq!(
            reason("[Desktop Entry]\nType=Application\n").as_deref(),
            Some("Never starts: no Exec line")
        );
    }

    #[test]
    fn exec_programs() {
        assert_eq!(
            exec_program("nextcloud --background").as_deref(),
            Some("nextcloud")
        );
        assert_eq!(
            exec_program("\"/opt/my app/run\" %u").as_deref(),
            Some("/opt/my app/run")
        );
        // Not judged: escaped quotes, unterminated quotes, field codes,
        // assignments.
        assert_eq!(exec_program("\"/opt/a \\\"b\\\"/run\" %f"), None);
        assert_eq!(exec_program("\"/opt/a"), None);
        assert_eq!(exec_program("%f"), None);
        assert_eq!(exec_program("FOO=1 app"), None);
        assert_eq!(exec_program("   "), None);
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

    /// Off then on again before the list re-reads: the second change sees
    /// the override on disk and removes it, instead of acting on the old
    /// entry (no user file) and writing a `Hidden=false` copy.
    #[test]
    fn toggling_twice_with_a_stale_entry_removes_the_override() {
        let dir = scratch("stale");
        let (user, system) = (dir.join("user"), dir.join("system"));
        fs::write(system.join("applet.desktop"), ENTRY).unwrap();
        let stale = scan(&user, std::slice::from_ref(&system), &[])
            .into_iter()
            .next()
            .unwrap();
        assert!(stale.enabled && stale.user.is_none());
        set_enabled(&stale, &user, false).unwrap();
        assert!(user.join("applet.desktop").exists());
        set_enabled(&stale, &user, true).unwrap();
        assert!(!user.join("applet.desktop").exists());
        // Already on: nothing is written.
        set_enabled(&stale, &user, true).unwrap();
        assert!(!user.join("applet.desktop").exists());

        // A system entry that is off by default: on writes a copy, off
        // removes it again.
        fs::write(
            system.join("applet.desktop"),
            set_hidden(ENTRY, true).unwrap(),
        )
        .unwrap();
        set_enabled(&stale, &user, true).unwrap();
        assert!(!is_hidden(
            &fs::read_to_string(user.join("applet.desktop")).unwrap()
        ));
        set_enabled(&stale, &user, false).unwrap();
        assert!(!user.join("applet.desktop").exists());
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
        fs::write(
            &source,
            "[Desktop Entry]\nType=Application\nExec=app\nHidden=true\n",
        )
        .unwrap();
        let added = add_with(&source, &dir.join("user"), &[], &[], |_| true).unwrap();
        assert_eq!(
            added,
            Added {
                id: "app.desktop".into(),
                skip: None
            }
        );
        assert_eq!(
            fs::read_to_string(dir.join("user/app.desktop")).unwrap(),
            "[Desktop Entry]\nType=Application\nExec=app\nHidden=false\n"
        );
        // A copy that will not start here says why.
        let kde = dir.join("system/kde.desktop");
        fs::write(
            &kde,
            "[Desktop Entry]\nType=Application\nExec=app\nOnlyShowIn=KDE;\n",
        )
        .unwrap();
        let added = add_with(&kde, &dir.join("user"), &[], &["Hyprland".into()], |_| true);
        assert_eq!(added.unwrap().skip.as_deref(), Some("Only starts in KDE"));
        assert!(add(&dir.join("system/nope.txt"), &dir.join("user"), &[], &[]).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// "Add" for an app whose system entry does not start in this desktop
    /// copies the app's own desktop file in its place, so it starts.
    #[test]
    fn adding_an_app_whose_system_entry_does_not_start_here() {
        let dir = scratch("add-skip");
        let (user, system) = (dir.join("user"), dir.join("system"));
        let menu = dir.join("applications/applet.desktop");
        fs::create_dir_all(menu.parent().unwrap()).unwrap();
        // `sh`: installed, for the `scan` below.
        const APP: &str = "[Desktop Entry]\nType=Application\nName=Applet\nExec=sh\n";
        fs::write(&menu, APP).unwrap();
        let gnome = format!("{APP}OnlyShowIn=GNOME;\n");
        fs::write(system.join("applet.desktop"), &gnome).unwrap();
        let dirs = std::slice::from_ref(&system);
        let desktops = ["Hyprland".to_owned()];
        let add = |source: &Path| add_with(source, &user, dirs, &desktops, |_| true).unwrap();
        let entry = || scan(&user, dirs, &desktops).into_iter().next().unwrap();

        // Turned off before: the override gives way to the app's file.
        set_enabled(&entry(), &user, false).unwrap();
        assert_eq!(add(&menu).skip, None);
        assert_eq!(
            fs::read_to_string(user.join("applet.desktop")).unwrap(),
            APP
        );
        let now = entry();
        assert!(now.enabled && now.skip.is_none());

        // A file of the user's own is never replaced: turned on, with the
        // reason it still does not start.
        let custom = format!("{gnome}X-Mine=1\nHidden=true\n");
        fs::write(user.join("applet.desktop"), &custom).unwrap();
        assert_eq!(add(&menu).skip.as_deref(), Some("Only starts in GNOME"));
        let kept = fs::read_to_string(user.join("applet.desktop")).unwrap();
        assert_eq!(kept, set_hidden(&custom, false).unwrap());

        // The app's file does not start here either: the reason shows.
        fs::remove_file(user.join("applet.desktop")).unwrap();
        fs::write(&menu, &gnome).unwrap();
        assert_eq!(add(&menu).skip.as_deref(), Some("Only starts in GNOME"));
        assert!(!user.join("applet.desktop").exists());

        // X-systemd-skip: the app has its own unit; no second start.
        fs::write(&menu, APP).unwrap();
        fs::write(
            system.join("applet.desktop"),
            format!("{APP}X-systemd-skip=true\n"),
        )
        .unwrap();
        assert_eq!(
            add(&menu).skip.as_deref(),
            Some("Skipped under systemd sessions")
        );
        assert!(!user.join("applet.desktop").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A symlinked entry is replaced by a file of its own; its target
    /// (an app's desktop file, maybe root's) is never written.
    #[test]
    fn a_symlinked_entry_becomes_a_file() {
        let dir = scratch("link");
        let user = dir.join("user");
        let target = dir.join("system/app.desktop");
        fs::write(&target, ENTRY).unwrap();
        std::os::unix::fs::symlink(&target, user.join("app.desktop")).unwrap();
        let entry = scan(&user, &[], &[]).into_iter().next().unwrap();
        assert!(entry.enabled);
        set_enabled(&entry, &user, false).unwrap();
        let link = user.join("app.desktop");
        assert!(fs::symlink_metadata(&link).unwrap().is_file());
        assert_eq!(
            fs::read_to_string(&link).unwrap(),
            set_hidden(ENTRY, true).unwrap()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), ENTRY);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// "Add" on an app whose system entry the user turned off removes the
    /// override, like the switch, instead of writing a `Hidden=false` copy.
    #[test]
    fn adding_an_app_with_a_system_entry_turns_that_entry_on() {
        let dir = scratch("add-system");
        let (user, system) = (dir.join("user"), dir.join("system"));
        let menu = dir.join("applications");
        fs::create_dir_all(&menu).unwrap();
        fs::write(
            menu.join("applet.desktop"),
            "[Desktop Entry]\nName=Menu copy\n",
        )
        .unwrap();
        fs::write(system.join("applet.desktop"), ENTRY).unwrap();
        let dirs = std::slice::from_ref(&system);
        let entry = scan(&user, dirs, &[]).into_iter().next().unwrap();
        set_enabled(&entry, &user, false).unwrap();
        assert!(user.join("applet.desktop").exists());
        let add = || add_with(&menu.join("applet.desktop"), &user, dirs, &[], |_| true);

        assert_eq!(
            add().unwrap(),
            Added {
                id: "applet.desktop".into(),
                skip: None
            }
        );
        assert!(!user.join("applet.desktop").exists());
        assert!(scan(&user, dirs, &[])[0].enabled);
        // Already on: nothing is written, the menu file is not copied.
        add().unwrap();
        assert!(!user.join("applet.desktop").exists());

        // A system entry that ships turned off: its own text is copied on.
        fs::write(
            system.join("applet.desktop"),
            set_hidden(ENTRY, true).unwrap(),
        )
        .unwrap();
        add().unwrap();
        assert_eq!(
            fs::read_to_string(user.join("applet.desktop")).unwrap(),
            set_hidden(ENTRY, false).unwrap()
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
