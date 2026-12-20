//! Wallpapers through hyprpaper 0.8.5 and the hyprlock background.
//!
//! Live changes use `hyprctl hyprpaper wallpaper "MONITOR,PATH,FIT"` (the
//! only request 0.8.5 accepts besides `listactive`). Persistence rewrites
//! only the keys this app owns in `hyprpaper.conf` (`path` and `fit_mode`
//! of one `wallpaper { }` block per monitor) and `hyprlock.conf` (`path`
//! inside `background { }`). Comments, `ipc`, `splash` and unknown lines
//! are kept byte for byte.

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

/// The single argument of `hyprctl hyprpaper wallpaper`.
fn ipc_argument(monitor: &str, path: &str, fit: FitMode) -> Result<String, String> {
    if !validate::monitor_name(monitor) {
        return Err(format!("invalid monitor name: {monitor:?}"));
    }
    if !validate::wallpaper_path(path) {
        return Err(format!(
            "unsupported wallpaper path ({}): {path}",
            validate::WALLPAPER_PATH_RULE
        ));
    }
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

/// Sets `key = value` inside a block: rewrites existing lines whose value
/// differs (keeping their indentation) or inserts one before the closing
/// brace.
fn set_in_block(lines: &mut Vec<String>, block: &Block, key: &str, value: &str) {
    let mut found = false;
    for line in &mut lines[block.open + 1..block.close] {
        if let Some((k, current)) = key_value(line)
            && k == key
        {
            found = true;
            if current != value {
                *line = format!("{}{key} = {value}", indent_of(line));
            }
        }
    }
    if !found {
        let indent = block_indent(lines, block);
        lines.insert(block.close, format!("{indent}{key} = {value}"));
    }
}

/// Calls `edit` for every `name { }` block, re-scanning after each call
/// because an inserted line shifts the indexes of later blocks.
fn for_each_block(
    lines: &mut Vec<String>,
    name: &str,
    mut edit: impl FnMut(&mut Vec<String>, usize),
) {
    let mut index = 0;
    while index < find_blocks(lines, name).len() {
        edit(lines, index);
        index += 1;
    }
}

fn split_lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

fn join_lines(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Points each monitor's `wallpaper { }` block at its new image, adding a
/// block for monitors that have none. `targets` is `(monitor, path)`;
/// both must already be validated.
fn rewrite_hyprpaper_conf(text: &str, targets: &[(String, String)], fit: FitMode) -> String {
    let mut lines = split_lines(text);
    for (monitor, path) in targets {
        let mut matched = false;
        for_each_block(&mut lines, "wallpaper", |lines, index| {
            let block = find_blocks(lines, "wallpaper")[index];
            if block_value(lines, &block, "monitor") != Some(monitor.as_str()) {
                return;
            }
            matched = true;
            set_in_block(lines, &block, "path", path);
            let block = find_blocks(lines, "wallpaper")[index];
            set_in_block(lines, &block, "fit_mode", fit.config_name());
        });
        if !matched {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.push("wallpaper {".into());
            lines.push(format!("    monitor = {monitor}"));
            lines.push(format!("    path = {path}"));
            lines.push(format!("    fit_mode = {}", fit.config_name()));
            lines.push("}".into());
        }
    }
    join_lines(&lines)
}

/// Sets `path` in every `background { }` block that applies to one of
/// `monitors` (or to all monitors, when the block has no `monitor`).
/// Returns the new text and how many blocks matched.
fn rewrite_hyprlock_conf(text: &str, monitors: &[String], path: &str) -> (String, usize) {
    let mut lines = split_lines(text);
    let mut matched = 0;
    for_each_block(&mut lines, "background", |lines, index| {
        let block = find_blocks(lines, "background")[index];
        let applies = match block_value(lines, &block, "monitor") {
            None | Some("") => true,
            Some(name) => monitors.iter().any(|m| m == name),
        };
        if applies {
            matched += 1;
            set_in_block(lines, &block, "path", path);
        }
    });
    if matched == 0 {
        return (text.to_owned(), 0);
    }
    (join_lines(&lines), matched)
}

/// Sets `path` in hyprlock.conf for `monitors`; returns how many
/// `background` blocks matched.
fn set_lock_screen(monitors: &[String], path: &str) -> Result<usize, String> {
    let lock = hyprlock_conf_path();
    let text = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let (updated, matched) = rewrite_hyprlock_conf(&text, monitors, path);
    if updated != text {
        system::atomic_write(&lock, updated.as_bytes())
            .map_err(|e| format!("{}: {e}", lock.display()))?;
    }
    Ok(matched)
}

/// Sets the wallpaper live on each monitor, then persists it. With
/// `lock_screen`, also returns how the hyprlock background went: the
/// wallpaper is set either way. Blocking; calls run one at a time, so
/// quick picks cannot leave the files out of step with the screen.
pub fn apply(
    monitors: &[String],
    path: &Path,
    fit: FitMode,
    lock_screen: bool,
) -> Result<Option<Result<usize, String>>, String> {
    static APPLYING: Mutex<()> = Mutex::new(());
    let _guard = APPLYING.lock().unwrap_or_else(PoisonError::into_inner);
    let path_str = path.to_str().ok_or("wallpaper path is not UTF-8")?;
    if !validate::wallpaper_path(path_str) {
        return Err(format!(
            "unsupported wallpaper path ({}): {path_str}",
            validate::WALLPAPER_PATH_RULE
        ));
    }
    if !path.is_file() {
        return Err(format!("{path_str} is not a file"));
    }
    if monitors.is_empty() {
        return Err("no monitor to set the wallpaper on".into());
    }
    for monitor in monitors {
        set_wallpaper(monitor, path_str, fit)?;
    }

    let conf = hyprpaper_conf_path();
    let text = match std::fs::read_to_string(&conf) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            "ipc = true\nsplash = false\n".to_owned()
        }
        Err(err) => return Err(format!("{}: {err}", conf.display())),
    };
    let targets: Vec<(String, String)> = monitors
        .iter()
        .map(|m| (m.clone(), path_str.to_owned()))
        .collect();
    let updated = rewrite_hyprpaper_conf(&text, &targets, fit);
    if updated != text {
        system::atomic_write(&conf, updated.as_bytes())
            .map_err(|e| format!("{}: {e}", conf.display()))?;
    }

    Ok(lock_screen.then(|| set_lock_screen(monitors, path_str)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO_HYPRPAPER: &str = "ipc = true\nsplash = false\n\nwallpaper {\n    monitor = DP-3\n    path = /home/maxgreene/Pictures/macos.png\n    fit_mode = cover\n}\n";

    fn targets(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(m, p)| (m.to_string(), p.to_string()))
            .collect()
    }

    #[test]
    fn hyprpaper_updates_existing_block_in_place() {
        let out = rewrite_hyprpaper_conf(
            REPO_HYPRPAPER,
            &targets(&[("DP-3", "/w/new.jpg")]),
            FitMode::Contain,
        );
        assert_eq!(
            out,
            "ipc = true\nsplash = false\n\nwallpaper {\n    monitor = DP-3\n    path = /w/new.jpg\n    fit_mode = contain\n}\n"
        );
    }

    #[test]
    fn hyprpaper_same_values_is_a_no_op() {
        let out = rewrite_hyprpaper_conf(
            REPO_HYPRPAPER,
            &targets(&[("DP-3", "/home/maxgreene/Pictures/macos.png")]),
            FitMode::Cover,
        );
        assert_eq!(out, REPO_HYPRPAPER);
    }

    #[test]
    fn hyprpaper_appends_block_for_new_monitor() {
        let out = rewrite_hyprpaper_conf(
            REPO_HYPRPAPER,
            &targets(&[("HDMI-A-1", "/w/b.png")]),
            FitMode::Fill,
        );
        assert!(
            out.starts_with(REPO_HYPRPAPER),
            "existing block changed:\n{out}"
        );
        assert!(out.ends_with("}\n\nwallpaper {\n    monitor = HDMI-A-1\n    path = /w/b.png\n    fit_mode = fill\n}\n"));
    }

    #[test]
    fn hyprpaper_keeps_unknown_lines_and_inserts_missing_keys() {
        let text = "# my wallpapers\nipc = true\nsplash = false\nsplash_offset = 2\n\nwallpaper{\n\tmonitor = DP-3 # main\n\ttimeout = 30\n}\nsomething_new = 1\n";
        let out = rewrite_hyprpaper_conf(text, &targets(&[("DP-3", "/w/a b.png")]), FitMode::Tile);
        assert_eq!(
            out,
            "# my wallpapers\nipc = true\nsplash = false\nsplash_offset = 2\n\nwallpaper{\n\tmonitor = DP-3 # main\n\ttimeout = 30\n\tpath = /w/a b.png\n\tfit_mode = tile\n}\nsomething_new = 1\n"
        );
    }

    #[test]
    fn hyprpaper_handles_several_monitors_and_empty_file() {
        let out = rewrite_hyprpaper_conf(
            "",
            &targets(&[("DP-1", "/w/a.png"), ("DP-2", "/w/a.png")]),
            FitMode::Cover,
        );
        assert_eq!(
            out,
            "wallpaper {\n    monitor = DP-1\n    path = /w/a.png\n    fit_mode = cover\n}\n\nwallpaper {\n    monitor = DP-2\n    path = /w/a.png\n    fit_mode = cover\n}\n"
        );
        let again = rewrite_hyprpaper_conf(&out, &targets(&[("DP-2", "/w/c.png")]), FitMode::Cover);
        assert!(again.contains("monitor = DP-1\n    path = /w/a.png"));
        assert!(again.contains("monitor = DP-2\n    path = /w/c.png"));
    }

    #[test]
    fn hyprpaper_ignores_commented_keys() {
        let text =
            "wallpaper {\n    monitor = DP-3\n    # path = /old.png\n    path = /cur.png\n}\n";
        let out = rewrite_hyprpaper_conf(text, &targets(&[("DP-3", "/new.png")]), FitMode::Cover);
        assert_eq!(
            out,
            "wallpaper {\n    monitor = DP-3\n    # path = /old.png\n    path = /new.png\n    fit_mode = cover\n}\n"
        );
    }

    const REPO_HYPRLOCK: &str = "$foreground = rgb(248, 248, 248)\n\nbackground {\n    monitor = DP-3\n    path = /home/maxgreene/Pictures/macos.jpg\n    blur_passes = 3\n}\n\ninput-field {\n    monitor = DP-3\n    placeholder_text = <i><span foreground=\"##cdd6f4\">Input Password...</span></i>\n}\n\nlabel {\n    text = cmd[update:1000] date +\"%-I:%M%p\"\n}\n";

    #[test]
    fn hyprlock_changes_only_background_path() {
        let (out, matched) = rewrite_hyprlock_conf(REPO_HYPRLOCK, &["DP-3".into()], "/w/new.png");
        assert_eq!(matched, 1);
        assert_eq!(
            out,
            REPO_HYPRLOCK.replace("/home/maxgreene/Pictures/macos.jpg", "/w/new.png")
        );
    }

    #[test]
    fn hyprlock_respects_block_monitor() {
        let text = "background {\n    monitor =\n    path = screenshot\n}\nbackground {\n    monitor = HDMI-A-1\n    path = /a.png\n}\nbackground {\n    color = rgb(0,0,0)\n}\n";
        let (out, matched) = rewrite_hyprlock_conf(text, &["DP-3".into()], "/w/x.png");
        assert_eq!(matched, 2);
        assert_eq!(
            out,
            "background {\n    monitor =\n    path = /w/x.png\n}\nbackground {\n    monitor = HDMI-A-1\n    path = /a.png\n}\nbackground {\n    color = rgb(0,0,0)\n    path = /w/x.png\n}\n"
        );
    }

    #[test]
    fn hyprlock_without_background_is_unchanged() {
        let text = "general {\n    immediate_render = true\n}\n";
        assert_eq!(
            rewrite_hyprlock_conf(text, &["DP-3".into()], "/w/x.png"),
            (text.to_owned(), 0)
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

    #[test]
    fn fit_mode_names() {
        for fit in FitMode::ALL {
            assert_eq!(FitMode::from_config(fit.config_name()), fit);
        }
        assert_eq!(FitMode::from_config("bogus"), FitMode::Cover);
    }
}
