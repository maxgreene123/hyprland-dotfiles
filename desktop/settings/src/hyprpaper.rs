//! Wallpapers through hyprpaper 0.8.5 and the hyprlock background.
//!
//! Live changes use `hyprctl hyprpaper wallpaper "MONITOR,PATH,FIT"` (the
//! only request 0.8.5 accepts besides `listactive`). Persistence rewrites
//! only the keys this app owns in `hyprpaper.conf` (`path` and `fit_mode`
//! of one `wallpaper { }` block per monitor) and `hyprlock.conf` (`path`
//! inside `background { }`). Comments, `ipc`, `splash` and unknown lines
//! are kept byte for byte.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::hypr::validate;
use crate::system;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitMode {
    Cover,
    Contain,
    Tile,
    Fill,
}

impl FitMode {
    pub const ALL: [FitMode; 4] = [
        FitMode::Cover,
        FitMode::Contain,
        FitMode::Tile,
        FitMode::Fill,
    ];

    pub fn from_config(name: &str) -> FitMode {
        match name {
            "contain" => FitMode::Contain,
            "tile" => FitMode::Tile,
            "fill" => FitMode::Fill,
            _ => FitMode::Cover,
        }
    }

    /// Name in hyprpaper.conf and settings.json.
    pub fn config_name(self) -> &'static str {
        match self {
            FitMode::Cover => "cover",
            FitMode::Contain => "contain",
            FitMode::Tile => "tile",
            FitMode::Fill => "fill",
        }
    }

    /// Name `hyprctl hyprpaper` understands. hyprctl 0.57 maps `fill` to
    /// cover, so stretching has to be sent as `stretch`.
    fn ipc_name(self) -> &'static str {
        match self {
            FitMode::Fill => "stretch",
            other => other.config_name(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FitMode::Cover => "Fill screen, crop edges",
            FitMode::Contain => "Fit inside screen",
            FitMode::Tile => "Tile",
            FitMode::Fill => "Stretch",
        }
    }
}

fn check_path(path: &str) -> Result<(), String> {
    if validate::wallpaper_path(path) {
        Ok(())
    } else {
        Err(format!(
            "unsupported wallpaper path ({}): {path}",
            validate::WALLPAPER_PATH_RULE
        ))
    }
}

/// The single argument of `hyprctl hyprpaper wallpaper`.
fn ipc_argument(monitor: &str, path: &str, fit: FitMode) -> Result<String, String> {
    if !validate::monitor_name(monitor) {
        return Err(format!("invalid monitor name: {monitor:?}"));
    }
    check_path(path)?;
    Ok(format!("{monitor},{path},{}", fit.ipc_name()))
}

fn set_wallpaper(monitor: &str, path: &str, fit: FitMode) -> Result<(), String> {
    let arg = ipc_argument(monitor, path, fit)?;
    system::run("hyprctl", &["hyprpaper", "wallpaper", &arg]).map(|_| ())
}

/// `hyprctl hyprpaper listactive` prints `MONITOR: PATH` per line.
fn parse_list_active(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once(": "))
        .filter(|(monitor, _)| validate::monitor_name(monitor.trim()))
        .map(|(monitor, path)| (monitor.trim().to_owned(), path.trim().to_owned()))
        .collect()
}

pub fn list_active() -> Result<Vec<(String, String)>, String> {
    system::run("hyprctl", &["hyprpaper", "listactive"]).map(|out| parse_list_active(&out))
}

fn hyprpaper_conf_path() -> PathBuf {
    system::hypr_dir().join("hyprpaper.conf")
}

fn hyprlock_conf_path() -> PathBuf {
    system::hypr_dir().join("hyprlock.conf")
}

// ---- hyprlang text editing ----------------------------------------------

/// Text before an unescaped `#` (hyprlang writes a literal `#` as `##`).
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            if bytes.get(i + 1) == Some(&b'#') {
                i += 2;
                continue;
            }
            return &line[..i];
        }
        i += 1;
    }
    line
}

/// `name` for a line that opens a category (`name {`).
fn block_open(line: &str) -> Option<&str> {
    let name = strip_comment(line).trim().strip_suffix('{')?.trim_end();
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .then_some(name)
}

fn is_block_close(line: &str) -> bool {
    strip_comment(line).trim() == "}"
}

/// `(key, value)` for a `key = value` line.
fn key_value(line: &str) -> Option<(&str, &str)> {
    let (key, value) = strip_comment(line).split_once('=')?;
    let key = key.trim();
    (!key.is_empty() && !key.contains(char::is_whitespace)).then(|| (key, value.trim()))
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// A top-level `name { ... }` block as line indexes (open, close).
#[derive(Clone, Copy)]
struct Block {
    open: usize,
    close: usize,
}

fn find_blocks(lines: &[String], name: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut depth = 0usize;
    let mut current: Option<usize> = None;
    for (index, line) in lines.iter().enumerate() {
        if let Some(open) = block_open(line) {
            if depth == 0 && open == name {
                current = Some(index);
            }
            depth += 1;
        } else if is_block_close(line) && depth > 0 {
            depth -= 1;
            if depth == 0
                && let Some(open) = current.take()
            {
                blocks.push(Block { open, close: index });
            }
        }
    }
    blocks
}

/// Value of `key` directly inside a block.
fn block_value<'a>(lines: &'a [String], block: &Block, key: &str) -> Option<&'a str> {
    lines[block.open + 1..block.close]
        .iter()
        .find_map(|line| key_value(line).filter(|(k, _)| *k == key).map(|(_, v)| v))
}

fn block_indent(lines: &[String], block: &Block) -> String {
    lines[block.open + 1..block.close]
        .iter()
        .find(|line| key_value(line).is_some())
        .map(|line| indent_of(line).to_owned())
        .unwrap_or_else(|| format!("{}    ", indent_of(&lines[block.open])))
}

/// The line ending new lines get: CRLF in a file that has any.
fn newline(lines: &[String]) -> &'static str {
    if lines.iter().any(|line| line.ends_with("\r\n")) {
        "\r\n"
    } else {
        "\n"
    }
}

/// Sets `key = value` inside a block: rewrites existing lines whose value
/// differs (keeping their indentation, comment and line ending) or inserts
/// one before the closing brace.
fn set_in_block(lines: &mut Vec<String>, block: &mut Block, key: &str, value: &str) {
    let mut found = false;
    for line in &mut lines[block.open + 1..block.close] {
        if let Some((k, current)) = key_value(line)
            && k == key
        {
            found = true;
            if current != value {
                let rest = &line[strip_comment(line).trim_end().len()..];
                *line = format!("{}{key} = {value}{rest}", indent_of(line));
            }
        }
    }
    if !found {
        let indent = block_indent(lines, block);
        let newline = newline(lines);
        lines.insert(block.close, format!("{indent}{key} = {value}{newline}"));
        block.close += 1;
    }
}

/// The lines of `text`, each with its own line ending; `concat` puts them
/// back together unchanged.
fn split_lines(text: &str) -> Vec<String> {
    text.split_inclusive('\n').map(str::to_owned).collect()
}

/// Points each monitor's `wallpaper { }` block at its new image, adding a
/// block for monitors that have none. `targets` is `(monitor, path)`;
/// both must already be validated.
fn rewrite_hyprpaper_conf(text: &str, targets: &[(String, String)], fit: FitMode) -> String {
    let mut lines = split_lines(text);
    for (monitor, path) in targets {
        let mut matched = false;
        // Last block first: an inserted line shifts only the blocks after it.
        for mut block in find_blocks(&lines, "wallpaper").into_iter().rev() {
            if block_value(&lines, &block, "monitor") == Some(monitor.as_str()) {
                matched = true;
                set_in_block(&mut lines, &mut block, "path", path);
                set_in_block(&mut lines, &mut block, "fit_mode", fit.config_name());
            }
        }
        if !matched {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            let newline = newline(&lines);
            if let Some(last) = lines.last_mut() {
                if !last.ends_with('\n') {
                    last.push_str(newline);
                }
                lines.push(newline.into());
            }
            for line in [
                "wallpaper {",
                &format!("    monitor = {monitor}"),
                &format!("    path = {path}"),
                &format!("    fit_mode = {}", fit.config_name()),
                "}",
            ] {
                lines.push(format!("{line}{newline}"));
            }
        }
    }
    lines.concat()
}

/// Sets `path` in every `background { }` block that applies to one of
/// `monitors`, and with `all`, in those for all monitors (no `monitor`).
/// Returns the new text and how many blocks matched.
fn rewrite_hyprlock_conf(
    text: &str,
    monitors: &[String],
    all: bool,
    path: &str,
) -> (String, usize) {
    let mut lines = split_lines(text);
    let mut matched = 0;
    for mut block in find_blocks(&lines, "background").into_iter().rev() {
        let applies = match block_value(&lines, &block, "monitor") {
            None | Some("") => all,
            Some(name) => monitors.iter().any(|m| m == name),
        };
        if applies {
            matched += 1;
            set_in_block(&mut lines, &mut block, "path", path);
        }
    }
    if matched == 0 {
        return (text.to_owned(), 0);
    }
    (lines.concat(), matched)
}

/// Sets `path` in hyprlock.conf for `monitors` (and with `all`, in blocks
/// for all monitors); returns how many `background` blocks matched.
fn set_lock_screen(monitors: &[String], all: bool, path: &str) -> Result<usize, String> {
    let lock = hyprlock_conf_path();
    let text = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let (updated, matched) = rewrite_hyprlock_conf(&text, monitors, all, path);
    if updated != text {
        system::atomic_write(&lock, updated.as_bytes())
            .map_err(|e| format!("{}: {e}", lock.display()))?;
    }
    Ok(matched)
}

/// Which pick is the newest for each monitor, for the wallpaper and for
/// the lock screen. Picks are numbered on the main thread in click order;
/// the workers that apply them may run in any order.
struct Picks {
    last: u64,
    wallpaper: BTreeMap<String, u64>,
    lock: BTreeMap<String, u64>,
    /// The newest pick with "Also use on lock screen": it owns hyprlock's
    /// `background` blocks for all monitors.
    lock_all: u64,
}

/// What of a pick is still the newest when it runs.
#[derive(Debug, PartialEq)]
struct Current {
    wallpaper: Vec<String>,
    lock: Vec<String>,
    lock_all: bool,
}

impl Picks {
    const fn new() -> Self {
        Self {
            last: 0,
            wallpaper: BTreeMap::new(),
            lock: BTreeMap::new(),
            lock_all: 0,
        }
    }

    fn pick(&mut self, monitors: Vec<String>, lock_screen: bool) -> Pick {
        self.last += 1;
        let seq = self.last;
        for monitor in &monitors {
            self.wallpaper.insert(monitor.clone(), seq);
            if lock_screen {
                self.lock.insert(monitor.clone(), seq);
            }
        }
        if lock_screen {
            self.lock_all = seq;
        }
        Pick {
            seq,
            monitors,
            lock_screen,
        }
    }

    fn current(&self, pick: &Pick) -> Current {
        let newest = |map: &BTreeMap<String, u64>| {
            pick.monitors
                .iter()
                .filter(|m| map.get(*m) == Some(&pick.seq))
                .cloned()
                .collect()
        };
        Current {
            wallpaper: newest(&self.wallpaper),
            lock: if pick.lock_screen {
                newest(&self.lock)
            } else {
                Vec::new()
            },
            lock_all: pick.lock_screen && self.lock_all == pick.seq,
        }
    }
}

static PICKS: Mutex<Picks> = Mutex::new(Picks::new());

/// One click on a wallpaper: the monitors it goes to and whether the lock
/// screen follows. Take it on the main thread, in click order.
pub struct Pick {
    seq: u64,
    monitors: Vec<String>,
    lock_screen: bool,
}

pub fn pick(monitors: Vec<String>, lock_screen: bool) -> Pick {
    PICKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pick(monitors, lock_screen)
}

/// What `apply` did.
pub struct Applied {
    /// Monitors that got the wallpaper; a newer pick took the others.
    pub monitors: Vec<String>,
    /// How the hyprlock background went, if this pick still set it.
    pub lock_screen: Option<Result<usize, String>>,
}

/// Sets the wallpaper live on each monitor of `pick`, then persists it.
/// The wallpaper is set even if the hyprlock background fails. Blocking;
/// calls run one at a time, and the part of a pick that a newer pick
/// replaced (same monitor) is skipped, so quick picks end on the newest
/// one, on screen and in the files, whatever order the workers run in.
pub fn apply(pick: &Pick, path: &Path, fit: FitMode) -> Result<Applied, String> {
    static APPLYING: Mutex<()> = Mutex::new(());
    let _guard = APPLYING.lock().unwrap_or_else(PoisonError::into_inner);
    let current = PICKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .current(pick);
    let path_str = path.to_str().ok_or("wallpaper path is not UTF-8")?;
    check_path(path_str)?;
    if !path.is_file() {
        return Err(format!("{path_str} is not a file"));
    }
    if pick.monitors.is_empty() {
        return Err("no monitor to set the wallpaper on".into());
    }
    // A monitor that fails (unplugged since the pick) ends the loop; the ones
    // already changed are still saved, so the file matches the screen.
    let mut monitors = Vec::new();
    let mut failed = None;
    for monitor in &current.wallpaper {
        match set_wallpaper(monitor, path_str, fit) {
            Ok(()) => monitors.push(monitor.clone()),
            Err(err) => {
                failed = Some(err);
                break;
            }
        }
    }

    if !monitors.is_empty() {
        let conf = hyprpaper_conf_path();
        let text = system::read_if_present(&conf)?
            .unwrap_or_else(|| "ipc = true\nsplash = false\n".to_owned());
        let targets: Vec<(String, String)> = monitors
            .iter()
            .map(|m| (m.clone(), path_str.to_owned()))
            .collect();
        let updated = rewrite_hyprpaper_conf(&text, &targets, fit);
        if updated != text {
            system::atomic_write(&conf, updated.as_bytes())
                .map_err(|e| format!("{}: {e}", conf.display()))?;
        }
    }
    if let Some(err) = failed {
        return Err(err);
    }

    let lock_screen = (!current.lock.is_empty() || current.lock_all)
        .then(|| set_lock_screen(&current.lock, current.lock_all, path_str));
    Ok(Applied {
        monitors: current.wallpaper,
        lock_screen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    const REPO_HYPRPAPER: &str = "ipc = true\nsplash = false\n\nwallpaper {\n    monitor = DP-3\n    path = /home/u/Pictures/macos.png\n    fit_mode = cover\n}\n";

    /// Only `path` and `fit_mode` of the monitor's block change; every
    /// other line stays as it was.
    #[test]
    fn hyprpaper_conf_rewrites() {
        let two = "wallpaper {\n    monitor = DP-1\n    path = /w/a.png\n    fit_mode = cover\n}\n\nwallpaper {\n    monitor = DP-2\n    path = /w/a.png\n    fit_mode = cover\n}\n";
        let custom = "# my wallpapers\nipc = true\nsplash = false\nsplash_offset = 2\n\nwallpaper{\n\tmonitor = DP-3 # main\n\ttimeout = 30\n}\nsomething_new = 1\n";
        let commented =
            "wallpaper {\n    monitor = DP-3\n    # path = /old.png\n    path = /cur.png\n}\n";
        // (what, file, (monitor, path) targets, fit, expected)
        type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)], FitMode, String);
        let cases: &[Case] = &[
            (
                "updated in place",
                REPO_HYPRPAPER,
                &[("DP-3", "/w/new.jpg")],
                FitMode::Contain,
                REPO_HYPRPAPER
                    .replace("/home/u/Pictures/macos.png", "/w/new.jpg")
                    .replace("cover", "contain"),
            ),
            (
                "same values",
                REPO_HYPRPAPER,
                &[("DP-3", "/home/u/Pictures/macos.png")],
                FitMode::Cover,
                REPO_HYPRPAPER.into(),
            ),
            (
                "new monitor",
                REPO_HYPRPAPER,
                &[("HDMI-A-1", "/w/b.png")],
                FitMode::Fill,
                format!(
                    "{REPO_HYPRPAPER}\nwallpaper {{\n    monitor = HDMI-A-1\n    path = /w/b.png\n    fit_mode = fill\n}}\n"
                ),
            ),
            (
                "unknown lines, missing keys",
                custom,
                &[("DP-3", "/w/a b.png")],
                FitMode::Tile,
                custom.replace(
                    "\ttimeout = 30\n",
                    "\ttimeout = 30\n\tpath = /w/a b.png\n\tfit_mode = tile\n",
                ),
            ),
            (
                "empty file, two monitors",
                "",
                &[("DP-1", "/w/a.png"), ("DP-2", "/w/a.png")],
                FitMode::Cover,
                two.into(),
            ),
            (
                "one of two monitors",
                two,
                &[("DP-2", "/w/c.png")],
                FitMode::Cover,
                two.replace("DP-2\n    path = /w/a.png", "DP-2\n    path = /w/c.png"),
            ),
            (
                "commented key",
                commented,
                &[("DP-3", "/new.png")],
                FitMode::Cover,
                "wallpaper {\n    monitor = DP-3\n    # path = /old.png\n    path = /new.png\n    fit_mode = cover\n}\n".into(),
            ),
        ];
        for (what, text, targets, fit, expected) in cases {
            let targets: Vec<(String, String)> = targets
                .iter()
                .map(|(m, p)| (m.to_string(), p.to_string()))
                .collect();
            assert_eq!(
                rewrite_hyprpaper_conf(text, &targets, *fit),
                *expected,
                "{what}"
            );
        }
    }

    /// A rewritten line keeps its comment, and every line its ending: CRLF
    /// stays, for new lines too, and so does a missing final newline.
    #[test]
    fn rewrites_keep_comments_and_line_endings() {
        let block = "wallpaper {\n    monitor = DP-3\n    path = /old.png  # my favourite\n    fit_mode = cover # keep\n}\n";
        let crlf = format!("ipc = true\n\n{block}").replace('\n', "\r\n");
        let no_fit = "wallpaper {\r\n    monitor = DP-3\r\n    path = /old.png\r\n}\r\n";
        let new = |text: &str| text.replace("/old.png", "/new.png");
        let added =
            "wallpaper {\n    monitor = DP-3\n    path = /new.png\n    fit_mode = cover\n}\n";
        // (what, file, path, expected)
        let cases: &[(&str, &str, &str, String)] = &[
            ("comment", block, "/new.png", new(block)),
            (
                "comment without a value",
                "wallpaper {\n monitor = DP-3\n path = # none\n fit_mode = cover\n}\n",
                "/new.png",
                "wallpaper {\n monitor = DP-3\n path = /new.png # none\n fit_mode = cover\n}\n"
                    .into(),
            ),
            ("CRLF", &crlf, "/new.png", new(&crlf)),
            (
                "CRLF, missing key",
                no_fit,
                "/new.png",
                new(no_fit).replace("new.png\r\n", "new.png\r\n    fit_mode = cover\r\n"),
            ),
            (
                "CRLF, missing block",
                "ipc = true\r\n",
                "/new.png",
                format!("ipc = true\n\n{added}").replace('\n', "\r\n"),
            ),
            (
                "same values, no final newline",
                block.trim_end(),
                "/old.png",
                block.trim_end().into(),
            ),
            (
                "no final newline",
                block.trim_end(),
                "/new.png",
                new(block.trim_end()),
            ),
            (
                "no final newline, missing block",
                "ipc = true",
                "/new.png",
                format!("ipc = true\n\n{added}"),
            ),
        ];
        for (what, text, path, expected) in cases {
            let targets = [("DP-3".to_owned(), path.to_string())];
            assert_eq!(
                rewrite_hyprpaper_conf(text, &targets, FitMode::Cover),
                *expected,
                "{what}"
            );
        }
        let lock = "background {\r\n    monitor = DP-3\r\n    path = /old.png # lock\r\n    blur_passes = 3\r\n}\r\nlabel {\r\n    text = hi\r\n}";
        assert_eq!(
            rewrite_hyprlock_conf(lock, &owned(&["DP-3"]), true, "/new.png"),
            (new(lock), 1)
        );
    }

    const REPO_HYPRLOCK: &str = "$foreground = rgb(248, 248, 248)\n\nbackground {\n    monitor = DP-3\n    path = /home/u/Pictures/macos.jpg\n    blur_passes = 3\n}\n\ninput-field {\n    monitor = DP-3\n    placeholder_text = <i><span foreground=\"##cdd6f4\">Input Password...</span></i>\n}\n\nlabel {\n    text = cmd[update:1000] date +\"%-I:%M%p\"\n}\n";

    /// Only `path` in the `background` blocks for the pick's monitors
    /// changes; blocks for all monitors (no `monitor`) only with `all`, the
    /// newest lock-screen pick.
    #[test]
    fn hyprlock_conf_rewrites() {
        let blocks = "background {\n    monitor =\n    path = screenshot\n}\nbackground {\n    monitor = HDMI-A-1\n    path = /a.png\n}\nbackground {\n    color = rgb(0,0,0)\n}\n";
        let none = "general {\n    immediate_render = true\n}\n";
        // (what, file, monitors, all, expected, matched)
        type Case<'a> = (&'a str, &'a str, &'a [&'a str], bool, String, usize);
        let cases: &[Case] = &[
            (
                "repo file",
                REPO_HYPRLOCK,
                &["DP-3"],
                true,
                REPO_HYPRLOCK.replace("/home/u/Pictures/macos.jpg", "/w/x.png"),
                1,
            ),
            (
                "all monitors",
                blocks,
                &["DP-3"],
                true,
                "background {\n    monitor =\n    path = /w/x.png\n}\nbackground {\n    monitor = HDMI-A-1\n    path = /a.png\n}\nbackground {\n    color = rgb(0,0,0)\n    path = /w/x.png\n}\n".into(),
                2,
            ),
            (
                "own monitor only",
                blocks,
                &["HDMI-A-1"],
                false,
                blocks.replace("/a.png", "/w/x.png"),
                1,
            ),
            ("no background block", none, &["DP-3"], true, none.into(), 0),
        ];
        for (what, text, monitors, all, expected, matched) in cases {
            assert_eq!(
                rewrite_hyprlock_conf(text, &owned(monitors), *all, "/w/x.png"),
                (expected.clone(), *matched),
                "{what}"
            );
        }
    }

    /// Quick picks: whatever order their workers run in, each monitor
    /// (and the lock screen) ends on the newest pick for it.
    #[test]
    fn only_the_newest_pick_per_monitor_applies() {
        let mut picks = Picks::new();
        let all = picks.pick(owned(&["DP-1", "DP-2"]), true);
        let left = picks.pick(owned(&["DP-1"]), false);
        let again = picks.pick(owned(&["DP-1"]), false);
        assert_eq!(
            picks.current(&all),
            Current {
                wallpaper: owned(&["DP-2"]),
                lock: owned(&["DP-1", "DP-2"]),
                lock_all: true,
            }
        );
        let nothing = Current {
            wallpaper: Vec::new(),
            lock: Vec::new(),
            lock_all: false,
        };
        assert_eq!(picks.current(&left), nothing);
        assert_eq!(
            picks.current(&again),
            Current {
                wallpaper: owned(&["DP-1"]),
                ..nothing
            }
        );
        // A newer lock-screen pick takes the lock screen over.
        let lock = picks.pick(owned(&["DP-2"]), true);
        let now = picks.current(&all);
        assert_eq!((now.lock, now.lock_all), (owned(&["DP-1"]), false));
        assert_eq!(
            picks.current(&lock),
            Current {
                wallpaper: owned(&["DP-2"]),
                lock: owned(&["DP-2"]),
                lock_all: true,
            }
        );
    }

    #[test]
    fn list_active_parsing() {
        let parsed =
            parse_list_active("DP-3: /home/u/Pictures/macos.png\nHDMI-A-1: /w/a b.png\ngarbage\n");
        assert_eq!(
            parsed,
            vec![
                ("DP-3".into(), "/home/u/Pictures/macos.png".into()),
                ("HDMI-A-1".into(), "/w/a b.png".into())
            ]
        );
    }

    #[test]
    fn ipc_argument_validation() {
        assert_eq!(
            ipc_argument("DP-3", "/w/a.png", FitMode::Cover).unwrap(),
            "DP-3,/w/a.png,cover"
        );
        assert_eq!(
            ipc_argument("DP-3", "/w/a.png", FitMode::Fill).unwrap(),
            "DP-3,/w/a.png,stretch"
        );
        assert!(ipc_argument("DP-3", "/w/a,b.png", FitMode::Cover).is_err());
        let err = ipc_argument("DP-3", "/w/{{x}}.png", FitMode::Cover).unwrap_err();
        assert!(err.contains("{{"), "{err}");
        assert!(ipc_argument("DP 3", "/w/a.png", FitMode::Cover).is_err());
        assert!(ipc_argument("", "/w/a.png", FitMode::Cover).is_err());
    }
}
