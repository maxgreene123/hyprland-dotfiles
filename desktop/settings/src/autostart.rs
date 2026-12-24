//! Startup apps: XDG autostart entries in `$XDG_CONFIG_HOME/autostart`
//! (default `~/.config/autostart`) and the system folders
//! (`/etc/xdg/autostart`).
//! A system entry is turned off by a same-named user file with
//! `Hidden=true`, as the XDG autostart spec says; uwsm starts the entries
//! through systemd's xdg-autostart generator at login. That one also starts
//! files without the `.desktop` suffix; `foo` and `foo.desktop` are the same
//! entry for it.
//!
//! The text edits are pure and keep every other line byte for byte; the
//! file functions block, so call them from a worker thread.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use gtk::gio;
use gtk::prelude::*;

use crate::{defaults, system};

const GROUP: &str = "[Desktop Entry]";

/// A line as systemd reads it: one that ends in a backslash goes on in the
/// next, and comments and a byte order mark are left out.
struct Line<'a> {
    text: Cow<'a, str>,
    /// The first line of the file it is made of, and the one after its last.
    start: usize,
    end: usize,
}

/// Whether a line goes on in the next: its last backslash is not escaped by
/// one before it.
fn goes_on(line: &str) -> bool {
    let line = line.trim_end_matches(['\n', '\r']);
    (line.len() - line.trim_end_matches('\\').len()) % 2 == 1
}

fn read_lines(text: &str) -> Vec<Line<'_>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines: Vec<Line> = Vec::new();
    let mut open = false; // the last one goes on
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with(['#', ';']) {
            continue;
        }
        let part = if goes_on(line) {
            &line[..line.len() - 1]
        } else {
            line
        };
        match lines.last_mut() {
            Some(last) if open => {
                last.text = format!("{} {part}", last.text).into();
                last.end = index + 1;
            }
            _ => lines.push(Line {
                text: part.into(),
                start: index,
                end: index + 1,
            }),
        }
        open = goes_on(line);
    }
    lines
}

/// The lines of the `[Desktop Entry]` group; given twice, it counts as one.
fn entry_lines<'a, 'b>(lines: &'a [Line<'b>]) -> impl Iterator<Item = &'a Line<'b>> {
    let mut inside = false;
    lines.iter().filter(move |l| {
        let text = l.text.trim();
        if text.starts_with('[') {
            inside = text == GROUP;
            return false;
        }
        inside
    })
}

/// The first `[Desktop Entry]` group: the index of its header and the one
/// past its last line.
fn group_bounds(lines: &[Line]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| l.text.trim() == GROUP)?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.text.trim_start().starts_with('['))
        .map_or(lines.len(), |i| start + 1 + i);
    Some((start, end))
}

/// The key of a `key=value` line, without a locale suffix check: `Name`
/// and `Name[de]` are different keys.
fn line_key(line: &str) -> Option<&str> {
    Some(line.split_once('=')?.0.trim())
}

/// The unlocalised values of `key` in the `[Desktop Entry]` group.
fn get_all(text: &str, key: &str) -> Vec<String> {
    entry_lines(&read_lines(text))
        .filter(|l| line_key(&l.text) == Some(key))
        .filter_map(|l| l.text.split_once('='))
        .map(|(_, v)| v.trim().to_owned())
        .collect()
}

/// The first value of `key`, the one systemd uses for texts and lists.
fn get(text: &str, key: &str) -> Option<String> {
    get_all(text, key).into_iter().next()
}

/// A yes/no key as systemd reads it: the last line wins, and one with a
/// value it does not know makes it skip the entry (`true` here).
fn flag(text: &str, key: &str) -> bool {
    let mut on = false;
    for value in get_all(text, key) {
        match value.to_ascii_lowercase().as_str() {
            "0" | "no" | "n" | "false" | "f" | "off" => on = false,
            "1" | "yes" | "y" | "true" | "t" | "on" => on = true,
            _ => return true,
        }
    }
    on
}

fn is_hidden(text: &str) -> bool {
    flag(text, "Hidden")
}

/// Sets `Hidden=` in the `[Desktop Entry]` group: the first `Hidden` line
/// is rewritten (later duplicates dropped), or one is added after the
/// group's last non-blank line. Every other line, including comments,
/// other groups, line endings and a missing final newline, is kept.
fn set_hidden(text: &str, hidden: bool) -> Result<String, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let read = read_lines(text);
    let (start, end) = group_bounds(&read).ok_or("no [Desktop Entry] group")?;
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
    let mut found = entry_lines(&read).filter(|l| line_key(&l.text) == Some("Hidden"));
    let mut out = String::with_capacity(text.len() + 16);
    if let Some(first) = found.next() {
        let rest: Vec<&Line> = found.collect();
        for (i, line) in lines.iter().enumerate() {
            if i + 1 == first.end {
                out.push_str(&value);
                out.push_str(ending(line));
            } else if !(first.start..first.end).contains(&i)
                && !rest.iter().any(|l| (l.start..l.end).contains(&i))
            {
                out.push_str(line);
            }
        }
        return Ok(out);
    }
    // Insert after the last non-blank line of the group and the comments
    // there, or before it if it would go on in the new one.
    let last = read[start..end]
        .iter()
        .rfind(|l| !l.text.trim().is_empty())
        .unwrap_or(&read[start]);
    let at = if goes_on(lines[last.end - 1]) {
        last.start
    } else {
        let comments = lines[last.end..]
            .iter()
            .take_while(|l| l.trim_start().starts_with(['#', ';']));
        last.end + comments.count()
    };
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    out.push_str(&lines[..at].concat());
    if out.ends_with('\n') {
        out.push_str(&value);
        out.push_str(newline);
    } else {
        out.push_str(newline);
        out.push_str(&value);
    }
    out.push_str(&lines[at..].concat());
    Ok(out)
}

/// Drops the `Hidden` lines of the `[Desktop Entry]` group.
fn without_hidden(text: &str) -> String {
    let read = read_lines(text);
    let hidden = |i: usize| {
        entry_lines(&read)
            .any(|l| line_key(&l.text) == Some("Hidden") && (l.start..l.end).contains(&i))
    };
    text.split_inclusive('\n')
        .enumerate()
        .filter(|(i, _)| !hidden(*i))
        .map(|(_, l)| l)
        .collect()
}

/// The user's file that turns a system entry off. Not a copy of the entry:
/// that would be outdated once a package update changes the entry.
fn override_for(system: &str) -> String {
    let name = get(system, "Name").map_or_else(String::new, |name| format!("Name={name}\n"));
    format!("{GROUP}\nType=Application\n{name}Hidden=true\n")
}

/// Whether a user's file has nothing to start, like `override_for`'s and
/// those written by hand: just `Hidden`, maybe with a type and a name.
fn is_bare(user: &str) -> bool {
    let lines = read_lines(user);
    let mut lines = lines.iter().map(|l| l.text.trim());
    lines.all(|line| {
        line.is_empty()
            || line == GROUP
            || matches!(line_key(line), Some("Hidden" | "Type" | "Name"))
    })
}

/// True when a user file only sets the `Hidden` of the system entry, so
/// deleting it restores that: a bare one, or a copy that differs in nothing
/// else.
fn is_plain_override(user: &str, system: &str) -> bool {
    is_bare(user) || without_hidden(user).trim_end() == without_hidden(system).trim_end()
}

/// `value` without the backslash escapes of desktop files. `None` for one
/// that systemd does not know: it then skips the whole file.
fn unescape(value: &str) -> Option<String> {
    let mut chars = value.chars();
    let mut out = String::with_capacity(value.len());
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                's' => ' ',
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                c @ ('\\' | ';') => c,
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

/// `word` without its C escapes; `None` for one that systemd does not know.
fn c_unescape(word: &str) -> Option<String> {
    let mut out = Vec::with_capacity(word.len());
    let mut rest = word;
    while let Some((before, escape)) = rest.split_once('\\') {
        out.extend_from_slice(before.as_bytes());
        let kind = escape.chars().next()?;
        let single = match kind {
            'a' => Some(0x07),
            'b' => Some(0x08),
            'f' => Some(0x0c),
            'n' => Some(b'\n'),
            'r' => Some(b'\r'),
            't' => Some(b'\t'),
            'v' => Some(0x0b),
            's' => Some(b' '),
            '\\' | '"' | '\'' => Some(kind as u8),
            _ => None,
        };
        if let Some(byte) = single {
            out.push(byte);
            rest = &escape[1..];
            continue;
        }
        let (radix, digits) = match kind {
            'x' => (16, 1..3),
            'u' => (16, 1..5),
            'U' => (16, 1..9),
            '0'..='7' => (8, 0..3),
            _ => return None,
        };
        // `None` too if it ends inside a character, as in `\x4é`.
        let number = escape.get(digits.clone())?;
        rest = &escape[digits.end..];
        if !number.chars().all(|c| c.is_digit(radix)) {
            return None; // `from_str_radix` takes a sign
        }
        let code = u32::from_str_radix(number, radix)
            .ok()
            .filter(|c| *c != 0)?;
        // Noncharacters, which systemd takes from `\u` only.
        if kind == 'U' && ((0xfdd0..=0xfdef).contains(&code) || code & 0xfffe == 0xfffe) {
            return None;
        }
        match kind {
            'u' | 'U' => out.extend(char::from_u32(code)?.to_string().bytes()),
            _ => out.push(u8::try_from(code).ok()?),
        }
    }
    out.extend_from_slice(rest.as_bytes());
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// The words of an unescaped `Exec` value, split and unescaped once more
/// like systemd's generator does. `None` if it gives up on the line.
fn exec_words(exec: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => word.get_or_insert_default().extend(chars.next()),
            c if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            ' ' | '\t' | '\n' | '\r' if quote.is_none() => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words.iter().map(|word| c_unescape(word)).collect()
}

/// Whether systemd's generator would find `program`: a path must be
/// executable, a relative one from `/`, where the generator runs (no shell
/// expands `~` or `$HOME`); a bare name is looked up on `PATH` and in the
/// usual bin folders (the generator runs with the user manager's `PATH`,
/// which may differ from ours).
fn program_exists(program: &str) -> bool {
    if program.contains('/') {
        return system::is_executable(&Path::new("/").join(program));
    }
    system::which(program).is_some()
        || ["/usr/local/bin", "/usr/bin", "/usr/local/sbin", "/usr/sbin"]
            .iter()
            .any(|dir| system::is_executable(&Path::new(dir).join(program)))
}

/// Whether systemd takes a group line; one that it does not take makes it
/// skip the file.
fn is_good_group(line: &str) -> bool {
    let name = line.strip_prefix('[').and_then(|l| l.strip_suffix(']'));
    let bad = |c: char| c.is_control() || matches!(c, '"' | '\'' | '\\' | '*' | '?' | '[');
    name.is_some_and(|name| !name.is_empty() && !name.contains(bad))
}

/// `X-systemd-skip=true`: the app starts through a systemd unit of its own
/// instead.
fn systemd_skip(text: &str) -> bool {
    flag(text, "X-systemd-skip")
}

/// The texts systemd reads from an entry.
const TEXT_KEYS: [&str; 8] = [
    "Name",
    "Exec",
    "Path",
    "TryExec",
    "Type",
    "AutostartCondition",
    "X-KDE-autostart-condition",
    "X-GNOME-Autostart-Phase",
];

/// Why an entry does not start in this session, if it does not. The first
/// checks are the ones that make systemd's xdg-autostart generator (262)
/// write no unit at all; `found` tells whether a program exists.
/// `X-GNOME-Autostart-Phase` is not one of them: the generator only adds
/// `NotShowIn=GNOME`, and skips the entry when `OnlyShowIn` is just GNOME,
/// which the `OnlyShowIn` check reports. `OnlyShowIn` and `NotShowIn` are
/// checked at login (systemd-xdg-autostart-condition): the first name in
/// `$XDG_CURRENT_DESKTOP` that one of them has, written the same, decides.
fn skip_reason(text: &str, desktops: &[String], found: impl Fn(&str) -> bool) -> Option<String> {
    let list = |key: &str| -> Vec<String> {
        get(text, key)
            .unwrap_or_default()
            .split(';')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let lines = read_lines(text);
    let mut groups = lines.iter().map(|l| l.text.trim());
    if groups.any(|l| l.starts_with('[') && !is_good_group(l)) {
        return Some("Never starts: systemd does not take a [group] line in it".into());
    }
    if systemd_skip(text) {
        return Some("Skipped under systemd sessions".into());
    }
    if let Some(key) = TEXT_KEYS
        .iter()
        .find(|key| get(text, key).is_some_and(|value| unescape(&value).is_none()))
    {
        return Some(format!("Never starts: a wrong backslash in the {key} line"));
    }
    let get = |text: &str, key: &str| unescape(&get(text, key)?);
    match get(text, "Type") {
        Some(kind) if kind == "Application" => {}
        Some(kind) => return Some(format!("Never starts: Type={kind} is not supported")),
        None => return Some("Never starts: no Type=Application".into()),
    }
    let Some(exec) = get(text, "Exec").filter(|e| !e.is_empty()) else {
        return Some("Never starts: no Exec line".into());
    };
    match get(text, "TryExec") {
        Some(try_exec) if try_exec.is_empty() => {
            return Some("Never starts: the TryExec line is empty".into());
        }
        Some(try_exec) if !found(&try_exec) => {
            return Some(format!(
                "Never starts: {try_exec} (TryExec) is not installed"
            ));
        }
        _ => {}
    }
    match exec_words(&exec).as_deref() {
        None => return Some("Never starts: a wrong backslash in the Exec line".into()),
        Some([]) => return Some("Never starts: no Exec line".into()),
        Some([program, ..]) if !found(program) => {
            return Some(format!("Never starts: {program} is not installed"));
        }
        Some(_) => {}
    }
    let (only, not) = (list("OnlyShowIn"), list("NotShowIn"));
    match desktops
        .iter()
        .find(|d| only.contains(d) || not.contains(d))
    {
        Some(desktop) if only.contains(desktop) => None,
        Some(_) => Some("Does not start in this desktop".into()),
        None if only.is_empty() => None,
        None => Some(format!("Only starts in {}", only.join(", "))),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// File name, such as `nextcloud.desktop`; the user's if there is one.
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

/// Files systemd skips: hidden ones and the backups of editors and package
/// managers (`hidden_or_backup_file`; not pacman's `.pacnew`).
fn is_backup(name: &str) -> bool {
    const SUFFIXES: [&str; 18] = [
        "ignore",
        "rpmnew",
        "rpmsave",
        "rpmorig",
        "dpkg-old",
        "dpkg-new",
        "dpkg-tmp",
        "dpkg-dist",
        "dpkg-bak",
        "dpkg-backup",
        "dpkg-remove",
        "ucf-new",
        "ucf-old",
        "ucf-dist",
        "swp",
        "bak",
        "old",
        "new",
    ];
    name.starts_with('.')
        || name.ends_with('~')
        || matches!(name, "lost+found" | "aquota.user" | "aquota.group")
        || name
            .rsplit_once('.')
            .is_some_and(|(_, suffix)| SUFFIXES.contains(&suffix))
}

/// What systemd names an entry's unit after: the file name without the
/// suffix. The first file with a key wins, the user's before the system's.
fn key(name: &str) -> &str {
    name.strip_suffix(".desktop").unwrap_or(name)
}

/// The files in `dir` that systemd reads, by key.
fn autostart_files(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut files = BTreeMap::new();
    let Ok(read) = fs::read_dir(dir) else {
        return files;
    };
    for entry in read.filter_map(Result::ok) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_backup(&name) && entry.path().is_file() {
            files
                .entry(key(&name).to_owned())
                .or_insert_with(|| entry.path());
        }
    }
    files
}

/// The text of an entry, and whether systemd can read it: it skips a file
/// with a line, other than a comment, that is not UTF-8.
fn read_lossy(path: &Path) -> Option<(String, bool)> {
    let bytes = fs::read(path).ok()?;
    Some(match String::from_utf8(bytes) {
        Ok(text) => (text, true),
        Err(err) => {
            let text = String::from_utf8_lossy(err.as_bytes()).into_owned();
            let bad = |l: &Line| l.text.contains(char::REPLACEMENT_CHARACTER);
            let is_utf8 = !read_lines(&text).iter().any(bad);
            (text, is_utf8)
        }
    })
}

/// Every entry, the user's file shadowing a system one of the same name.
/// `desktops` is `$XDG_CURRENT_DESKTOP` split at `:`.
pub fn scan(user_dir: &Path, system_dirs: &[PathBuf], desktops: &[String]) -> Vec<Entry> {
    let mut system: BTreeMap<String, PathBuf> = BTreeMap::new();
    for dir in system_dirs {
        for (key, path) in autostart_files(dir) {
            system.entry(key).or_insert(path); // the first folder wins
        }
    }
    let user = autostart_files(user_dir);
    let mut keys: Vec<&String> = system.keys().chain(user.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut entries: Vec<Entry> = keys
        .into_iter()
        .filter_map(|key| {
            let user_path = user.get(key).cloned();
            let system_path = system.get(key).cloned();
            let path = user_path.as_ref().or(system_path.as_ref())?;
            let id = path.file_name()?.to_str()?.to_owned();
            let own = read_lossy(path)?;
            let (own_text, _) = &own;
            let both = user_path.is_some() && system_path.is_some();
            if !both && !id.ends_with(".desktop") && group_bounds(&read_lines(own_text)).is_none() {
                return None; // a README, say
            }
            // An override that turns the entry off has no texts of its own.
            let enabled = !is_hidden(own_text);
            let (text, is_utf8) = match &system_path {
                Some(system) if both && !enabled && is_bare(own_text) => read_lossy(system)?,
                _ => own,
            };
            let skip = if is_utf8 {
                skip_reason(&text, desktops, program_exists)
            } else {
                Some("Never starts: the file is not UTF-8 text".into())
            };
            Some(Entry {
                name: get(&text, "Name").unwrap_or_else(|| key.clone()),
                comment: get(&text, "Comment").unwrap_or_default(),
                icon: get(&text, "Icon").unwrap_or_default(),
                enabled,
                skip,
                id,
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

/// Turns an entry on or off by writing (or removing) the user's file. The
/// user's file is read again here, not taken from `entry`: the list may
/// predate the last change. Nothing is written when the entry already is
/// in that state.
pub fn set_enabled(entry: &Entry, user_dir: &Path, enabled: bool) -> Result<(), String> {
    let target = user_dir.join(&entry.id);
    let (change, _) = plan(&target, entry.system.as_deref(), enabled)?;
    apply(&target, change)
}

/// What turning an entry on or off does to the user's file.
enum Change {
    /// Already in that state.
    Nothing,
    /// Remove the user's override, so the system entry shows through.
    Remove,
    Write(String),
}

/// The change that turns an entry (the user's file `target`, the system file
/// `system`) on or off, and the entry's text afterwards.
fn plan(target: &Path, system: Option<&Path>, enabled: bool) -> Result<(Change, String), String> {
    let mut user_text = system::read_if_present(target)?;
    let system_text = system.map(read).transpose()?;
    if let (Some(user), Some(system)) = (&user_text, &system_text)
        && is_plain_override(user, system)
    {
        if is_hidden(system) != enabled {
            // Only an override: removing it gives the system entry's state.
            return Ok((Change::Remove, system.clone()));
        }
        if enabled && is_bare(user) {
            user_text = None; // the system entry is off too: a copy, turned on
        }
    }
    let own = user_text.is_some();
    let source = user_text
        .or(system_text)
        .ok_or_else(|| format!("{} has no file", target.display()))?;
    if is_hidden(&source) != enabled {
        return Ok((Change::Nothing, source));
    }
    let text = if own || enabled {
        set_hidden(&source, !enabled)?
    } else {
        override_for(&source)
    };
    Ok((Change::Write(text.clone()), text))
}

fn apply(target: &Path, change: Change) -> Result<(), String> {
    match change {
        Change::Nothing => Ok(()),
        Change::Remove => fs::remove_file(target).map_err(|e| format!("{}: {e}", target.display())),
        Change::Write(text) => write(target, &text),
    }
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

/// Turns an app on at login. An app with a system autostart entry of the
/// same name gets that entry turned on, as its switch does: an override
/// the user made to turn it off is removed, not replaced by a copy.
/// If that entry does not start here (`OnlyShowIn=GNOME`, say), the
/// app's own desktop file is copied in its place instead, when that copy
/// does start and replaces nothing but such an override; an entry with
/// `X-systemd-skip` is left alone (the app has a systemd unit, a copy
/// would start it twice). Without a system entry the app's desktop file
/// is copied (shown even if it was hidden). `desktops` is
/// `$XDG_CURRENT_DESKTOP` split at `:`. Returns why the entry, now on,
/// still does not start here, if it does not.
pub fn add(
    source: &Path,
    user_dir: &Path,
    system_dirs: &[PathBuf],
    desktops: &[String],
) -> Result<Option<String>, String> {
    let id = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| n.ends_with(".desktop"))
        .ok_or_else(|| format!("{} is not a desktop file", source.display()))?
        .to_owned();
    let skip = |text: &str| skip_reason(text, desktops, program_exists);
    let file_in = |dir: &Path| autostart_files(dir).remove(key(&id));
    let target = file_in(user_dir).unwrap_or_else(|| user_dir.join(&id));
    // The first folder wins, as in `scan`.
    let Some(system) = system_dirs.iter().find_map(|dir| file_in(dir)) else {
        let text = shown(read(if target.exists() { &target } else { source })?)?;
        write(&target, &text)?;
        return Ok(skip(&text));
    };
    let (change, after) = plan(&target, Some(&system), true)?;
    let reason = skip(&after);
    if reason.is_some() && !systemd_skip(&after) {
        let system_text = read(&system)?;
        let replaceable = system::read_if_present(&target)?
            .is_none_or(|user| is_plain_override(&user, &system_text));
        if replaceable {
            let copy = shown(read(source)?)?;
            if skip(&copy).is_none() {
                write(&target, &copy)?;
                return Ok(None);
            }
        }
    }
    apply(&target, change)?;
    Ok(reason)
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
/// `-` for `/` (`kde-foo.desktop` may be `kde/foo.desktop`), at any depth:
/// Wine makes a folder for each menu level.
fn desktop_file_for(id: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    fn find(dir: &Path, id: &str) -> Option<PathBuf> {
        let path = dir.join(id);
        if path.is_file() {
            return Some(path);
        }
        id.match_indices('-')
            .map(|(i, _)| (dir.join(&id[..i]), &id[i + 1..]))
            .filter(|(sub, _)| sub != dir && sub.is_dir())
            .find_map(|(sub, rest)| find(&sub, rest))
    }
    dirs.iter().find_map(|dir| find(dir, id))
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
                icon: defaults::icon_string(&app),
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

    /// Starts here: `sh` is installed.
    const ENTRY: &str = "\
[Desktop Entry]
# A comment that must survive
Type=Application
Name=Applet
Name[de]=Applet (de)
Exec=sh -c applet
X-GNOME-Autostart-Delay=10

[Desktop Action quit]
Name=Quit
Hidden=keep-me
";

    /// A fresh folder with `user` and `system` inside.
    fn scratch(name: &str) -> PathBuf {
        let dir = system::scratch_dir(&format!("autostart-{name}"));
        fs::create_dir_all(dir.join("user")).unwrap();
        fs::create_dir_all(dir.join("system")).unwrap();
        dir
    }

    /// `Hidden=` in `[Desktop Entry]` is rewritten (duplicates dropped) or
    /// added after the group's last line; every other line, line endings
    /// and a missing final newline stay.
    #[test]
    fn set_hidden_changes_one_line_and_keeps_the_rest() {
        let hidden = ENTRY.replace(
            "X-GNOME-Autostart-Delay=10\n",
            "X-GNOME-Autostart-Delay=10\nHidden=true\n",
        );
        // (file, hidden, expected)
        let cases: [(&str, bool, String); 6] = [
            (ENTRY, true, hidden.clone()),
            (
                &hidden,
                false,
                hidden.replace("Hidden=true\n", "Hidden=false\n"),
            ),
            (
                "[Desktop Entry]\nHidden = false\nName=A\nHidden=true\n",
                true,
                "[Desktop Entry]\nHidden=true\nName=A\n".into(),
            ),
            (
                "[Desktop Entry]\r\nName=A\r\nExec=a\r\n",
                true,
                "[Desktop Entry]\r\nName=A\r\nExec=a\r\nHidden=true\r\n".into(),
            ),
            (
                "[Desktop Entry]\nName=A\nExec=a",
                true,
                "[Desktop Entry]\nName=A\nExec=a\nHidden=true".into(),
            ),
            (
                "# top\n[Desktop Entry]\nName=A\n\n[Other]\nX=1",
                true,
                "# top\n[Desktop Entry]\nName=A\nHidden=true\n\n[Other]\nX=1".into(),
            ),
        ];
        for (text, hide, expected) in cases {
            let out = set_hidden(text, hide).unwrap();
            assert_eq!(out, expected, "{text:?}");
            assert_eq!(is_hidden(&out), hide, "{text:?}");
        }
        assert!(set_hidden("Name=A\n", true).is_err());
    }

    /// Why an entry does not start here. The "Never starts" ones are those
    /// systemd's xdg-autostart generator (262) writes no unit for, checked
    /// by running it on scratch files.
    #[test]
    fn skip_reasons() {
        const BAD_GROUP: &str = "Never starts: systemd does not take a [group] line in it";
        let installed = |program: &str| matches!(program, "app" | "/usr/bin/app");
        let app = "[Desktop Entry]\nType=Application\nExec=app --x\n";
        let with = |extra: &str| format!("{app}{extra}");
        let cases: [(String, Option<&str>); 29] = [
            (app.into(), None),
            // A group line it does not take, in any group.
            (with("[Desktop Action x\n"), Some(BAD_GROUP)),
            (with("[Desktop Action \"x\"]\n"), Some(BAD_GROUP)),
            (with("[Other]\nX=a\\\n[b\n"), None), // goes on in it
            (with("#[x\n[Other] \n"), None),
            // The group given twice counts as one.
            (
                with("[Other]\n[Desktop Entry]\nNotShowIn=Hyprland;\n"),
                Some("Does not start in this desktop"),
            ),
            (
                with("OnlyShowIn=GNOME;Unity;\n"),
                Some("Only starts in GNOME, Unity"),
            ),
            (with("OnlyShowIn=Hyprland;\n"), None),
            (
                with("NotShowIn=Hyprland;\n"),
                Some("Does not start in this desktop"),
            ),
            // Names match exactly.
            (
                with("OnlyShowIn=hyprland;\n"),
                Some("Only starts in hyprland"),
            ),
            (with("NotShowIn=hyprland;\n"), None),
            // An empty list limits nothing.
            (with("OnlyShowIn=\n"), None),
            (with("OnlyShowIn=;\n"), None),
            (
                with("X-systemd-skip=true\n"),
                Some("Skipped under systemd sessions"),
            ),
            (
                with("X-systemd-skip=yes\n"),
                Some("Skipped under systemd sessions"),
            ),
            (
                with("TryExec=\n"),
                Some("Never starts: the TryExec line is empty"),
            ),
            // The generator starts phase entries outside GNOME.
            (with("X-GNOME-Autostart-Phase=Applications\n"), None),
            (
                with("TryExec=missing-tool\n"),
                Some("Never starts: missing-tool (TryExec) is not installed"),
            ),
            (with("TryExec=/usr/bin/app\n"), None),
            (
                "[Desktop Entry]\nType=Application\nExec=\"/opt/my app/run\" %u\n".into(),
                Some("Never starts: /opt/my app/run is not installed"),
            ),
            (
                "[Desktop Entry]\nType=Link\nExec=app\n".into(),
                Some("Never starts: Type=Link is not supported"),
            ),
            (
                "[Desktop Entry]\nExec=app\n".into(),
                Some("Never starts: no Type=Application"),
            ),
            (
                "[Desktop Entry]\nType=Application\n".into(),
                Some("Never starts: no Exec line"),
            ),
            (
                "[Desktop Entry]\nType=Application\nExec=\\s\n".into(),
                Some("Never starts: no Exec line"),
            ),
            // An escape it does not know, in a key it reads.
            (
                with("Path=C:\\windows\n"),
                Some("Never starts: a wrong backslash in the Path line"),
            ),
            (with("Comment=C:\\windows\n"), None),
            (with("Path=/a\n#\nPath=C:\\windows\n"), None),
            (
                "[Desktop Entry]\nType=Application\nExec=app C:\\\\\\\\windows\n".into(),
                Some("Never starts: a wrong backslash in the Exec line"),
            ),
            // Only the shell expands `~`.
            (
                "[Desktop Entry]\nType=Application\nExec=~/bin/app\n".into(),
                Some("Never starts: ~/bin/app is not installed"),
            ),
        ];
        let desktops = ["Hyprland".to_owned()];
        for (text, expected) in cases {
            assert_eq!(
                skip_reason(&text, &desktops, installed).as_deref(),
                expected,
                "{text}"
            );
        }
        // The generator runs in `/`, and expands nothing.
        for program in ["~/bin/app", "$HOME/bin/app", "./app", "bin/no-such-app"] {
            assert!(!program_exists(program), "{program}");
        }
        assert!(program_exists("usr/bin/env") && program_exists("env"));
    }

    /// `$XDG_CURRENT_DESKTOP` lists several names: the first that either
    /// key has decides, as in systemd-xdg-autostart-condition.
    #[test]
    fn the_first_desktop_name_decides() {
        let entry =
            "[Desktop Entry]\nType=Application\nExec=app\nOnlyShowIn=GNOME;\nNotShowIn=Hyprland;\n";
        let skip = |desktops: [&str; 2]| {
            skip_reason(entry, &desktops.map(str::to_owned), |_| true).is_some()
        };
        assert!(!skip(["GNOME", "Hyprland"]));
        assert!(skip(["Hyprland", "GNOME"]));
        assert!(skip(["KDE", "Hyprland"]));
    }

    /// systemd's reading of `Hidden`: its own words for true and false, the
    /// last line wins, and a value it does not know hides the entry.
    #[test]
    fn hidden_values() {
        for (lines, hidden) in [
            ("", false),
            ("Hidden=true\n", true),
            ("Hidden=TRUE\n", true),
            ("Hidden=1\n", true),
            ("Hidden=yes\n", true),
            ("Hidden = false\n", false),
            ("Hidden=0\n", false),
            ("Hidden=true\nHidden=false\n", false),
            ("Hidden=false\nHidden=true\n", true),
            ("Hidden=maybe\n", true),
            ("Hidden=\n", true),
            ("Hidden=true\nHidden=maybe\n", true),
            ("#Hidden=true\n;Hidden=true\n", false),
            ("[Other]\nHidden=true\n", false),
            ("[Other]\n[Desktop Entry]\nHidden=true\n", true),
            ("Hidden=true\n[Desktop Entry]\nHidden=false\n", false),
        ] {
            let text = format!("[Desktop Entry]\nType=Application\nExec=app\n{lines}");
            assert_eq!(is_hidden(&text), hidden, "{lines:?}");
            for hide in [true, false] {
                let set = set_hidden(&text, hide).unwrap();
                assert_eq!(is_hidden(&set), hide, "{set:?}");
            }
        }
    }

    /// Compared with what the generator writes to `ExecStart=`.
    #[test]
    fn exec_lines_split_like_systemd() {
        let words = |exec: &str| exec_words(&unescape(exec)?);
        let cases: [(&str, Option<&[&str]>); 20] = [
            (
                "nextcloud --background",
                Some(&["nextcloud", "--background"]),
            ),
            (r#""/opt/my app/run" %u"#, Some(&["/opt/my app/run", "%u"])),
            ("app  'a b'\\tc \"\"", Some(&["app", "a b", "c", ""])),
            (r#"app "open"#, Some(&["app", "open"])),
            (r#"app a\\sb"#, Some(&["app", "asb"])),
            (r#"app a\\\\sb \\\\x41"#, Some(&["app", "a b", "A"])),
            (r#"app \\\\u00e9 \\\\303\\\\251"#, Some(&["app", "é", "é"])),
            // Wine's start.exe: `C:\windows`, and `\w` is no escape.
            (r#"wine C:\\\\windows"#, None),
            (r#"app \\\\x4 \\\\x00"#, None),
            (r#"app \\\\x+4"#, None),
            (r#"app \\\\é"#, None),
            // Cut off inside a character.
            (r#"wine C:\\\\Users\\\\Zoë\\\\a.exe"#, None),
            (r#"app \\\\x4é"#, None),
            (r#"app \\\\12é"#, None),
            (r#"app \\\\u00e"#, None),
            // A noncharacter counts in one of the two forms.
            (r#"app \\\\ufffe"#, Some(&["app", "\u{fffe}"])),
            (r#"app \\\\U0000fffe"#, None),
            (r#"app \\\\U0000fdd0"#, None),
            (r#"app \\\\U0001f600"#, Some(&["app", "😀"])),
            (r#"app \w"#, None),
        ];
        for (exec, expected) in cases {
            assert_eq!(
                words(exec).as_deref(),
                expected
                    .map(|e| e.iter().map(|w| w.to_string()).collect::<Vec<_>>())
                    .as_deref(),
                "{exec}"
            );
        }
    }

    /// Off writes an override, on removes it. Each change reads the files
    /// again, so a stale entry (the list not re-read since) still removes
    /// the override instead of writing a `Hidden=false` copy.
    #[test]
    fn system_entry_toggles_through_an_override() {
        let dir = scratch("system");
        let (user, system) = (dir.join("user"), dir.join("system"));
        let (user_file, system_file) = (user.join("applet.desktop"), system.join("applet.desktop"));
        fs::write(&system_file, ENTRY).unwrap();
        let find = || {
            scan(&user, std::slice::from_ref(&system), &[])
                .into_iter()
                .next()
                .unwrap()
        };
        let stale = find();
        assert!(stale.enabled && stale.user.is_none());
        set_enabled(&stale, &user, false).unwrap();
        assert_eq!(
            fs::read_to_string(&user_file).unwrap(),
            "[Desktop Entry]\nType=Application\nName=Applet\nHidden=true\n"
        );
        let entry = find();
        assert!(!entry.enabled && entry.user.is_some());
        assert_eq!((&entry.name, &entry.skip), (&stale.name, &None));
        set_enabled(&stale, &user, true).unwrap();
        assert!(!user_file.exists());
        // Already on: nothing is written.
        set_enabled(&stale, &user, true).unwrap();
        assert!(!user_file.exists());
        assert_eq!(fs::read_to_string(&system_file).unwrap(), ENTRY);

        // A system entry that is off by default: on writes a copy, off
        // removes it again.
        fs::write(&system_file, set_hidden(ENTRY, true).unwrap()).unwrap();
        set_enabled(&stale, &user, true).unwrap();
        assert!(!is_hidden(&fs::read_to_string(&user_file).unwrap()));
        set_enabled(&stale, &user, false).unwrap();
        assert!(!user_file.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A package update changes an entry while it is off: turned on again
    /// it starts the new program, not that of an old copy. A file written by
    /// hand with just `Hidden` goes too: with `Hidden=false` it would start
    /// nothing.
    #[test]
    fn turning_on_an_updated_entry_leaves_no_old_copy() {
        let dir = scratch("update");
        let (user, system) = (dir.join("user"), dir.join("system"));
        let (user_file, system_file) = (user.join("applet.desktop"), system.join("applet.desktop"));
        fs::write(&system_file, ENTRY).unwrap();
        let find = || scan(&user, std::slice::from_ref(&system), &[]).remove(0);
        set_enabled(&find(), &user, false).unwrap();

        let update = ENTRY.replace("Name=Applet\n", "Name=New\nTryExec=missing-tool\n");
        fs::write(&system_file, &update).unwrap();
        let entry = find();
        assert_eq!((entry.name.as_str(), entry.enabled), ("New", false));
        assert!(entry.skip.unwrap().contains("missing-tool"));
        set_enabled(&find(), &user, true).unwrap();
        assert!(!user_file.exists());
        assert!(find().enabled);

        for hand in [
            "[Desktop Entry]\nHidden=true\n",
            "[Desktop Entry]\nHidden=1",
        ] {
            fs::write(&user_file, hand).unwrap();
            assert!(!find().enabled);
            set_enabled(&find(), &user, true).unwrap();
            assert!(!user_file.exists());
        }
        // Not off, but it hides the system entry and starts nothing.
        fs::write(&user_file, "[Desktop Entry]\nHidden=false\n").unwrap();
        assert!(find().skip.unwrap().starts_with("Never starts"));
        // The system entry is off itself: a bare file cannot turn it on.
        fs::write(&system_file, set_hidden(ENTRY, true).unwrap()).unwrap();
        fs::write(&user_file, "[Desktop Entry]\nHidden=true\n").unwrap();
        set_enabled(&find(), &user, true).unwrap();
        assert_eq!(
            fs::read_to_string(&user_file).unwrap(),
            set_hidden(ENTRY, false).unwrap()
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// systemd starts files without the suffix too, except for backups, and
    /// takes `foo` and `foo.desktop` for the same entry. Checked by running
    /// its generator (262) on such files.
    #[test]
    fn files_without_the_suffix_are_entries() {
        let dir = scratch("suffix");
        let (user, system) = (dir.join("user"), dir.join("system"));
        let put = |dir: &Path, name: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=sh\n");
            fs::write(dir.join(name), text).unwrap();
        };
        for name in ["a", "b.desktop.disabled", "c.desktop.pacnew"] {
            put(&user, name);
        }
        let skipped = [
            ".d",
            "e.desktop~",
            "f.bak",
            "g.desktop.old",
            "h.rpmnew",
            "i.dpkg-dist",
        ];
        for name in skipped {
            put(&user, name);
        }
        fs::write(user.join("README"), "Apps to start.\n").unwrap();
        let dirs = std::slice::from_ref(&system);
        let list = || {
            let entries = scan(&user, dirs, &[]).into_iter();
            entries.map(|e| (e.id, e.enabled)).collect::<Vec<_>>()
        };
        let entry = |name: &str, on: bool| (name.to_owned(), on);
        let rest = [
            entry("b.desktop.disabled", true),
            entry("c.desktop.pacnew", true),
        ];
        assert_eq!(list(), [&[entry("a", true)], &rest[..]].concat());

        // Off and on again, in the same file.
        let find = || scan(&user, dirs, &[]).remove(0);
        set_enabled(&find(), &user, false).unwrap();
        assert_eq!(list(), [&[entry("a", false)], &rest[..]].concat());
        // Its system entry has the suffix, and adding that app turns on the
        // user's file.
        put(&system, "a.desktop");
        assert_eq!(list(), [&[entry("a", false)], &rest[..]].concat());
        add(&system.join("a.desktop"), &user, dirs, &[]).unwrap();
        assert_eq!(list(), [&[entry("a", true)], &rest[..]].concat());
        assert!(!user.join("a.desktop").exists());
        // Without it the system entry shows, which gets an override.
        fs::remove_file(user.join("a")).unwrap();
        assert_eq!(list()[0], entry("a.desktop", true));
        set_enabled(&find(), &user, false).unwrap();
        assert_eq!(list()[0], entry("a.desktop", false));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// systemd skips a file with a line that is not UTF-8, and the system's
    /// one behind it: the row stays and says so. In a comment it is fine.
    #[test]
    fn a_file_that_is_not_utf8_is_listed() {
        let dir = scratch("latin1");
        let (user, system) = (dir.join("user"), dir.join("system"));
        fs::write(system.join("cafe.desktop"), ENTRY).unwrap();
        let scan = || scan(&user, std::slice::from_ref(&system), &[]);
        let entry = b"[Desktop Entry]\nType=Application\nExec=sh\n";
        let write = |line: &[u8]| {
            let text = [entry, line, b"\n"].concat();
            fs::write(user.join("cafe.desktop"), text).unwrap();
        };
        write(b"Name=Caf\xe9");
        let entries = scan();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Caf\u{fffd}");
        assert_eq!(
            entries[0].skip.as_deref(),
            Some("Never starts: the file is not UTF-8 text")
        );
        write(b"# Caf\xe9");
        assert_eq!(scan()[0].skip, None);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A byte order mark is no part of the header, and a line that ends in a
    /// backslash goes on in the next. Checked by running systemd's generator
    /// (262) on these files.
    #[test]
    fn marks_and_continued_lines() {
        const APP: &str = "[Desktop Entry]\nType=Application\nName=A\nExec=sh\n";
        // (added to the entry, off, the entry turned off or on)
        let cases = [
            // The second line belongs to the comment.
            (
                "Comment=a\\\nHidden=true\n",
                false,
                "Comment=a\\\nHidden=true\nHidden=true\n",
            ),
            // An escaped backslash.
            (
                "Comment=a\\\\\nHidden=true\n",
                true,
                "Comment=a\\\\\nHidden=false\n",
            ),
            (
                "Hidden=\\\n# note\n true\nX=1\n",
                true,
                "Hidden=false\nX=1\n",
            ),
            // The end of the file: a line after it would go on in it.
            ("X=1\nComment=a\\", false, "X=1\nHidden=true\nComment=a\\"),
            (
                "Comment=a\\\n\n# note\n",
                false,
                "Comment=a\\\n\n# note\nHidden=true\n",
            ),
        ];
        for (added, off, turned) in cases {
            for mark in ["", "\u{feff}"] {
                let text = format!("{mark}{APP}{added}");
                assert_eq!(get(&text, "Name").as_deref(), Some("A"), "{text:?}");
                assert_eq!(is_hidden(&text), off, "{text:?}");
                let set = set_hidden(&text, !off).unwrap();
                assert_eq!(set, format!("{mark}{APP}{turned}"), "{text:?}");
                assert_eq!(is_hidden(&set), !off, "{set:?}");
                let crlf = set_hidden(&text.replace('\n', "\r\n"), !off).unwrap();
                assert_eq!(crlf, set.replace('\n', "\r\n"), "{text:?}");
            }
        }
        let joined = format!("{APP}TryExec=mis\\\n;note\nsing\n");
        assert_eq!(get(&joined, "TryExec").as_deref(), Some("mis sing"));
        assert_eq!(
            without_hidden("[Desktop Entry]\nHidden=\\\ntrue\nName=A\n"),
            "[Desktop Entry]\nName=A\n"
        );
    }

    #[test]
    fn user_entries_toggle_in_place_and_can_be_removed() {
        let dir = scratch("user");
        let (user, system) = (dir.join("user"), dir.join("system"));
        fs::write(user.join("mine.desktop"), ENTRY).unwrap();
        let entries = scan(&user, &[system], &[]);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!((entry.name.as_str(), entry.enabled), ("Applet", true));
        set_enabled(entry, &user, false).unwrap();
        set_enabled(entry, &user, true).unwrap();
        assert_eq!(
            fs::read_to_string(user.join("mine.desktop")).unwrap(),
            set_hidden(ENTRY, false).unwrap()
        );
        remove(entry, &user).unwrap();
        assert!(!user.join("mine.desktop").exists());
        // systemd never starts dot files.
        fs::write(user.join(".mine.desktop"), ENTRY).unwrap();
        assert_eq!(scan(&user, &[], &[]), []);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn desktop_ids_map_to_subfolders() {
        let dir = scratch("ids");
        let apps = dir.join("system");
        fs::create_dir_all(apps.join("kde")).unwrap();
        fs::write(apps.join("kde/foo.desktop"), "[Desktop Entry]\n").unwrap();
        fs::write(apps.join("plain.desktop"), "[Desktop Entry]\n").unwrap();
        // Wine: a folder per menu level, with spaces and dashes in names.
        let wine = apps.join("wine/Programs/My-Tool 2");
        fs::create_dir_all(&wine).unwrap();
        fs::write(wine.join("Run - it.desktop"), "[Desktop Entry]\n").unwrap();
        let dirs = [dir.join("user"), apps.clone()];
        assert_eq!(
            desktop_file_for("kde-foo.desktop", &dirs),
            Some(apps.join("kde/foo.desktop"))
        );
        assert_eq!(
            desktop_file_for("plain.desktop", &dirs),
            Some(apps.join("plain.desktop"))
        );
        assert_eq!(
            desktop_file_for("wine-Programs-My-Tool 2-Run - it.desktop", &dirs),
            Some(wine.join("Run - it.desktop"))
        );
        assert_eq!(desktop_file_for("none.desktop", &dirs), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn adding_copies_the_desktop_file() {
        let dir = scratch("add");
        let user = dir.join("user");
        let source = dir.join("system/app.desktop");
        fs::write(
            &source,
            "[Desktop Entry]\nType=Application\nExec=sh\nHidden=true\n",
        )
        .unwrap();
        assert_eq!(add(&source, &user, &[], &[]).unwrap(), None);
        assert_eq!(
            fs::read_to_string(user.join("app.desktop")).unwrap(),
            "[Desktop Entry]\nType=Application\nExec=sh\nHidden=false\n"
        );
        // A copy that will not start here says why.
        let kde = dir.join("system/kde.desktop");
        fs::write(
            &kde,
            "[Desktop Entry]\nType=Application\nExec=sh\nOnlyShowIn=KDE;\n",
        )
        .unwrap();
        let skip = add(&kde, &user, &[], &["Hyprland".into()]).unwrap();
        assert_eq!(skip.as_deref(), Some("Only starts in KDE"));
        assert!(add(&dir.join("system/nope.txt"), &user, &[], &[]).is_err());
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
        const APP: &str = "[Desktop Entry]\nType=Application\nName=Applet\nExec=sh\n";
        fs::write(&menu, APP).unwrap();
        let gnome = format!("{APP}OnlyShowIn=GNOME;\n");
        fs::write(system.join("applet.desktop"), &gnome).unwrap();
        let dirs = std::slice::from_ref(&system);
        let desktops = ["Hyprland".to_owned()];
        let add_menu = || add(&menu, &user, dirs, &desktops).unwrap();
        let entry = || scan(&user, dirs, &desktops).into_iter().next().unwrap();

        // Turned off before: the override gives way to the app's file.
        set_enabled(&entry(), &user, false).unwrap();
        assert_eq!(add_menu(), None);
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
        assert_eq!(add_menu().as_deref(), Some("Only starts in GNOME"));
        let kept = fs::read_to_string(user.join("applet.desktop")).unwrap();
        assert_eq!(kept, set_hidden(&custom, false).unwrap());

        // The app's file does not start here either: the reason shows.
        fs::remove_file(user.join("applet.desktop")).unwrap();
        fs::write(&menu, &gnome).unwrap();
        assert_eq!(add_menu().as_deref(), Some("Only starts in GNOME"));
        assert!(!user.join("applet.desktop").exists());

        // X-systemd-skip: the app has its own unit; no second start.
        fs::write(&menu, APP).unwrap();
        fs::write(
            system.join("applet.desktop"),
            format!("{APP}X-systemd-skip=true\n"),
        )
        .unwrap();
        assert_eq!(
            add_menu().as_deref(),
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
        let add_menu = || add(&menu.join("applet.desktop"), &user, dirs, &[]);

        assert_eq!(add_menu().unwrap(), None);
        assert!(!user.join("applet.desktop").exists());
        assert!(scan(&user, dirs, &[])[0].enabled);
        // Already on: nothing is written, the menu file is not copied.
        add_menu().unwrap();
        assert!(!user.join("applet.desktop").exists());

        // A system entry that ships turned off: its own text is copied on.
        fs::write(
            system.join("applet.desktop"),
            set_hidden(ENTRY, true).unwrap(),
        )
        .unwrap();
        add_menu().unwrap();
        assert_eq!(
            fs::read_to_string(user.join("applet.desktop")).unwrap(),
            set_hidden(ENTRY, false).unwrap()
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
