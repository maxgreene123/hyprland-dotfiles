//! Hyprland: `hyprctl` wrappers and the `generated.lua` writer.
//!
//! Settings become Lua in `render`; the same Lua is written to
//! `~/.config/hypr/generated.lua` (loaded by hyprland.lua) and applied live
//! with `hyprctl eval`. Numbers are clamped and every string is checked by
//! `validate` and escaped by `lua_str`, so no free text reaches Lua.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use serde::Deserialize;

use crate::store::{MonitorOverride, Settings, Store};
use crate::{gamma, system, task};

/// Turns the vibrance shader on at login (`hl.exec_cmd` runs through
/// `sh -c`, which expands `$HOME`) and after a reload; the same script as
/// the keybinds.
const VIBRANCE_ON: &str = "\"$HOME\"/.config/hypr/scripts/vibrance.sh on";

/// Strict whitelists for every string that may reach Lua, a shell, or a
/// hyprlang config file.
pub mod validate {
    fn all_chars(s: &str, ok: impl Fn(char) -> bool) -> bool {
        s.chars().all(ok)
    }

    fn hex(s: &str, len: usize) -> bool {
        s.len() == len && all_chars(s, |c| c.is_ascii_hexdigit())
    }

    /// `rgba(RRGGBBAA)` or `rgb(RRGGBB)`.
    pub fn color(s: &str) -> bool {
        if let Some(inner) = s.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) {
            hex(inner, 8)
        } else if let Some(inner) = s.strip_prefix("rgb(").and_then(|r| r.strip_suffix(')')) {
            hex(inner, 6)
        } else {
            false
        }
    }

    /// `#rrggbb`, either case.
    pub fn hex_rgb(s: &str) -> bool {
        s.strip_prefix('#').is_some_and(|h| hex(h, 6))
    }

    /// GTK, icon and cursor theme folder names: no spaces, quotes or
    /// slashes, so they are safe as a single shell word.
    pub fn theme_name(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 100
            && s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && all_chars(s, |c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-')
            })
    }

    /// Pango font description; only ever passed to gsettings.
    pub fn font(s: &str) -> bool {
        !s.trim().is_empty() && s.len() <= 200 && all_chars(s, |c| !c.is_control())
    }

    /// Output connector name such as `DP-3` or `HDMI-A-1`.
    pub fn monitor_name(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 64
            && all_chars(s, |c| {
                c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
            })
    }

    fn digits(s: &str, min: usize, max: usize) -> bool {
        (min..=max).contains(&s.len()) && all_chars(s, |c| c.is_ascii_digit())
    }

    /// `WIDTHxHEIGHT`, optionally `@HZ` with up to three decimals, or a
    /// Hyprland keyword.
    pub fn monitor_mode(s: &str) -> bool {
        if matches!(s, "preferred" | "highres" | "highrr") {
            return true;
        }
        let (size, rate) = match s.split_once('@') {
            Some((size, rate)) => (size, Some(rate)),
            None => (s, None),
        };
        let size_ok = size
            .split_once('x')
            .is_some_and(|(w, h)| digits(w, 2, 5) && digits(h, 2, 5));
        let rate_ok = rate.is_none_or(|rate| match rate.split_once('.') {
            Some((whole, frac)) => digits(whole, 1, 3) && digits(frac, 1, 3),
            None => digits(rate, 1, 3),
        });
        size_ok && rate_ok
    }

    /// `auto`, `auto-left|right|up|down` or `XxY` (may be negative).
    pub fn monitor_position(s: &str) -> bool {
        if matches!(
            s,
            "auto" | "auto-left" | "auto-right" | "auto-up" | "auto-down"
        ) {
            return true;
        }
        let coord = |v: &str| digits(v.strip_prefix('-').unwrap_or(v), 1, 5);
        s.split_once('x').is_some_and(|(x, y)| coord(x) && coord(y))
    }

    /// Comma-separated xkb layouts, variants or options (`us,de`,
    /// `caps:escape,compose:ralt`). Empty is allowed.
    pub fn xkb_list(s: &str) -> bool {
        s.len() <= 256
            && all_chars(s, |c| {
                c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '+' | ',')
            })
    }

    /// Absolute path without control characters.
    pub fn path(s: &str) -> bool {
        s.starts_with('/') && s.len() <= 4096 && all_chars(s, |c| !c.is_control())
    }

    /// What `wallpaper_path` refuses, for error messages.
    pub const WALLPAPER_PATH_RULE: &str = "no commas, #, $, \\ or {{";

    /// A path that is safe in a hyprlang value and in the comma-separated
    /// `hyprctl hyprpaper wallpaper` argument: no `,` (IPC separator), `#`
    /// (comment), `$` (variable, environment included), `\` (escapes the
    /// next `{`; at the end it continues the line) or `{{` (starts a
    /// `{{ expression }}`), and no surrounding whitespace. Single braces
    /// are fine (checked against libhyprlang 0.6.8).
    pub fn wallpaper_path(s: &str) -> bool {
        path(s) && s.trim() == s && !s.contains([',', '#', '$', '\\']) && !s.contains("{{")
    }

    /// Parses a Hyprland colour into RGBA bytes.
    pub fn parse_color(s: &str) -> Option<[u8; 4]> {
        if !color(s) {
            return None;
        }
        let inner = s
            .trim_start_matches("rgba(")
            .trim_start_matches("rgb(")
            .trim_end_matches(')');
        let byte = |i: usize| u8::from_str_radix(&inner[i..i + 2], 16).ok();
        Some([
            byte(0)?,
            byte(2)?,
            byte(4)?,
            if inner.len() == 8 { byte(6)? } else { 255 },
        ])
    }

    pub fn format_color([r, g, b, a]: [u8; 4]) -> String {
        format!("rgba({r:02x}{g:02x}{b:02x}{a:02x})")
    }
}

/// A Lua string literal. Printable ASCII passes through; quotes,
/// backslashes, control characters and non-ASCII bytes become escapes.
fn lua_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for byte in s.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(byte as char),
            _ => {
                let _ = write!(out, "\\{byte:03}");
            }
        }
    }
    out.push('"');
    out
}

/// A Lua number with at most four decimals and no trailing zeros.
pub fn lua_num(value: f64) -> String {
    if !value.is_finite() {
        return "0".into();
    }
    let text = format!("{:.4}", value);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" || text.is_empty() {
        "0".into()
    } else {
        text.into()
    }
}

fn checked(field: &str, value: &str, valid: impl Fn(&str) -> bool) -> Result<String, String> {
    if valid(value) {
        Ok(lua_str(value))
    } else {
        Err(format!("refusing invalid {field}: {value:?}"))
    }
}

/// The Lua rendered from a settings snapshot.
#[derive(Debug, Clone, PartialEq)]
struct Rendered {
    /// One `hl.config({...})` call; applied live on every change.
    config: String,
    /// `hl.monitor` calls, only for outputs the user overrode.
    monitors: String,
    /// Outputs that have an `hl.monitor` override.
    monitor_outputs: BTreeSet<String>,
    /// Session-start commands; written to the file only.
    startup: String,
    /// Fingers of the workspace swipe; 0 without one.
    swipe: u32,
}

const FILE_HEADER: &str = "\
-- Generated by hyprland-settings from ~/.config/hyprland-settings/settings.json.
-- Do not edit: the settings app rewrites this file. Delete it and reload
-- Hyprland to return to the defaults in hyprland.lua.
";

impl Rendered {
    fn file(&self) -> String {
        let mut out = String::from(FILE_HEADER);
        let gesture = gesture_lua(self.swipe);
        for part in [&self.config, &self.monitors, &self.startup, &gesture] {
            if !part.is_empty() {
                out.push('\n');
                out.push_str(part);
            }
        }
        out
    }
}

/// The `hl.gesture` line that sets the workspace swipe; empty for 0 fingers.
/// Hyprland reports an error for one that is already set, by the user's own
/// line in hyprland.lua, say.
fn gesture_lua(fingers: u32) -> String {
    match fingers {
        0 => String::new(),
        _ => format!(
            "hl.gesture({{ fingers = {fingers}, direction = \"horizontal\", action = \"workspace\" }})\n"
        ),
    }
}

/// The `hl.monitor` line for one output; empty without a mode.
fn monitor_rule(name: &str, m: &MonitorOverride) -> Result<String, String> {
    let Some(mode) = &m.mode else {
        return Ok(String::new());
    };
    let output = checked("monitor name", name, validate::monitor_name)?;
    let mode = checked("monitor mode", mode, validate::monitor_mode)?;
    let position = checked("monitor position", &m.position, validate::monitor_position)?;
    Ok(format!(
        "hl.monitor({{ output = {output}, mode = {mode}, position = {position}, scale = {}, vrr = {} }})\n",
        lua_num(m.scale.clamp(0.25, 4.0)),
        m.vrr.min(3),
    ))
}

fn render(settings: &Settings) -> Result<Rendered, String> {
    let config = config_lua(settings)?;
    let (monitors, monitor_outputs) = monitors_lua(settings)?;
    let startup = startup_lua(settings)?;
    Ok(Rendered {
        config,
        monitors,
        monitor_outputs,
        startup,
        swipe: settings.input.gestures.workspace_swipe_fingers,
    })
}

/// The `hl.config({...})` call.
fn config_lua(settings: &Settings) -> Result<String, String> {
    let a = &settings.appearance;
    let g = &a.glass;
    let i = &settings.input;
    let t = &i.touchpad;
    let s = &i.gestures;

    let active_border = match a.active_border.colors.as_slice() {
        [] => return Err("active border has no colours".into()),
        [single] => checked("border colour", single, validate::color)?,
        colors => {
            let list = colors
                .iter()
                .map(|c| checked("border colour", c, validate::color))
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            format!(
                "{{ colors = {{ {list} }}, angle = {} }}",
                a.active_border.angle % 360
            )
        }
    };
    let inactive_border = checked("border colour", &a.inactive_border, validate::color)?;
    let accel = checked("accel profile", &i.accel_profile, |s| {
        matches!(s, "flat" | "adaptive")
    })?;
    let kb_layout = checked("keyboard layout", &i.kb_layout, |s| {
        !s.is_empty() && validate::xkb_list(s)
    })?;
    let kb_variant = checked("keyboard variant", &i.kb_variant, validate::xkb_list)?;
    let kb_options = checked("keyboard options", &i.kb_options, validate::xkb_list)?;
    let tap_button_map = checked("tap button map", &t.tap_button_map, |s| {
        matches!(s, "lrm" | "lmr")
    })?;

    let mut config = String::from("hl.config({\n");
    let mut line = |indent: usize, text: &str| {
        let _ = writeln!(config, "{}{text}", "    ".repeat(indent));
    };
    line(1, "general = {");
    line(2, &format!("gaps_in = {},", a.gaps_in.min(100)));
    line(2, &format!("gaps_out = {},", a.gaps_out.min(200)));
    line(2, &format!("border_size = {},", a.border_size.min(20)));
    line(2, "col = {");
    line(3, &format!("active_border = {active_border},"));
    line(3, &format!("inactive_border = {inactive_border},"));
    line(2, "},");
    line(1, "},");
    line(1, "decoration = {");
    line(2, &format!("rounding = {},", a.rounding.min(50)));
    line(2, &format!("shadow = {{ enabled = {} }},", a.shadows));
    line(2, "blur = {");
    line(3, &format!("enabled = {},", g.enabled));
    line(3, &format!("size = {},", g.blur_size.clamp(1, 20)));
    line(3, &format!("passes = {},", g.blur_passes.clamp(1, 8)));
    line(3, &format!("noise = {},", lua_num(g.noise.clamp(0.0, 1.0))));
    line(
        3,
        &format!("vibrancy = {},", lua_num(g.vibrancy.clamp(0.0, 1.0))),
    );
    line(2, "},");
    line(1, "},");
    line(
        1,
        &format!("animations = {{ enabled = {} }},", a.animations),
    );
    line(1, "input = {");
    line(2, &format!("kb_layout = {kb_layout},"));
    line(2, &format!("kb_variant = {kb_variant},"));
    line(2, &format!("kb_options = {kb_options},"));
    line(
        2,
        &format!("repeat_rate = {},", i.repeat_rate.clamp(1, 200)),
    );
    line(
        2,
        &format!("repeat_delay = {},", i.repeat_delay.clamp(100, 2000)),
    );
    line(
        2,
        &format!("numlock_by_default = {},", i.numlock_by_default),
    );
    line(
        2,
        &format!("sensitivity = {},", lua_num(i.sensitivity.clamp(-1.0, 1.0))),
    );
    line(2, &format!("accel_profile = {accel},"));
    line(2, &format!("left_handed = {},", i.left_handed));
    line(2, &format!("follow_mouse = {},", i.follow_mouse.min(3)));
    line(2, &format!("natural_scroll = {},", i.natural_scroll));
    line(2, "touchpad = {");
    line(3, &format!("natural_scroll = {},", t.natural_scroll));
    line(
        3,
        &format!(
            "scroll_factor = {},",
            lua_num(t.scroll_factor.clamp(0.1, 10.0))
        ),
    );
    line(3, &format!("tap_to_click = {},", t.tap_to_click));
    line(3, &format!("tap_button_map = {tap_button_map},"));
    line(
        3,
        &format!("clickfinger_behavior = {},", t.clickfinger_behavior),
    );
    line(3, &format!("tap_and_drag = {},", t.tap_and_drag));
    line(3, &format!("drag_lock = {},", t.drag_lock.min(2)));
    line(3, &format!("drag_3fg = {},", t.drag_3fg.min(2)));
    line(
        3,
        &format!("disable_while_typing = {},", t.disable_while_typing),
    );
    line(2, "},");
    line(1, "},");
    line(1, "gestures = {");
    line(
        2,
        &format!("workspace_swipe_invert = {},", s.workspace_swipe_invert),
    );
    line(
        2,
        &format!(
            "workspace_swipe_distance = {},",
            s.workspace_swipe_distance.clamp(50, 2000)
        ),
    );
    line(
        2,
        &format!(
            "workspace_swipe_create_new = {},",
            s.workspace_swipe_create_new
        ),
    );
    line(1, "},");
    config.push_str("})\n");
    Ok(config)
}

/// `hl.monitor` calls and the outputs they are for. Only outputs with an
/// explicit mode get a rule; otherwise the hand-written modeline in
/// hyprland.lua stays in charge.
fn monitors_lua(settings: &Settings) -> Result<(String, BTreeSet<String>), String> {
    let mut monitors = String::new();
    let mut outputs = BTreeSet::new();
    for (name, m) in &settings.display.monitors {
        let rule = monitor_rule(name, m)?;
        if !rule.is_empty() {
            monitors.push_str(&rule);
            outputs.insert(name.clone());
        }
    }
    Ok((monitors, outputs))
}

/// The `hl.on("hyprland.start", ...)` block.
fn startup_lua(settings: &Settings) -> Result<String, String> {
    let a = &settings.appearance;
    // The uwsm env file pins XCURSOR_THEME, so set the chosen cursor once
    // the session is up. The theme name is one shell-safe word.
    if !validate::theme_name(&a.cursor_theme) {
        return Err(format!(
            "refusing invalid cursor theme: {:?}",
            a.cursor_theme
        ));
    }
    let mut commands = vec![format!(
        "hyprctl setcursor {} {}",
        a.cursor_theme,
        a.cursor_size.clamp(8, 256)
    )];
    // Night light and vibrance live outside Hyprland's config, so restore
    // them once the session is up.
    let d = &settings.display;
    if d.night_light.enabled {
        commands.push(gamma::startup_shell(
            d.night_light.temperature,
            d.night_light.brightness,
        ));
    }
    if d.vibrance {
        commands.push(VIBRANCE_ON.to_owned());
    }
    let mut startup = String::from("hl.on(\"hyprland.start\", function()\n");
    for command in &commands {
        let _ = writeln!(startup, "    hl.exec_cmd({})", lua_str(command));
    }
    startup.push_str("end)\n");
    Ok(startup)
}

fn generated_path() -> PathBuf {
    system::hypr_dir().join("generated.lua")
}

/// What generated.lua holds; `None` without one.
fn generated_file() -> Option<String> {
    std::fs::read_to_string(generated_path()).ok()
}

// ---- hyprctl ------------------------------------------------------------

pub fn hyprctl_json<T: serde::de::DeserializeOwned>(args: &[&str]) -> Result<T, String> {
    let mut full = vec!["-j"];
    full.extend_from_slice(args);
    let text = system::run("hyprctl", &full)?;
    serde_json::from_str(&text).map_err(|e| format!("hyprctl {}: {e}", args.join(" ")))
}

/// One entry of `hyprctl monitors -j`; the mode fields are for the
/// Display page.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MonitorInfo {
    pub name: String,
    /// Make, model and serial number, which `desc:` rules match from the
    /// start.
    pub description: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
    #[serde(rename = "refreshRate")]
    pub refresh_rate: f64,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub vrr: bool,
    #[serde(rename = "availableModes")]
    pub available_modes: Vec<String>,
}

pub fn monitors() -> Result<Vec<MonitorInfo>, String> {
    hyprctl_json(&["monitors"])
}

/// Runs `hyprctl <args>`, for requests Hyprland answers with `ok` or an
/// error.
fn hyprctl_ok(args: &[&str]) -> Result<(), String> {
    let out = system::run("hyprctl", args)?;
    if out.trim() == "ok" {
        Ok(())
    } else {
        Err(format!("hyprctl {}: {}", args[0], out.trim()))
    }
}

pub fn set_cursor(theme: &str, size: u32) -> Result<(), String> {
    if !validate::theme_name(theme) {
        return Err(format!("refusing invalid cursor theme: {theme:?}"));
    }
    hyprctl_ok(&["setcursor", theme, &size.clamp(8, 256).to_string()])
}

// ---- live apply ---------------------------------------------------------

struct ApplyJob {
    path: PathBuf,
    file: String,
    /// Lua to evaluate, after the reload if there is one.
    live: String,
    reload: bool,
}

/// A monitor rule on trial (Display's keep-or-revert dialog): `(output,
/// override)`.
type Preview = (String, MonitorOverride);

/// The job for `settings`: the file is rendered from `settings` alone, the
/// live state from `settings` plus `preview`. So a rule on trial is
/// evaluated but never written: a crash or power cut before "Keep" leaves
/// generated.lua (and settings.json) at the previous config.
fn plan_job(
    applied: &mut Applied,
    settings: &Settings,
    preview: Option<&Preview>,
) -> Result<(String, String, bool), String> {
    let file = render(settings)?;
    let live = match preview {
        None => file.clone(),
        Some((output, rule)) => {
            let mut trial = settings.clone();
            trial.display.monitors.insert(output.clone(), rule.clone());
            render(&trial)?
        }
    };
    let (mut lua, reload) = applied.plan(&live);
    if reload {
        // The reload loads the file, which lacks a rule on trial.
        lua = match preview {
            Some((output, rule)) => monitor_rule(output, rule)?,
            None => String::new(),
        };
    }
    Ok((file.file(), lua, reload))
}

fn run_job(job: &ApplyJob) -> Result<(), String> {
    system::atomic_write(&job.path, job.file.as_bytes())
        .map_err(|e| format!("{}: {e}", job.path.display()))?;
    // hyprshade sets the shader with `hyprctl eval`, so a reload drops it.
    // Read from the session, not the settings: the keybinds and the
    // Control Center switch it too.
    let vibrance = job.reload
        && system::run("hyprshade", &["current"]).is_ok_and(|shader| shader.contains("vibrance"));
    if job.reload {
        hyprctl_ok(&["reload"])?;
    }
    if !job.live.is_empty() {
        // Empty: only the session-start part changed, or the reload did it.
        hyprctl_ok(&["eval", &job.live])?;
    }
    if vibrance {
        system::run("sh", &["-c", VIBRANCE_ON])?;
    }
    Ok(())
}

/// What Hyprland is known to have (from generated.lua at login, then the
/// last apply), so unchanged Lua is written but not evaluated again.
#[derive(Debug, Default, Clone)]
struct Applied {
    /// `hl.config` Lua; `None` when unknown (after a failed apply, say),
    /// so it is sent again.
    config: Option<String>,
    /// `hl.monitor` Lua; `None` as above.
    monitors: Option<String>,
    /// Outputs that may have a live `hl.monitor` rule.
    monitor_outputs: BTreeSet<String>,
    /// Fingers of the live workspace swipe, 0 without one; `None` as above.
    swipe: Option<u32>,
}

impl Applied {
    /// `file` is generated.lua. If it is not what `rendered` writes (it was
    /// deleted, or settings.json edited, since), Hyprland runs something
    /// else and the next change sends everything.
    fn new(rendered: Option<&Rendered>, file: Option<&str>) -> Self {
        rendered.map_or_else(Self::default, |r| {
            let loaded = file == Some(r.file().as_str());
            let no_swipe = r.swipe == 0 && !file.is_some_and(|f| f.contains("hl.gesture("));
            Self {
                config: loaded.then(|| r.config.clone()),
                monitors: loaded.then(|| r.monitors.clone()),
                monitor_outputs: r.monitor_outputs.clone(),
                swipe: (loaded || no_swipe).then_some(r.swipe),
            }
        })
    }

    /// The Lua to evaluate for `rendered` and whether a reload is needed
    /// (to remove a monitor rule or a workspace swipe that is or may be live);
    /// records `rendered` as applied.
    fn plan(&mut self, rendered: &Rendered) -> (String, bool) {
        let mut live = String::new();
        if self.config.as_ref() != Some(&rendered.config) {
            live.push_str(&rendered.config);
            self.config = Some(rendered.config.clone());
        }
        let mut reload = false;
        if self.monitors.as_ref() != Some(&rendered.monitors) {
            // A removed override can only be undone by reloading the
            // config (which now lacks it); a new one is evaluated.
            reload = !self.monitor_outputs.is_subset(&rendered.monitor_outputs);
            live.push_str(&rendered.monitors);
            self.monitors = Some(rendered.monitors.clone());
            self.monitor_outputs = rendered.monitor_outputs.clone();
        }
        match self.swipe.replace(rendered.swipe) {
            Some(old) if old == rendered.swipe => {}
            Some(0) => live.push_str(&gesture_lua(rendered.swipe)),
            // Unsetting it could take away the user's own instead, which
            // hyprland.lua may set with the same fingers.
            _ => reload = true,
        }
        (live, reload)
    }

    /// Whatever the app set may be gone: send everything again next time.
    fn lose(&mut self) {
        self.config = None;
        self.monitors = None;
        self.swipe = None;
    }

    /// After a failed apply: send everything again next time, and count
    /// every output that had a rule `before` as possibly still having it.
    /// The workspace swipe is unknown if the apply was to change it.
    fn forget(&mut self, before: Applied) {
        self.config = None;
        self.monitors = None;
        self.monitor_outputs.extend(before.monitor_outputs);
        if self.swipe != before.swipe {
            self.swipe = None;
        }
    }
}

/// Debounces Hyprland changes: sliders call `schedule` on every tick, and
/// only the last value within 150 ms is written and evaluated. Jobs run one
/// at a time in order; changes made meanwhile wait for the running one.
/// Closing the window does not cut a pending change off (`task::after`,
/// `task::run`).
pub struct Applier {
    timer: RefCell<Option<glib::SourceId>>,
    applied: RefCell<Applied>,
    /// generated.lua as the app last knew it.
    file: RefCell<Option<String>>,
    busy: Cell<bool>,
    queued: RefCell<Option<(Settings, OnError)>>,
    preview: RefCell<Option<Preview>>,
}

type OnError = Rc<dyn Fn(String)>;

impl Applier {
    pub fn new(initial: &Settings) -> Rc<Self> {
        let file = generated_file();
        let applied = Applied::new(render(initial).ok().as_ref(), file.as_deref());
        Rc::new(Self {
            timer: RefCell::default(),
            applied: RefCell::new(applied),
            file: RefCell::new(file),
            busy: Cell::new(false),
            queued: RefCell::default(),
            preview: RefCell::default(),
        })
    }

    /// Puts a monitor rule on trial (`Some`) or ends the trial (`None`):
    /// the next apply evaluates it live, on top of the stored settings,
    /// but leaves it out of generated.lua. Call `schedule` after.
    pub fn set_preview(&self, preview: Option<(String, MonitorOverride)>) {
        self.preview.replace(preview);
    }

    pub fn schedule(self: &Rc<Self>, store: &Rc<Store>, on_error: OnError) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        let this = Rc::downgrade(self);
        let store = Rc::downgrade(store);
        let timer = task::after(Duration::from_millis(150), move || {
            let (Some(this), Some(store)) = (this.upgrade(), store.upgrade()) else {
                return;
            };
            this.timer.take();
            this.apply_now(store.snapshot(), on_error);
        });
        self.timer.replace(Some(timer));
    }

    fn apply_now(self: &Rc<Self>, settings: Settings, on_error: OnError) {
        if self.busy.get() {
            self.queued.replace(Some((settings, on_error)));
            return;
        }
        if generated_file() != *self.file.borrow() {
            // Deleted or edited since; Hyprland may have been reloaded too.
            self.applied.borrow_mut().lose();
        }
        let before = self.applied.borrow().clone();
        let planned = plan_job(
            &mut self.applied.borrow_mut(),
            &settings,
            self.preview.borrow().as_ref(),
        );
        let (file, live, reload) = match planned {
            Ok(planned) => planned,
            Err(err) => return on_error(err),
        };
        let job = ApplyJob {
            path: generated_path(),
            file,
            live,
            reload,
        };
        self.busy.set(true);
        let this = self.clone();
        task::run(
            move || run_job(&job),
            move |result| {
                this.file.replace(generated_file());
                if let Err(err) = result {
                    this.applied.borrow_mut().forget(before);
                    on_error(err);
                }
                this.busy.set(false);
                if let Some((settings, on_error)) = this.queued.take() {
                    this.apply_now(settings, on_error);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::testing;

    #[test]
    fn defaults_render_expected_lua() {
        let rendered = render(&Settings::default()).unwrap();
        let expected = r#"hl.config({
    general = {
        gaps_in = 5,
        gaps_out = 20,
        border_size = 2,
        col = {
            active_border = { colors = { "rgba(33ccffee)", "rgba(00ff99ee)" }, angle = 45 },
            inactive_border = "rgba(595959aa)",
        },
    },
    decoration = {
        rounding = 1,
        shadow = { enabled = false },
        blur = {
            enabled = true,
            size = 8,
            passes = 3,
            noise = 0.04,
            vibrancy = 0.2,
        },
    },
    animations = { enabled = false },
    input = {
        kb_layout = "us",
        kb_variant = "",
        kb_options = "",
        repeat_rate = 25,
        repeat_delay = 600,
        numlock_by_default = false,
        sensitivity = 0,
        accel_profile = "flat",
        left_handed = false,
        follow_mouse = 1,
        natural_scroll = false,
        touchpad = {
            natural_scroll = true,
            scroll_factor = 1,
            tap_to_click = true,
            tap_button_map = "lrm",
            clickfinger_behavior = true,
            tap_and_drag = true,
            drag_lock = 0,
            drag_3fg = 0,
            disable_while_typing = true,
        },
    },
    gestures = {
        workspace_swipe_invert = true,
        workspace_swipe_distance = 300,
        workspace_swipe_create_new = true,
    },
})
"#;
        assert_eq!(rendered.config, expected);
        assert_eq!(rendered.monitors, "");
        assert!(rendered.monitor_outputs.is_empty());
        assert_eq!(
            rendered.startup,
            "hl.on(\"hyprland.start\", function()\n    hl.exec_cmd(\"hyprctl setcursor Adwaita 24\")\nend)\n"
        );
        let file = rendered.file();
        assert!(file.starts_with(FILE_HEADER));
        assert!(!file.contains("hl.monitor") && !file.contains("hl.gesture"));
    }

    #[test]
    fn monitor_rule_only_when_mode_chosen() {
        let mut settings = Settings::default();
        settings.display.monitors.insert(
            "DP-3".into(),
            MonitorOverride {
                scale: 1.5,
                ..Default::default()
            },
        );
        assert_eq!(render(&settings).unwrap().monitors, "");

        settings.display.monitors.get_mut("DP-3").unwrap().mode = Some("1920x1080@143.981".into());
        let rendered = render(&settings).unwrap();
        assert_eq!(
            rendered.monitors,
            "hl.monitor({ output = \"DP-3\", mode = \"1920x1080@143.981\", position = \"auto\", scale = 1.5, vrr = 0 })\n"
        );
        assert!(rendered.monitor_outputs.contains("DP-3"));
    }

    #[test]
    fn night_light_and_vibrance_restore_at_login() {
        let mut settings = Settings::default();
        settings.display.night_light.enabled = true;
        settings.display.night_light.temperature = 3400;
        settings.display.night_light.brightness = 0.9;
        settings.display.vibrance = true;
        let rendered = render(&settings).unwrap();
        let lines: Vec<_> = rendered.startup.lines().collect();
        assert_eq!(lines.len(), 5, "{}", rendered.startup);
        assert_eq!(
            lines[1],
            "    hl.exec_cmd(\"hyprctl setcursor Adwaita 24\")"
        );
        assert!(
            lines[2].starts_with("    hl.exec_cmd(\"i=0; while [ $i -lt 40 ]; do busctl --user")
        );
        assert!(lines[2].contains("Temperature q 3400") && lines[2].contains("Brightness d 0.9"));
        assert_eq!(
            lines[3],
            "    hl.exec_cmd(\"\\\"$HOME\\\"/.config/hypr/scripts/vibrance.sh on\")"
        );
        // Neither changes hl.config, so a live apply has nothing to eval.
        assert_eq!(
            rendered.config,
            render(&Settings::default()).unwrap().config
        );
    }

    fn with_mode(mode: &str) -> Settings {
        let mut settings = Settings::default();
        settings.display.monitors.insert(
            "DP-3".into(),
            MonitorOverride {
                mode: Some(mode.into()),
                ..Default::default()
            },
        );
        settings
    }

    /// Hyprland loaded what `rendered` writes.
    fn loaded(rendered: &Rendered) -> Applied {
        Applied::new(Some(rendered), Some(&rendered.file()))
    }

    /// generated.lua deleted, or settings.json edited, since it was
    /// written: Hyprland runs something else, so the first change sends
    /// all of it, not only its own part.
    #[test]
    fn a_file_that_differs_from_the_settings_is_not_live() {
        let rendered = render(&with_mode("1920x1080@144")).unwrap();
        let everything = format!("{}{}", rendered.config, rendered.monitors);
        let other = render(&Settings::default()).unwrap().file();
        for file in [None, Some(other.as_str())] {
            let mut applied = Applied::new(Some(&rendered), file);
            assert_eq!(applied.plan(&rendered), (everything.clone(), false));
            assert_eq!(applied.plan(&rendered), (String::new(), false));
        }
    }

    #[test]
    fn unchanged_lua_is_not_evaluated_again() {
        let defaults = render(&Settings::default()).unwrap();
        let mut applied = loaded(&defaults);
        assert_eq!(applied.plan(&defaults), (String::new(), false));

        let rule = render(&with_mode("1920x1080@144")).unwrap();
        assert_eq!(applied.plan(&rule), (rule.monitors.clone(), false));
        assert_eq!(applied.plan(&rule), (String::new(), false));
        // Removing the override needs a reload.
        assert_eq!(applied.plan(&defaults), (String::new(), true));
    }

    #[test]
    fn a_failed_apply_sends_config_and_monitor_rules_again() {
        let defaults = render(&Settings::default()).unwrap();
        let mut applied = loaded(&defaults);
        let rule = render(&with_mode("1920x1080@144")).unwrap();
        let before = applied.clone();
        assert_eq!(applied.plan(&rule), (rule.monitors.clone(), false));
        applied.forget(before);
        // The next change retries both, without a needless reload.
        let (live, reload) = applied.plan(&rule);
        assert_eq!(live, format!("{}{}", rule.config, rule.monitors));
        assert!(!reload);
    }

    #[test]
    fn a_failed_reload_is_retried() {
        let rule = render(&with_mode("1920x1080@144")).unwrap();
        let mut applied = loaded(&rule);
        let defaults = render(&Settings::default()).unwrap();
        let before = applied.clone();
        assert_eq!(applied.plan(&defaults), (String::new(), true));
        applied.forget(before);
        assert!(applied.plan(&defaults).1, "the rule may still be live");
        assert_eq!(applied.plan(&defaults), (String::new(), false));
    }

    fn with_swipe(fingers: u32) -> Rendered {
        let mut settings = Settings::default();
        settings.input.gestures.workspace_swipe_fingers = fingers;
        render(&settings).unwrap()
    }

    /// Hyprland reports an error for a gesture that is set twice, and only a
    /// reload removes the app's swipe and none of the user's own.
    #[test]
    fn a_workspace_swipe_replaces_the_live_one() {
        assert_eq!(
            gesture_lua(3),
            "hl.gesture({ fingers = 3, direction = \"horizontal\", action = \"workspace\" })\n"
        );
        let (none, three, four) = (with_swipe(0), with_swipe(3), with_swipe(4));
        assert!(
            three
                .file()
                .ends_with(&format!("end)\n\n{}", gesture_lua(3)))
        );

        let mut applied = loaded(&none);
        assert_eq!(applied.plan(&three), (gesture_lua(3), false));
        assert_eq!(applied.plan(&three), (String::new(), false));
        assert_eq!(applied.plan(&four), (String::new(), true));
        assert_eq!(applied.plan(&none), (String::new(), true));

        // After a failed change it is unknown which one is live.
        let before = applied.clone();
        applied.plan(&three);
        applied.forget(before);
        assert!(applied.plan(&three).1);
        assert_eq!(applied.plan(&three), (String::new(), false));
        // Not after a failed change of something else.
        let before = applied.clone();
        applied.plan(&three);
        applied.forget(before);
        assert!(!applied.plan(&three).1);
    }

    /// At startup the live swipe is what the file says, unless the file and
    /// the settings disagree. A file from before there were swipes has none.
    #[test]
    fn the_live_swipe_is_known_from_the_file() {
        let (none, three) = (with_swipe(0), with_swipe(3));
        let old_file = "hl.config({})\n";
        for (rendered, file, swipe) in [
            (&none, None, Some(0)),
            (&none, Some(old_file), Some(0)),
            (&none, Some(three.file().as_str()), None),
            (&three, Some(three.file().as_str()), Some(3)),
            (&three, Some(old_file), None),
            (&three, None, None),
        ] {
            assert_eq!(Applied::new(Some(rendered), file).swipe, swipe, "{file:?}");
        }
    }

    /// Deleting generated.lua and reloading Hyprland while the app runs, as
    /// the README says, leaves nothing of the app's live.
    #[test]
    fn a_file_deleted_meanwhile_is_loaded_again() {
        let dir = system::scratch_dir("hypr-deleted");
        let log = dir.join("log").display().to_string();
        testing::stub(&dir, "hyprctl", &format!("echo \"$1\" >> '{log}'\necho ok"));
        testing::stub(&dir, "hyprshade", "exit 1");
        system::gtk_child("hypr::tests::child_deleted", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_file_deleted_meanwhile_is_loaded_again"]
    fn child_deleted() {
        let ctx = testing::ctx();
        let log = system::home_dir().join("log");
        let calls = || std::fs::read_to_string(&log).unwrap_or_default();
        let apply = |fingers, gap| {
            ctx.store.update(|s| {
                s.input.gestures.workspace_swipe_fingers = fingers;
                s.appearance.gaps_in = gap;
            });
            let before = calls();
            ctx.applier
                .schedule(&ctx.store, Rc::new(|err| panic!("{err}")));
            assert!(testing::wait(
                || calls() != before && !ctx.applier.busy.get()
            ));
        };
        apply(3, 5);
        apply(3, 6);
        assert_eq!(calls(), "eval\neval\n");
        std::fs::remove_file(generated_path()).unwrap();
        apply(3, 7);
        assert_eq!(calls(), "eval\neval\nreload\n");
        apply(3, 8);
        assert_eq!(calls(), "eval\neval\nreload\neval\n");
    }

    /// A rule on trial is evaluated, never written; "Keep" writes it
    /// without evaluating it again, "Revert" restores the live state.
    #[test]
    fn a_monitor_rule_on_trial_stays_out_of_the_file() {
        let defaults = Settings::default();
        let trial = (
            "DP-3".to_owned(),
            with_mode("1920x1080@144").display.monitors["DP-3"].clone(),
        );
        let rule = monitor_rule(&trial.0, &trial.1).unwrap();
        assert!(rule.starts_with("hl.monitor({ output = \"DP-3\""), "{rule}");
        let fresh = || loaded(&render(&defaults).unwrap());

        // On trial: evaluated live, the file has no rule.
        let mut applied = fresh();
        let (file, live, reload) = plan_job(&mut applied, &defaults, Some(&trial)).unwrap();
        assert!(!file.contains("hl.monitor"), "{file}");
        assert_eq!((live.as_str(), reload), (rule.as_str(), false));
        // Kept: stored and written; Hyprland already has it.
        let kept = with_mode("1920x1080@144");
        let (file, live, reload) = plan_job(&mut applied.clone(), &kept, None).unwrap();
        assert!(file.contains(&rule), "{file}");
        assert_eq!((live.as_str(), reload), ("", false));
        // Reverted to no override: a reload, which loads the old file.
        let (file, live, reload) = plan_job(&mut applied, &defaults, None).unwrap();
        assert!(!file.contains("hl.monitor"));
        assert_eq!((live.as_str(), reload), ("", true));

        // Reverted to an earlier rule: that rule is evaluated again.
        let earlier = with_mode("1920x1080@60");
        let mut applied = loaded(&render(&earlier).unwrap());
        let (file, live, _) = plan_job(&mut applied, &earlier, Some(&trial)).unwrap();
        assert!(file.contains("1920x1080@60") && !file.contains("@144"));
        assert_eq!(live, rule);
        let (_, live, reload) = plan_job(&mut applied, &earlier, None).unwrap();
        assert_eq!((live.contains("1920x1080@60"), reload), (true, false));

        // A reload while a rule is on trial evaluates it again after.
        let mut other = earlier.clone();
        other.display.monitors.insert(
            "HDMI-A-1".into(),
            with_mode("1280x720@60").display.monitors["DP-3"].clone(),
        );
        let mut applied = loaded(&render(&other).unwrap());
        let (_, live, reload) = plan_job(&mut applied, &defaults, Some(&trial)).unwrap();
        assert_eq!((live.as_str(), reload), (rule.as_str(), true));
    }

    #[test]
    fn single_colour_border_is_a_plain_string() {
        let mut settings = Settings::default();
        settings.appearance.active_border.colors = vec!["rgb(ff0000)".into()];
        assert!(
            render(&settings)
                .unwrap()
                .config
                .contains("active_border = \"rgb(ff0000)\",")
        );
    }

    #[test]
    fn render_rejects_unvalidated_strings() {
        type Case = Box<dyn Fn(&mut Settings)>;
        let cases: Vec<Case> = vec![
            Box::new(|s| s.appearance.inactive_border = "rgba(00000000)\" }) os.exit() --".into()),
            Box::new(|s| {
                s.appearance.active_border.colors = vec!["#ff0000".into(), "rgb(00ff00)".into()]
            }),
            Box::new(|s| s.input.kb_layout = "us\"; os.execute('x')".into()),
            Box::new(|s| s.input.kb_options = "caps:escape\n".into()),
            Box::new(|s| s.input.accel_profile = "custom 1 2".into()),
            Box::new(|s| s.input.touchpad.tap_button_map = "lrm\" })".into()),
            Box::new(|s| s.appearance.cursor_theme = "Adwaita; rm -rf ~".into()),
            Box::new(|s| {
                let m = MonitorOverride {
                    mode: Some("1920x1080@60\")".into()),
                    ..Default::default()
                };
                s.display.monitors.insert("DP-3".into(), m);
            }),
            Box::new(|s| {
                let m = MonitorOverride {
                    mode: Some("preferred".into()),
                    ..Default::default()
                };
                s.display.monitors.insert("DP-3\"".into(), m);
            }),
        ];
        for (index, case) in cases.iter().enumerate() {
            let mut settings = Settings::default();
            case(&mut settings);
            assert!(render(&settings).is_err(), "case {index} rendered");
        }
    }

    #[test]
    fn lua_strings_are_escaped() {
        assert_eq!(lua_str("plain"), "\"plain\"");
        assert_eq!(lua_str("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(lua_str("x\ny\0"), "\"x\\ny\\000\"");
        assert_eq!(lua_str("]]--"), "\"]]--\"");
        assert_eq!(lua_str("é"), "\"\\195\\169\"");
    }

    #[test]
    fn lua_numbers_are_short_and_finite() {
        assert_eq!(lua_num(0.04), "0.04");
        assert_eq!(lua_num(0.1 + 0.2), "0.3");
        assert_eq!(lua_num(1.0), "1");
        assert_eq!(lua_num(-0.00001), "0");
        assert_eq!(lua_num(f64::NAN), "0");
        assert_eq!(lua_num(-0.5), "-0.5");
    }

    #[test]
    fn validators() {
        assert!(validate::hex_rgb("#7cafc2") && validate::hex_rgb("#E62D42"));
        for bad in [
            "",
            "red",
            "#fff",
            "#7cafc2ff",
            "7cafc2",
            "#7cafcg",
            "#7cafc2 ",
        ] {
            assert!(!validate::hex_rgb(bad), "{bad:?}");
        }
        assert!(validate::color("rgba(33ccffee)") && validate::color("rgb(A0B0C0)"));
        assert!(
            !validate::color("rgba(33ccff)")
                && !validate::color("0xff33ccff")
                && !validate::color("rgba(33ccffzz)")
        );
        assert!(validate::theme_name("Papirus-Dark") && validate::theme_name("Bibata-Modern_Ice"));
        assert!(
            !validate::theme_name("../x")
                && !validate::theme_name("a b")
                && !validate::theme_name("-x")
        );
        assert!(
            validate::monitor_mode("1920x1080@270") && validate::monitor_mode("2560x1440@143.912")
        );
        assert!(validate::monitor_mode("1920x1080") && validate::monitor_mode("preferred"));
        assert!(
            !validate::monitor_mode("1920x1080@")
                && !validate::monitor_mode("modeline 630.12 1920")
        );
        assert!(validate::monitor_position("auto") && validate::monitor_position("-1920x0"));
        assert!(!validate::monitor_position("0x0;") && !validate::monitor_position("x0"));
        assert!(
            validate::xkb_list("us,de")
                && validate::xkb_list("caps:escape,compose:ralt")
                && validate::xkb_list("")
        );
        assert!(!validate::xkb_list("us de") && !validate::xkb_list("us\""));
        assert!(validate::wallpaper_path("/home/u/Pictures/my wall.png"));
        assert!(!validate::wallpaper_path("relative.png") && !validate::wallpaper_path("/a,b.png"));
        assert!(!validate::wallpaper_path("/a#b.png") && !validate::wallpaper_path("/$HOME/a.png"));
        assert!(!validate::wallpaper_path("/a\nb.png") && !validate::wallpaper_path("/a.png "));
        // hyprlang: `{{ 1 + 1 }}` evaluates, `\{` drops the backslash and a
        // trailing `\` joins the next line. Single braces stay literal.
        assert!(validate::wallpaper_path("/w/{x}.png") && validate::wallpaper_path("/w/a }.png"));
        assert!(!validate::wallpaper_path("/w/{{ 1 + 1 }}.png"));
        assert!(!validate::wallpaper_path("/w/a\\{b.png") && !validate::wallpaper_path("/w/a\\"));
    }
}
