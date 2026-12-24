//! Wallpapers through hyprpaper 0.8.5 and the hyprlock background.
//!
//! Live changes use `hyprctl hyprpaper wallpaper "MONITOR,FILE,FIT"` (the
//! only request 0.8.5 accepts besides `listactive`), run in the image's
//! folder. Persistence rewrites only the keys this app owns in
//! `hyprpaper.conf` (`path` and `fit_mode` in a monitor's `wallpaper { }`
//! blocks) and `hyprlock.conf` (`path` inside `background { }`). Comments,
//! `ipc`, `splash` and unknown lines are kept byte for byte. A block may name
//! its monitor by description (`monitor = desc:…`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::hypr::{self, validate};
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

    /// Whether an image sent with this fit shows with it. hyprpaper 0.8.5
    /// reads a request to stretch as Cover; only the `fill` of hyprpaper.conf
    /// stretches, from the next start on.
    fn works_live(self) -> bool {
        self != FitMode::Fill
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

/// The folder to run `hyprctl hyprpaper wallpaper` in and its argument,
/// which names the image relative to that folder. hyprctl looks for its
/// own commands anywhere in the request: with a full path through a folder
/// called `instances` it lists the Hyprland instances, sets nothing and
/// still exits with 0.
fn ipc_request<'a>(
    monitor: &str,
    path: &'a str,
    fit: FitMode,
) -> Result<(&'a Path, String), String> {
    if !validate::monitor_name(monitor) && !is_request_description(monitor) {
        return Err(format!("invalid monitor name: {monitor:?}"));
    }
    check_path(path)?;
    let (dir, name) = path
        .rsplit_once('/')
        .ok_or_else(|| format!("{path} is not a full path"))?;
    let dir = Path::new(if dir.is_empty() { "/" } else { dir });
    // hyprctl trims the name and expands a `~` in front.
    let here = if name.starts_with('~') || name.trim_start() != name {
        "./"
    } else {
        ""
    };
    Ok((dir, format!("{monitor},{here}{name},{}", fit.ipc_name())))
}

fn set_wallpaper(monitor: &str, path: &str, fit: FitMode) -> Result<(), String> {
    let (dir, arg) = ipc_request(monitor, path, fit)?;
    system::run_in(dir, "hyprctl", &["hyprpaper", "wallpaper", &arg]).map(|_| ())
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

// ---- monitors by name or description --------------------------------------

/// Marks a description in a block's `monitor`.
const DESC: &str = "desc:";

/// A connected output.
#[derive(Debug, Clone, Default, PartialEq)]
struct Output {
    name: String,
    /// Make, model and serial number, as Hyprland tells its clients, but
    /// without the ` (DP-3)` they get after it.
    description: String,
}

/// The connected outputs. Without an answer from Hyprland there are no
/// descriptions, and blocks match by name only.
fn outputs() -> Vec<Output> {
    let monitors = hypr::monitors().unwrap_or_else(|err| {
        eprintln!("hyprland-settings: {err}");
        Vec::new()
    });
    let output = |monitor: hypr::MonitorInfo| Output {
        name: monitor.name,
        description: monitor.description,
    };
    monitors.into_iter().map(output).collect()
}

/// `names` as outputs, and the other connected ones.
fn split_outputs(connected: Vec<Output>, names: &[String]) -> (Vec<Output>, Vec<Output>) {
    let of_name = |name: &String| {
        let found = connected.iter().find(|output| output.name == *name);
        found.cloned().unwrap_or_else(|| Output {
            name: name.clone(),
            ..Output::default()
        })
    };
    let targets = names.iter().map(of_name).collect();
    let others = connected.iter().filter(|o| !names.contains(&o.name));
    (targets, others.cloned().collect())
}

impl Output {
    /// Whether hyprpaper 0.8.5 uses a block with `monitor = value` for this
    /// output: its name, or `desc:` and the start of its description.
    fn is_hyprpapers(&self, value: &str) -> bool {
        value == self.name
            || (!is_wildcard(value) && format!("{DESC}{}", self.description).starts_with(value))
    }

    /// The same for hyprlock 0.9.8, which does not need the `desc:` and
    /// does not cut the name off the description.
    fn is_hyprlocks(&self, value: &str) -> bool {
        let description = format!("{} ({})", self.description, self.name);
        value == self.name
            || description.starts_with(value)
            || format!("{DESC}{description}").starts_with(value)
    }
}

/// A block with this `monitor` is for every output without one of its own.
fn is_wildcard(value: &str) -> bool {
    value.is_empty() || value == "*"
}

/// `desc:` and a description that can go in a request: hyprctl splits it at
/// commas, and looks for its own commands after a slash.
fn is_request_description(name: &str) -> bool {
    name.strip_prefix(DESC).is_some_and(|description| {
        !description.is_empty()
            && !description.contains(|c: char| matches!(c, ',' | '/') || c.is_control())
    })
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

/// Whether the last block of a file is not closed (a file cut in half).
fn is_cut_off(lines: &[String]) -> bool {
    let depth = lines.iter().fold(0usize, |depth, line| {
        if block_open(line).is_some() {
            depth + 1
        } else {
            depth.saturating_sub(is_block_close(line).into())
        }
    });
    depth > 0
}

/// Value of `key` directly inside a block; hyprlang uses the last one.
fn block_value<'a>(lines: &'a [String], block: &Block, key: &str) -> Option<&'a str> {
    lines[block.open + 1..block.close]
        .iter()
        .rev()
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

/// `monitor` of a block; empty if it has none.
fn block_monitor<'a>(lines: &'a [String], block: &Block) -> &'a str {
    block_value(lines, block, "monitor").unwrap_or("")
}

/// Adds a block at the end, after a blank line.
fn append_block(lines: &mut Vec<String>, block: Vec<String>) {
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let newline = newline(lines);
    if let Some(last) = lines.last_mut() {
        if !last.ends_with('\n') {
            last.push_str(newline);
        }
        lines.push(newline.into());
    }
    lines.extend(block);
}

/// Puts the image and the fit of `output` in its `wallpaper { }` blocks, or
/// in a new one; without a `path` it keeps the image it has there. Both must
/// be valid. hyprpaper uses the first block that names the output, else one
/// for all outputs. A block that one of `others` uses too stays as it is,
/// and a new one goes before it. In a file whose last block is not closed, a
/// new one at the end would be inside that: an error, and nothing changes.
fn set_output(
    lines: &mut Vec<String>,
    output: &Output,
    others: &[Output],
    path: Option<&str>,
    fit: FitMode,
) -> Result<(), String> {
    let blocks = find_blocks(lines, "wallpaper");
    let (mut own, shared): (Vec<Block>, Vec<Block>) = blocks
        .iter()
        .filter(|block| output.is_hyprpapers(block_monitor(lines, block)))
        .partition(|block| {
            let monitor = block_monitor(lines, block);
            !others.iter().any(|other| other.is_hyprpapers(monitor))
        });
    let shared = shared
        .into_iter()
        .find(|shared| own.first().is_none_or(|own| shared.open < own.open));
    // Last block first: an inserted line shifts only the blocks after it.
    for block in own.iter_mut().rev() {
        if let Some(path) = path {
            set_in_block(lines, block, "path", path);
        }
        set_in_block(lines, block, "fit_mode", fit.config_name());
    }
    if !own.is_empty() && shared.is_none() {
        return Ok(());
    }
    // The block the output has used so far.
    let used = shared.or_else(|| {
        let for_all =
            |block: &&Block| block_value(lines, block, "monitor").is_some_and(is_wildcard);
        blocks.iter().find(for_all).copied()
    });
    let newline = newline(lines);
    let mut new: Vec<String> = match (path, used) {
        (Some(path), _) => [
            "wallpaper {",
            &format!("    monitor = {}", output.name),
            &format!("    path = {path}"),
            &format!("    fit_mode = {}", fit.config_name()),
            "}",
        ]
        .map(|line| format!("{line}{newline}"))
        .to_vec(),
        (None, Some(used)) => {
            let mut copy = lines[used.open..=used.close].to_vec();
            let mut block = Block {
                open: 0,
                close: copy.len() - 1,
            };
            set_in_block(&mut copy, &mut block, "monitor", &output.name);
            set_in_block(&mut copy, &mut block, "fit_mode", fit.config_name());
            if let Some(last) = copy.last_mut().filter(|last| !last.ends_with('\n')) {
                last.push_str(newline);
            }
            copy
        }
        (None, None) => return Ok(()),
    };
    match shared {
        Some(shared) => {
            new.push(newline.into());
            lines.splice(shared.open..shared.open, new);
        }
        None if is_cut_off(lines) => {
            return Err(format!(
                "not saved: a block in {} has no closing }}",
                system::display_path(&hyprpaper_conf_path())
            ));
        }
        None => append_block(lines, new),
    }
    Ok(())
}

/// Whether hyprpaper.conf has an image for `output`.
fn has_block(lines: &[String], output: &Output) -> bool {
    find_blocks(lines, "wallpaper").iter().any(|block| {
        let monitor = block_value(lines, block, "monitor");
        monitor.is_some_and(|m| is_wildcard(m) || output.is_hyprpapers(m))
    })
}

/// The names to send a new image for `output` under, in order. hyprpaper
/// shows the first of its settings that names the output: the blocks of
/// hyprpaper.conf, then the requests. A request replaces only the setting
/// with the very same name, and goes last. So a block for the description
/// needs a request of its own, and the setting that shows now is replaced
/// last, or another one's old image would come up. `None` if hyprpaper shows
/// the image only after a restart: the block has just the start of the
/// description, or is for one of `others` too.
fn request_names(lines: &[String], output: &Output, others: &[Output]) -> Option<Vec<String>> {
    let mut names: Vec<&str> = Vec::new();
    for block in find_blocks(lines, "wallpaper") {
        let monitor = block_monitor(lines, &block);
        if output.is_hyprpapers(monitor) && !names.contains(&monitor) {
            names.push(monitor);
        }
    }
    if !names.contains(&output.name.as_str()) {
        names.push(&output.name);
    }
    let can_replace = |name: &str| {
        name == output.name
            || (name.strip_prefix(DESC) == Some(output.description.as_str())
                && is_request_description(name)
                && !others.iter().any(|other| other.is_hyprpapers(name)))
    };
    let replaceable = names.iter().all(|name| can_replace(name));
    replaceable.then(|| names.iter().rev().map(|name| (*name).to_owned()).collect())
}

/// Shows an image on `output`; `lines` is the hyprpaper.conf the running
/// hyprpaper has read. `false` if it takes a restart of hyprpaper.
fn show(
    lines: &[String],
    output: &Output,
    others: &[Output],
    path: &str,
    fit: FitMode,
) -> Result<bool, String> {
    let Some(names) = request_names(lines, output, others) else {
        return Ok(false);
    };
    for name in names {
        set_wallpaper(&name, path, fit)?;
    }
    Ok(true)
}

/// Writes `lines` to hyprpaper.conf unless that is what it has (`text`).
fn save_hyprpaper_conf(text: &str, lines: &[String]) -> Result<(), String> {
    let updated = lines.concat();
    if updated == text {
        return Ok(());
    }
    let conf = hyprpaper_conf_path();
    system::atomic_write(&conf, updated.as_bytes()).map_err(|e| format!("{}: {e}", conf.display()))
}

/// The text of hyprpaper.conf, or what a new one starts with.
fn read_hyprpaper_conf() -> Result<String, String> {
    let text = system::read_if_present(&hyprpaper_conf_path())?;
    Ok(text.unwrap_or_else(|| "ipc = true\nsplash = false\n".to_owned()))
}

/// Sets `path` in every `background { }` block that applies to one of
/// `monitors`, and with `all`, in those for all monitors (no `monitor`).
/// Returns the new text and how many blocks matched.
fn rewrite_hyprlock_conf(
    text: &str,
    monitors: &[Output],
    all: bool,
    path: &str,
) -> (String, usize) {
    let mut lines = split_lines(text);
    let mut matched = 0;
    for mut block in find_blocks(&lines, "background").into_iter().rev() {
        let applies = match block_value(&lines, &block, "monitor") {
            None | Some("") => all,
            Some(name) => monitors.iter().any(|m| m.is_hyprlocks(name)),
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
fn set_lock_screen(monitors: &[Output], all: bool, path: &str) -> Result<usize, String> {
    let lock = hyprlock_conf_path();
    let text = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let (updated, matched) = rewrite_hyprlock_conf(&text, monitors, all, path);
    if updated != text {
        system::atomic_write(&lock, updated.as_bytes())
            .map_err(|e| format!("{}: {e}", lock.display()))?;
    }
    Ok(matched)
}

/// Which pick is the newest for each monitor, for the wallpaper, its fit
/// and the lock screen. Picks are numbered on the main thread in click
/// order; the workers that apply them may run in any order.
struct Picks {
    last: u64,
    wallpaper: BTreeMap<String, u64>,
    fit: BTreeMap<String, (u64, FitMode)>,
    lock: BTreeMap<String, u64>,
    /// The newest pick with "Also use on lock screen": it owns hyprlock's
    /// `background` blocks for all monitors.
    lock_all: u64,
}

/// What of a pick is still the newest when it runs.
#[derive(Debug, PartialEq)]
struct Current {
    /// With the newest fit, maybe from a later change.
    wallpaper: Vec<(String, FitMode)>,
    lock: Vec<String>,
    lock_all: bool,
}

impl Picks {
    const fn new() -> Self {
        Self {
            last: 0,
            wallpaper: BTreeMap::new(),
            fit: BTreeMap::new(),
            lock: BTreeMap::new(),
            lock_all: 0,
        }
    }

    fn pick(&mut self, monitors: Vec<String>, fit: FitMode, lock_screen: bool) -> Pick {
        let pick = self.pick_fit(monitors, fit);
        for monitor in &pick.monitors {
            self.wallpaper.insert(monitor.clone(), pick.seq);
            if lock_screen {
                self.lock.insert(monitor.clone(), pick.seq);
            }
        }
        if lock_screen {
            self.lock_all = pick.seq;
        }
        Pick {
            lock_screen,
            ..pick
        }
    }

    fn pick_fit(&mut self, monitors: Vec<String>, fit: FitMode) -> Pick {
        self.last += 1;
        for monitor in &monitors {
            self.fit.insert(monitor.clone(), (self.last, fit));
        }
        Pick {
            seq: self.last,
            monitors,
            lock_screen: false,
        }
    }

    fn current(&self, pick: &Pick) -> Current {
        let newest = |map: &BTreeMap<String, u64>| -> Vec<String> {
            pick.monitors
                .iter()
                .filter(|m| map.get(*m) == Some(&pick.seq))
                .cloned()
                .collect()
        };
        Current {
            wallpaper: newest(&self.wallpaper)
                .into_iter()
                .filter_map(|m| self.fit.get(&m).map(|(_, fit)| (m.clone(), *fit)))
                .collect(),
            lock: if pick.lock_screen {
                newest(&self.lock)
            } else {
                Vec::new()
            },
            lock_all: pick.lock_screen && self.lock_all == pick.seq,
        }
    }

    /// The monitors that still wait for the fit of `pick`.
    fn current_fit(&self, pick: &Pick) -> Vec<(String, FitMode)> {
        let fits = pick.monitors.iter().filter_map(|m| {
            let (seq, fit) = self.fit.get(m)?;
            (*seq == pick.seq).then(|| (m.clone(), *fit))
        });
        fits.collect()
    }
}

static PICKS: Mutex<Picks> = Mutex::new(Picks::new());

fn picks() -> MutexGuard<'static, Picks> {
    PICKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One click on a wallpaper, or a new fit: the monitors it goes to and
/// whether the lock screen follows. Take it on the main thread, in click
/// order.
pub struct Pick {
    seq: u64,
    monitors: Vec<String>,
    lock_screen: bool,
}

/// A wallpaper for `monitors`, for `apply`.
pub fn pick(monitors: Vec<String>, fit: FitMode, lock_screen: bool) -> Pick {
    picks().pick(monitors, fit, lock_screen)
}

/// A new fit for the wallpapers of `monitors`, for `apply_fit`.
pub fn pick_fit(monitors: Vec<String>, fit: FitMode) -> Pick {
    picks().pick_fit(monitors, fit)
}

/// Held while a pick is applied: one at a time.
static APPLYING: Mutex<()> = Mutex::new(());

/// What `apply` did.
pub struct Applied {
    /// Monitors that show the wallpaper; a newer pick took the others.
    pub monitors: Vec<String>,
    /// Monitors that show it only after hyprpaper restarts (`request_names`),
    /// or once it runs.
    pub after_restart: Vec<String>,
    /// A monitor shows it, but with its fit only after hyprpaper restarts.
    pub fit_after_restart: bool,
    /// How the hyprlock background went, if this pick still set it.
    pub lock_screen: Option<Result<usize, String>>,
}

/// Sets the wallpaper live on each monitor of `pick`, then persists it.
/// The wallpaper is set even if the hyprlock background fails. Blocking;
/// calls run one at a time, and the part of a pick that a newer pick
/// replaced (same monitor) is skipped, so quick picks end on the newest
/// one, on screen and in the files, whatever order the workers run in.
pub fn apply(pick: &Pick, path: &Path) -> Result<Applied, String> {
    let _guard = APPLYING.lock().unwrap_or_else(PoisonError::into_inner);
    let current = picks().current(pick);
    let path_str = path.to_str().ok_or("wallpaper path is not UTF-8")?;
    check_path(path_str)?;
    if !path.is_file() {
        return Err(format!("{path_str} is not a file"));
    }
    if pick.monitors.is_empty() {
        return Err("no monitor to set the wallpaper on".into());
    }
    let connected = outputs();
    let lines = split_lines(&read_hyprpaper_conf().unwrap_or_default());
    let names: Vec<String> = current.wallpaper.iter().map(|(m, _)| m.clone()).collect();
    let (targets, others) = split_outputs(connected.clone(), &names);
    let targets = targets
        .iter()
        .zip(current.wallpaper.iter().map(|(_, fit)| *fit));
    let mut applied = Applied {
        monitors: Vec::new(),
        after_restart: Vec::new(),
        fit_after_restart: false,
        lock_screen: None,
    };
    // A monitor that fails (unplugged since the pick) ends the loop; the ones
    // already changed are still saved, so the file matches the screen.
    let mut changed = Vec::new();
    let mut failed = None;
    for (output, fit) in targets {
        match show(&lines, output, &others, path_str, fit) {
            Ok(true) => {
                applied.monitors.push(output.name.clone());
                applied.fit_after_restart |= !fit.works_live();
            }
            Ok(false) => applied.after_restart.push(output.name.clone()),
            // hyprpaper does not run: it reads the file when it starts.
            Err(_) if list_active().is_err() => applied.after_restart.push(output.name.clone()),
            Err(err) => {
                failed = Some(err);
                break;
            }
        }
        changed.push((output, fit));
    }

    if !changed.is_empty() {
        // Read again: hyprpaper may have taken a while, and the file may have
        // been edited since.
        let text = read_hyprpaper_conf()?;
        let mut lines = split_lines(&text);
        for (output, fit) in changed {
            set_output(&mut lines, output, &others, Some(path_str), fit)?;
        }
        save_hyprpaper_conf(&text, &lines)?;
    }
    if let Some(err) = failed {
        return Err(err);
    }

    if !current.lock.is_empty() || current.lock_all {
        let (locks, _) = split_outputs(connected, &current.lock);
        applied.lock_screen = Some(set_lock_screen(&locks, current.lock_all, path_str));
    }
    Ok(applied)
}

/// Gives the wallpapers of the monitors of `pick` a new fit: in
/// hyprpaper.conf, whether hyprpaper runs or not, and then on screen. The
/// images stay, the lock screen too. Blocking, in turn with `apply`. `false`
/// if a monitor shows it only after hyprpaper restarts.
pub fn apply_fit(pick: &Pick) -> Result<bool, String> {
    let _guard = APPLYING.lock().unwrap_or_else(PoisonError::into_inner);
    let current = picks().current_fit(pick);
    if pick.monitors.is_empty() {
        return Err("no monitor to set it for".into());
    }
    if current.is_empty() {
        return Ok(true); // newer picks replaced all of it
    }
    let names: Vec<String> = current.iter().map(|(m, _)| m.clone()).collect();
    let (targets, others) = split_outputs(outputs(), &names);
    let active = list_active();
    let image = |output: &Output| {
        let mut active = active.iter().flatten();
        let shown = active.find(|(monitor, _)| *monitor == output.name);
        shown.map(|(_, path)| path.as_str())
    };
    let text = read_hyprpaper_conf()?;
    let before = split_lines(&text);
    let mut lines = before.clone();
    for (output, (_, fit)) in targets.iter().zip(&current) {
        // Without a block, the image on screen gets one.
        let new =
            image(output).filter(|path| !has_block(&lines, output) && check_path(path).is_ok());
        set_output(&mut lines, output, &others, new, *fit)?;
    }
    save_hyprpaper_conf(&text, &lines)?;

    let mut shown = true;
    let mut failed = active.as_ref().err().cloned();
    for (output, (_, fit)) in targets.iter().zip(&current) {
        let Some(path) = image(output) else { continue };
        match show(&before, output, &others, path, *fit) {
            Ok(live) => shown &= live && fit.works_live(),
            Err(err) => failed = Some(err),
        }
    }
    match failed {
        Some(err) => Err(format!("saved, but not on screen: {err}")),
        None => Ok(shown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn output(name: &str, description: &str) -> Output {
        Output {
            name: name.into(),
            description: description.into(),
        }
    }

    /// `text` with the image and fit of each `(monitor, path)`.
    fn rewrite_hyprpaper_conf(text: &str, targets: &[(&str, &str)], fit: FitMode) -> String {
        let mut lines = split_lines(text);
        for (monitor, path) in targets {
            set_output(&mut lines, &output(monitor, ""), &[], Some(path), fit).unwrap();
        }
        lines.concat()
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
            assert_eq!(
                rewrite_hyprpaper_conf(text, targets, *fit),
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
            assert_eq!(
                rewrite_hyprpaper_conf(text, &[("DP-3", path)], FitMode::Cover),
                *expected,
                "{what}"
            );
        }
        let lock = "background {\r\n    monitor = DP-3\r\n    path = /old.png # lock\r\n    blur_passes = 3\r\n}\r\nlabel {\r\n    text = hi\r\n}";
        assert_eq!(
            rewrite_hyprlock_conf(lock, &[output("DP-3", "")], true, "/new.png"),
            (new(lock), 1)
        );
    }

    /// A new block at the end of a file cut in half would be inside the open
    /// one, where hyprpaper reads it as errors and shows the old image. A
    /// block that is whole can still change.
    #[test]
    fn a_file_cut_in_half_gets_no_new_block() {
        let cut = "ipc = true\n\nwallpaper {\n    monitor = DP-3\n    path = /a.png\n";
        let set = |name: &str, text: &str| {
            let mut lines = split_lines(text);
            let new = Some("/new.png");
            let result = set_output(&mut lines, &output(name, ""), &[], new, FitMode::Cover);
            (result.is_ok(), lines.concat())
        };
        for text in [cut, &format!("{cut}}}\n\nwallpaper {{")] {
            assert_eq!(set("DP-4", text), (false, text.to_owned()), "{text}");
        }
        let (saved, text) = set("DP-3", &format!("{cut}}}\n\nwallpaper {{"));
        assert!(saved && text.contains("path = /new.png\n    fit_mode = cover\n}\n"));
    }

    const REPO_HYPRLOCK: &str = "$foreground = rgb(248, 248, 248)\n\nbackground {\n    monitor =\n    path = /home/u/Pictures/macos.jpg\n    blur_passes = 3\n}\n\ninput-field {\n    monitor =\n    placeholder_text = <i><span foreground=\"##cdd6f4\">Input Password...</span></i>\n}\n\nlabel {\n    text = cmd[update:1000] date +\"%-I:%M%p\"\n}\n";

    /// Only `path` in the `background` blocks for the pick's monitors
    /// changes; blocks for all monitors (no `monitor`) only with `all`, the
    /// newest lock-screen pick.
    #[test]
    fn hyprlock_conf_rewrites() {
        let blocks = "background {\n    monitor =\n    path = screenshot\n}\nbackground {\n    monitor = HDMI-A-1\n    path = /a.png\n}\nbackground {\n    color = rgb(0,0,0)\n}\n";
        let none = "general {\n    immediate_render = true\n}\n";
        let by_description = "background {\n    monitor = desc:ASUSTek COMPUTER INC VG259QM\n    path = /a.png\n}\nbackground {\n    monitor = desc:ASUSTek COMPUTER INC VG259QM N2 (DP-3)\n    path = /a.png\n}\nbackground {\n    monitor = ASUSTek\n    path = /a.png\n}\nbackground {\n    monitor = DP-3\n    path = /a.png\n}\nbackground {\n    monitor = desc:Dell Inc. U2720Q\n    path = /b.png\n}\nbackground {\n    monitor =\n    path = /c.png\n}\n";
        let connected = [
            output("DP-3", "ASUSTek COMPUTER INC VG259QM N2"),
            output("HDMI-A-1", "Dell Inc. U2720Q ABC"),
        ];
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
            // By description, with or without `desc:`; a block for all
            // others stays.
            (
                "description",
                by_description,
                &["DP-3"],
                false,
                by_description.replace("/a.png", "/w/x.png"),
                4,
            ),
            // hyprlang takes the last value of a key given twice.
            (
                "monitor given twice",
                "background {\n    monitor = DP-1\n    monitor = DP-3\n    path = /a.png\n}\n",
                &["DP-3"],
                false,
                "background {\n    monitor = DP-1\n    monitor = DP-3\n    path = /w/x.png\n}\n"
                    .into(),
                1,
            ),
        ];
        for (what, text, monitors, all, expected, matched) in cases {
            let (monitors, _) = split_outputs(connected.to_vec(), &owned(monitors));
            assert_eq!(
                rewrite_hyprlock_conf(text, &monitors, *all, "/w/x.png"),
                (expected.clone(), *matched),
                "{what}"
            );
        }
    }

    const ASUS: &str = "ASUSTek COMPUTER INC VG259QM N2";

    fn block(monitor: &str, path: &str, fit: &str) -> String {
        format!(
            "wallpaper {{\n    monitor = {monitor}\n    path = {path}\n    fit_mode = {fit}\n}}\n"
        )
    }

    /// A block that names the monitor by its description is that monitor's.
    /// hyprpaper uses the first match, so one that another monitor uses too
    /// gets the monitor's own block in front of it.
    #[test]
    fn hyprpaper_conf_blocks_by_description() {
        let dp3 = output("DP-3", ASUS);
        let dell = [output("HDMI-A-1", "Dell Inc. U2720Q ABC")];
        let twin = [output("DP-4", "ASUSTek COMPUTER INC VG259QM N3")];
        let full = format!("desc:{ASUS}");
        let (new, old) = ("/w/n.png", "/w/o.png");
        // (what, other outputs, file, expected)
        type Case<'a> = (&'a str, &'a [Output], String, String);
        let cases: &[Case] = &[
            (
                "whole description, a stale block for the name after it",
                &dell,
                block(&full, old, "cover") + &block("DP-3", old, "cover"),
                block(&full, new, "tile") + &block("DP-3", new, "tile"),
            ),
            (
                "start of the description",
                &dell,
                block("desc:ASUSTek", old, "cover"),
                block("desc:ASUSTek", new, "tile"),
            ),
            (
                "another monitor's, other case, no `desc:`, name in it",
                &dell,
                ["desc:Dell", "desc:asustek", ASUS, "desc:ASUSTek (DP-3)"]
                    .map(|monitor| block(monitor, old, "cover"))
                    .concat(),
                ["desc:Dell", "desc:asustek", ASUS, "desc:ASUSTek (DP-3)"]
                    .map(|monitor| block(monitor, old, "cover"))
                    .concat()
                    + "\n"
                    + &block("DP-3", new, "tile"),
            ),
            (
                "shared with another monitor",
                &twin,
                format!("ipc = true\n{}", block("desc:ASUSTek", old, "cover")),
                format!(
                    "ipc = true\n{}\n{}",
                    block("DP-3", new, "tile"),
                    block("desc:ASUSTek", old, "cover")
                ),
            ),
            (
                "shared, after the block for the name",
                &twin,
                block("DP-3", old, "cover") + &block("desc:ASUSTek", old, "cover"),
                block("DP-3", new, "tile") + &block("desc:ASUSTek", old, "cover"),
            ),
        ];
        for (what, others, text, expected) in cases {
            let mut lines = split_lines(text);
            set_output(&mut lines, &dp3, others, Some(new), FitMode::Tile).unwrap();
            assert_eq!(lines.concat(), *expected, "{what}");
        }
    }

    /// A new fit leaves the image in the file, and gives a monitor that uses
    /// a block for all monitors a copy of it.
    #[test]
    fn a_new_fit_keeps_the_image() {
        let dp3 = output("DP-3", ASUS);
        let others = [output("DP-4", "ASUSTek COMPUTER INC VG259QM N3")];
        let slides = "wallpaper {\n    monitor = *\n    path = /slides\n    timeout = 60\n}";
        let own_slides = "wallpaper {\n    monitor = DP-3\n    path = /slides\n    timeout = 60\n    fit_mode = contain\n}\n";
        let shared = block("desc:ASUSTek", "/w/a.png", "cover");
        // (what, file, expected)
        let cases: &[(&str, String, String)] = &[
            (
                "own block",
                REPO_HYPRPAPER.into(),
                REPO_HYPRPAPER.replace("cover", "contain"),
            ),
            (
                "block for all",
                slides.into(),
                format!("{slides}\n\n{own_slides}"),
            ),
            (
                "block for some",
                shared.clone(),
                block("DP-3", "/w/a.png", "contain") + "\n" + &shared,
            ),
            ("no block", "ipc = true\n".into(), "ipc = true\n".into()),
        ];
        for (what, text, expected) in cases {
            let mut lines = split_lines(text);
            assert_eq!(has_block(&lines, &dp3), *what != "no block", "{what}");
            set_output(&mut lines, &dp3, &others, None, FitMode::Contain).unwrap();
            assert_eq!(lines.concat(), *expected, "{what}");
        }
    }

    /// Checked with hyprpaper 0.8.5's own config and matching code: after
    /// these requests in this order, the new image shows, and no other one
    /// comes up in between.
    #[test]
    fn requests_replace_every_setting_for_the_monitor() {
        let dp3 = output("DP-3", ASUS);
        let twin = output("DP-4", ASUS);
        let full = format!("desc:{ASUS}");
        let names = |monitors: &[&str], others: &[Output]| {
            let blocks = monitors.iter().map(|m| block(m, "/w/a.png", "cover"));
            let text: String = blocks.collect();
            request_names(&split_lines(&text), &dp3, others)
        };
        assert_eq!(names(&[], &[]), Some(owned(&["DP-3"])));
        assert_eq!(names(&["*", "DP-4"], &[]), Some(owned(&["DP-3"])));
        assert_eq!(names(&[&full], &[]), Some(owned(&["DP-3", &full])));
        assert_eq!(
            names(&[&full, "DP-3", &full], &[]),
            Some(owned(&["DP-3", &full]))
        );
        assert_eq!(names(&["DP-3", &full], &[]), Some(owned(&[&full, "DP-3"])));
        // Not replaceable: hyprpaper knows no monitor by this name.
        assert_eq!(names(&["DP-3", "desc:ASUSTek"], &[]), None);
        assert_eq!(names(&[&full], &[twin]), None);

        let (_, request) = ipc_request(&full, "/w/a.png", FitMode::Tile).unwrap();
        assert_eq!(request, format!("{full},a.png,tile"));
        for name in ["desc:", "desc:a,b", "desc:x/instances"] {
            assert!(ipc_request(name, "/w/a.png", FitMode::Tile).is_err());
        }
    }

    /// Quick picks: whatever order their workers run in, each monitor
    /// (and the lock screen) ends on the newest pick for it, with the
    /// newest fit.
    #[test]
    fn only_the_newest_pick_per_monitor_applies() {
        use FitMode::{Contain, Cover, Tile};
        let mut picks = Picks::new();
        let all = picks.pick(owned(&["DP-1", "DP-2"]), Cover, true);
        let left = picks.pick(owned(&["DP-1"]), Cover, false);
        let again = picks.pick(owned(&["DP-1"]), Cover, false);
        assert_eq!(
            picks.current(&all),
            Current {
                wallpaper: vec![("DP-2".into(), Cover)],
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
                wallpaper: vec![("DP-1".into(), Cover)],
                ..nothing
            }
        );
        // A new fit takes no wallpaper pick over, only its fit.
        let fit = picks.pick_fit(owned(&["DP-1", "DP-2"]), Contain);
        let fit_left = picks.pick_fit(owned(&["DP-1"]), Tile);
        assert_eq!(picks.current(&again).wallpaper, [("DP-1".into(), Tile)]);
        assert_eq!(picks.current(&all).wallpaper, [("DP-2".into(), Contain)]);
        assert_eq!(picks.current_fit(&fit), [("DP-2".into(), Contain)]);
        assert_eq!(picks.current_fit(&fit_left), [("DP-1".into(), Tile)]);
        // A newer lock-screen pick takes the lock screen over.
        let lock = picks.pick(owned(&["DP-2"]), Cover, true);
        let now = picks.current(&all);
        assert_eq!((now.lock, now.lock_all), (owned(&["DP-1"]), false));
        assert_eq!(
            picks.current(&lock),
            Current {
                wallpaper: vec![("DP-2".into(), Cover)],
                lock: owned(&["DP-2"]),
                lock_all: true,
            }
        );
    }

    /// hyprpaper may take a while to answer: an edit of hyprpaper.conf in
    /// that time stays.
    #[test]
    fn an_edit_during_the_live_change_is_kept() {
        let dir = system::scratch_dir("edited");
        let hypr = dir.join("config/hypr");
        std::fs::create_dir_all(&hypr).unwrap();
        std::fs::write(hypr.join("hyprpaper.conf"), REPO_HYPRPAPER).unwrap();
        let edit = "case \"$*\" in *wallpaper*) echo '# mine' >> \"$HOME/config/hypr/hyprpaper.conf\";; *) echo '[]';; esac";
        crate::pages::testing::stub(&dir, "hyprctl", edit);
        system::gtk_child("hyprpaper::tests::child_edited", &dir);
    }

    #[test]
    #[ignore = "run in a child process by an_edit_during_the_live_change_is_kept"]
    fn child_edited() {
        assert!(system::is_gtk_child(), "only run as a child");
        let image = system::home_dir().join("new.png");
        std::fs::write(&image, "").unwrap();
        let new = REPO_HYPRPAPER.replace("/home/u/Pictures/macos.png", image.to_str().unwrap());
        apply(&pick(vec!["DP-3".into()], FitMode::Cover, false), &image).unwrap();
        let conf = std::fs::read_to_string(hyprpaper_conf_path()).unwrap();
        assert_eq!(conf, format!("{new}# mine\n"));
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
    fn ipc_request_validation() {
        let request = |path, fit| {
            ipc_request("DP-3", path, fit).map(|(dir, arg)| (dir.to_str().unwrap().to_owned(), arg))
        };
        let ok = |dir: &str, arg: &str| Ok((dir.to_owned(), arg.to_owned()));
        assert_eq!(
            request("/w/a.png", FitMode::Cover),
            ok("/w", "DP-3,a.png,cover")
        );
        assert_eq!(
            request("/w/a.png", FitMode::Fill),
            ok("/w", "DP-3,a.png,stretch")
        );
        assert_eq!(
            request("/a b.png", FitMode::Tile),
            ok("/", "DP-3,a b.png,tile")
        );
        assert!(request("/w/a,b.png", FitMode::Cover).is_err());
        let err = request("/w/{{x}}.png", FitMode::Cover).unwrap_err();
        assert!(err.contains("{{"), "{err}");
        assert!(ipc_request("DP 3", "/w/a.png", FitMode::Cover).is_err());
        assert!(ipc_request("", "/w/a.png", FitMode::Cover).is_err());
    }

    /// hyprctl runs `instances` or `--batch` instead of the request when
    /// it finds one after a slash, so no path may bring one in.
    #[test]
    fn a_path_never_looks_like_another_hyprctl_command() {
        for path in [
            "/games/instances/one/shot.png",
            "/w/instances.png",
            "/w/--batch.png",
            "/w/~instances.png",
            "/w/ instances.png",
        ] {
            let (dir, arg) = ipc_request("DP-3", path, FitMode::Cover).unwrap();
            let request = format!("/hyprpaper wallpaper {arg}");
            assert!(!request.contains("/instances"), "{request}");
            assert!(!request.contains("/--batch"), "{request}");
            // The name is still the same file, and no `~` is expanded.
            let name = arg.split(',').nth(1).unwrap();
            assert!(!name.starts_with(['~', ' ']), "{request}");
            assert_eq!(dir.join(name).components().as_path(), Path::new(path));
        }
    }
}
