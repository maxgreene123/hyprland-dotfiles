//! `~/.config/hyprland-settings/settings.json`: the source of truth for every
//! setting this app owns. Quickshell reads the same file, so key names are
//! part of a public contract (documented in README.md): add keys, never
//! rename them.
//!
//! Every struct is `#[serde(default)]`, so a missing key falls back to its
//! default, and `sanitize` clamps whatever was read.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use gtk::glib;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::hypr::validate;
use crate::{system, task};

const SCHEMA_VERSION: u32 = 1;

/// Quickshell's own accent (`Theme.accent`); also its fallback in Settings.qml.
pub const DEFAULT_ACCENT: &str = "#7cafc2";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub appearance: Appearance,
    pub display: Display,
    pub input: Input,
    pub power: Power,
    pub notifications: Notifications,
    pub clock: Clock,
    pub wallpaper: Wallpaper,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            appearance: Appearance::default(),
            display: Display::default(),
            input: Input::default(),
            power: Power::default(),
            notifications: Notifications::default(),
            clock: Clock::default(),
            wallpaper: Wallpaper::default(),
        }
    }
}

/// Window look (Hyprland) and toolkit look (gsettings).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub glass: Glass,
    pub gaps_in: u32,
    pub gaps_out: u32,
    pub border_size: u32,
    pub active_border: Gradient,
    pub inactive_border: String,
    pub rounding: u32,
    pub animations: bool,
    pub shadows: bool,
    /// `default`, `prefer-dark` or `prefer-light`.
    pub color_scheme: String,
    pub gtk_theme: String,
    pub icon_theme: String,
    pub cursor_theme: String,
    pub cursor_size: u32,
    /// Pango font description, e.g. `Adwaita Sans 11`.
    pub font: String,
    /// Quickshell accent, `#rrggbb` (lower case).
    pub accent_color: String,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            glass: Glass::default(),
            gaps_in: 5,
            gaps_out: 20,
            border_size: 2,
            active_border: Gradient::default(),
            inactive_border: "rgba(595959aa)".into(),
            rounding: 1,
            animations: false,
            shadows: false,
            color_scheme: "prefer-dark".into(),
            gtk_theme: "Adwaita-dark".into(),
            icon_theme: "Papirus-Dark".into(),
            cursor_theme: "Adwaita".into(),
            cursor_size: 24,
            font: "Adwaita Sans 11".into(),
            accent_color: DEFAULT_ACCENT.into(),
        }
    }
}

/// Frosted glass: Hyprland blur plus the shell's background opacity. Only
/// these blur keys are overridden; the variant (`frost`), contrast,
/// brightness and `glass.*` relief stay as hyprland.lua sets them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glass {
    pub enabled: bool,
    pub blur_size: u32,
    pub blur_passes: u32,
    pub noise: f64,
    pub vibrancy: f64,
    /// Alpha of Quickshell's glass surfaces, 0.1 - 1.0.
    pub shell_opacity: f64,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            enabled: true,
            blur_size: 8,
            blur_passes: 3,
            noise: 0.04,
            vibrancy: 0.2,
            shell_opacity: 0.45,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gradient {
    /// Hyprland colours: `rgba(RRGGBBAA)` or `rgb(RRGGBB)`.
    pub colors: Vec<String>,
    pub angle: u32,
}

impl Default for Gradient {
    fn default() -> Self {
        Self {
            colors: vec!["rgba(33ccffee)".into(), "rgba(00ff99ee)".into()],
            angle: 45,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// Per-output overrides keyed by connector name (`DP-3`). Empty means
    /// the hand-written monitor block in hyprland.lua is used unchanged.
    pub monitors: BTreeMap<String, MonitorOverride>,
    pub night_light: NightLight,
    pub vibrance: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorOverride {
    /// `WIDTHxHEIGHT`, `WIDTHxHEIGHT@HZ`, `preferred`, `highres` or `highrr`. `None` keeps
    /// the config's mode and emits no `hl.monitor` call at all.
    pub mode: Option<String>,
    /// `auto`, `auto-left`, `auto-right`, `auto-up`, `auto-down` or `XxY`.
    pub position: String,
    pub scale: f64,
    /// 0 off, 1 on, 2 fullscreen only, 3 fullscreen games/video only.
    pub vrr: u32,
}

impl Default for MonitorOverride {
    fn default() -> Self {
        Self {
            mode: None,
            position: "auto".into(),
            scale: 1.0,
            vrr: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightLight {
    pub enabled: bool,
    pub temperature: u32,
    pub brightness: f64,
}

impl Default for NightLight {
    fn default() -> Self {
        Self {
            enabled: false,
            temperature: 4500,
            brightness: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub kb_layout: String,
    pub kb_variant: String,
    pub kb_options: String,
    pub repeat_rate: u32,
    pub repeat_delay: u32,
    pub numlock_by_default: bool,
    /// -1.0 - 1.0, 0 means no change.
    pub sensitivity: f64,
    /// `flat` or `adaptive`.
    pub accel_profile: String,
    pub left_handed: bool,
    /// Hyprland `input.follow_mouse`, 0 - 3.
    pub follow_mouse: u32,
    pub natural_scroll: bool,
    pub touchpad: Touchpad,
    pub gestures: Gestures,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            kb_layout: "us".into(),
            kb_variant: String::new(),
            kb_options: String::new(),
            repeat_rate: 25,
            repeat_delay: 600,
            numlock_by_default: false,
            sensitivity: 0.0,
            accel_profile: "flat".into(),
            left_handed: false,
            follow_mouse: 1,
            natural_scroll: false,
            touchpad: Touchpad::default(),
            gestures: Gestures::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Touchpad {
    pub natural_scroll: bool,
    /// Multiplies two-finger scrolling, 0.1 - 10.
    pub scroll_factor: f64,
    pub tap_to_click: bool,
    /// What taps with 1, 2 and 3 fingers click: `lrm` or `lmr`.
    pub tap_button_map: String,
    pub clickfinger_behavior: bool,
    pub tap_and_drag: bool,
    /// 0 off, 1 a lifted finger has a moment to go on, 2 until the next tap.
    pub drag_lock: u32,
    /// 0 off, 1 drag with three fingers, 2 with four.
    pub drag_3fg: u32,
    pub disable_while_typing: bool,
}

impl Default for Touchpad {
    fn default() -> Self {
        Self {
            natural_scroll: true,
            scroll_factor: 1.0,
            tap_to_click: true,
            tap_button_map: "lrm".into(),
            clickfinger_behavior: true,
            tap_and_drag: true,
            drag_lock: 0,
            drag_3fg: 0,
            disable_while_typing: true,
        }
    }
}

/// Trackpad swipes between workspaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gestures {
    /// 3 or 4 fingers; 0 means no swipe.
    pub workspace_swipe_fingers: u32,
    /// Workspaces move with the fingers.
    pub workspace_swipe_invert: bool,
    /// Pixels to swipe for one workspace, 50 - 2000.
    pub workspace_swipe_distance: u32,
    pub workspace_swipe_create_new: bool,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            workspace_swipe_fingers: 0,
            workspace_swipe_invert: true,
            workspace_swipe_distance: 300,
            workspace_swipe_create_new: true,
        }
    }
}

/// hypridle timers in seconds; 0 means never.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    pub lock_after: u32,
    pub screen_off_after: u32,
    pub suspend_after: u32,
    pub lock_before_sleep: bool,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            lock_after: 0,
            screen_off_after: 0,
            suspend_after: 0,
            lock_before_sleep: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub dnd: bool,
    pub popup_timeout_ms: u32,
    pub max_popups: u32,
    /// Only critical popups while a fullscreen window is focused.
    pub quiet_fullscreen: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            dnd: false,
            popup_timeout_ms: 5000,
            max_popups: 5,
            quiet_fullscreen: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    /// `12h` or `24h`.
    pub format: String,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            format: "12h".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    /// Extra image folders; `~/Pictures` is always listed.
    pub folders: Vec<String>,
    /// `cover`, `contain`, `tile` or `fill`.
    pub fit_mode: String,
    /// Connector name, or empty for every monitor.
    pub monitor: String,
    /// Also set the hyprlock background when a wallpaper is picked.
    pub lock_screen: bool,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            fit_mode: "cover".into(),
            monitor: String::new(),
            lock_screen: false,
        }
    }
}

fn clamp_u32(value: &mut u32, min: u32, max: u32) {
    *value = (*value).clamp(min, max);
}

fn clamp_f64(value: &mut f64, min: f64, max: f64, fallback: f64) {
    *value = if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    };
}

fn keep_if(value: &mut String, valid: impl Fn(&str) -> bool, fallback: &str) {
    if !valid(value) {
        *value = fallback.to_owned();
    }
}

/// The object at `path` inside `root`.
fn object_at<'a>(root: &'a mut Value, path: &[String]) -> &'a mut Map<String, Value> {
    let mut node = root;
    for key in path {
        node = node
            .get_mut(key)
            .expect("merge only descends into keys it placed");
    }
    node.as_object_mut()
        .expect("merge only descends into objects")
}

/// Whether the list `key` at `path` is `wallpaper.folders`: its entries
/// stand alone, so a bad one is dropped by itself. Other lists fall back
/// whole: the border colours' order and count make the gradient.
fn by_entry(path: &[String], key: &str) -> bool {
    matches!(path, [section] if section == "wallpaper") && key == "folders"
}

/// The entries of the list `key` (at `path`) that fit one by one; a
/// warning for each that does not.
fn fitting_entries(
    root: &mut Value,
    path: &[String],
    key: &str,
    items: Vec<Value>,
    warnings: &mut Vec<String>,
) -> Vec<Value> {
    let mut kept = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        object_at(root, path).insert(key.to_owned(), Value::Array(vec![item.clone()]));
        match Settings::deserialize(&*root) {
            Ok(_) => kept.push(item),
            Err(err) => {
                let name: Vec<&str> = path.iter().map(String::as_str).chain([key]).collect();
                warnings.push(format!("{}[{index}]: {err}", name.join(".")));
            }
        }
    }
    kept
}

/// Puts the file's keys into `root` (the defaults, as JSON) one value at a
/// time, keeping each only if the whole still deserializes. Objects
/// (sections, `display.monitors` and its entries) are merged key by key,
/// and the lists `by_entry` names entry by entry, so a bad value costs only
/// itself. `root` stays valid throughout.
fn merge(
    root: &mut Value,
    path: &mut Vec<String>,
    file: Map<String, Value>,
    warnings: &mut Vec<String>,
) {
    for (key, value) in file {
        let old = object_at(root, path).get(&key).cloned();
        let value = match value {
            Value::Array(items) if by_entry(path, &key) => {
                Value::Array(fitting_entries(root, path, &key, items, warnings))
            }
            Value::Object(inner) if matches!(old, None | Some(Value::Object(_))) => {
                let fits = old.is_some() || {
                    object_at(root, path).insert(key.clone(), Value::Object(Map::new()));
                    Settings::deserialize(&*root).is_ok()
                };
                if fits {
                    path.push(key);
                    merge(root, path, inner, warnings);
                    path.pop();
                    continue;
                }
                Value::Object(inner) // a new key that takes no object
            }
            value => value,
        };
        object_at(root, path).insert(key.clone(), value);
        if let Err(err) = Settings::deserialize(&*root) {
            let name: Vec<&str> = path.iter().chain([&key]).map(String::as_str).collect();
            warnings.push(format!("{}: {err}", name.join(".")));
            let target = object_at(root, path);
            match old {
                Some(old) => target.insert(key, old),
                None => target.remove(&key),
            };
        }
    }
}

impl Settings {
    /// Parses settings.json. A value that does not fit its key (wrong type,
    /// negative count) falls back to its default alone, keeping the keys
    /// next to it; the warnings say what was dropped.
    fn parse(text: &str) -> (Settings, Vec<String>) {
        let mut warnings = Vec::new();
        let mut settings = match serde_json::from_str::<Settings>(text) {
            Ok(settings) => settings,
            Err(err) => match serde_json::from_str(text) {
                Ok(Value::Object(file)) => {
                    let mut merged =
                        serde_json::to_value(Settings::default()).expect("settings serialize");
                    merge(&mut merged, &mut Vec::new(), file, &mut warnings);
                    if warnings.is_empty() {
                        // Valid key by key, yet not as a whole (a duplicate
                        // key): the file still changes on save.
                        warnings.push(format!("settings.json: {err}"));
                    }
                    Settings::deserialize(&merged).expect("merged settings stay valid")
                }
                _ => {
                    warnings.push(format!("settings.json: {err}"));
                    Settings::default()
                }
            },
        };
        settings.sanitize();
        (settings, warnings)
    }

    fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("settings serialize");
        text.push('\n');
        text
    }

    /// Clamps numbers and replaces invalid strings with defaults, so every
    /// later consumer (Lua generator, gsettings, Quickshell) can trust it.
    fn sanitize(&mut self) {
        self.version = SCHEMA_VERSION;
        let d = Appearance::default();
        let a = &mut self.appearance;
        let g = &mut a.glass;
        clamp_u32(&mut g.blur_size, 1, 20);
        clamp_u32(&mut g.blur_passes, 1, 8);
        clamp_f64(&mut g.noise, 0.0, 1.0, d.glass.noise);
        clamp_f64(&mut g.vibrancy, 0.0, 1.0, d.glass.vibrancy);
        clamp_f64(&mut g.shell_opacity, 0.1, 1.0, d.glass.shell_opacity);
        clamp_u32(&mut a.gaps_in, 0, 100);
        clamp_u32(&mut a.gaps_out, 0, 200);
        clamp_u32(&mut a.border_size, 0, 20);
        clamp_u32(&mut a.rounding, 0, 50);
        a.active_border.angle %= 360;
        if a.active_border.colors.is_empty()
            || a.active_border.colors.len() > 10
            || !a.active_border.colors.iter().all(|c| validate::color(c))
        {
            a.active_border.colors = d.active_border.colors.clone();
        }
        keep_if(&mut a.inactive_border, validate::color, &d.inactive_border);
        keep_if(
            &mut a.color_scheme,
            |s| matches!(s, "default" | "prefer-dark" | "prefer-light"),
            &d.color_scheme,
        );
        keep_if(&mut a.gtk_theme, validate::theme_name, &d.gtk_theme);
        keep_if(&mut a.icon_theme, validate::theme_name, &d.icon_theme);
        keep_if(&mut a.cursor_theme, validate::theme_name, &d.cursor_theme);
        clamp_u32(&mut a.cursor_size, 8, 256);
        keep_if(&mut a.font, validate::font, &d.font);
        keep_if(&mut a.accent_color, validate::hex_rgb, &d.accent_color);
        a.accent_color.make_ascii_lowercase();

        let display = &mut self.display;
        display
            .monitors
            .retain(|name, _| validate::monitor_name(name));
        for monitor in display.monitors.values_mut() {
            if monitor
                .mode
                .as_deref()
                .is_some_and(|mode| !validate::monitor_mode(mode))
            {
                monitor.mode = None;
            }
            keep_if(&mut monitor.position, validate::monitor_position, "auto");
            clamp_f64(&mut monitor.scale, 0.25, 4.0, 1.0);
            clamp_u32(&mut monitor.vrr, 0, 3);
        }
        clamp_u32(&mut display.night_light.temperature, 1000, 10000);
        clamp_f64(&mut display.night_light.brightness, 0.1, 1.0, 1.0);

        let i = &mut self.input;
        keep_if(
            &mut i.kb_layout,
            |s| !s.is_empty() && validate::xkb_list(s),
            "us",
        );
        keep_if(&mut i.kb_variant, validate::xkb_list, "");
        keep_if(&mut i.kb_options, validate::xkb_list, "");
        clamp_u32(&mut i.repeat_rate, 1, 200);
        clamp_u32(&mut i.repeat_delay, 100, 2000);
        clamp_f64(&mut i.sensitivity, -1.0, 1.0, 0.0);
        keep_if(
            &mut i.accel_profile,
            |s| matches!(s, "flat" | "adaptive"),
            "flat",
        );
        clamp_u32(&mut i.follow_mouse, 0, 3);
        let t = &mut i.touchpad;
        clamp_f64(&mut t.scroll_factor, 0.1, 10.0, 1.0);
        keep_if(&mut t.tap_button_map, |s| matches!(s, "lrm" | "lmr"), "lrm");
        clamp_u32(&mut t.drag_lock, 0, 2);
        clamp_u32(&mut t.drag_3fg, 0, 2);
        let g = &mut i.gestures;
        if !matches!(g.workspace_swipe_fingers, 3 | 4) {
            g.workspace_swipe_fingers = 0;
        }
        clamp_u32(&mut g.workspace_swipe_distance, 50, 2000);

        let p = &mut self.power;
        for secs in [
            &mut p.lock_after,
            &mut p.screen_off_after,
            &mut p.suspend_after,
        ] {
            clamp_u32(secs, 0, 86_400);
        }

        let n = &mut self.notifications;
        clamp_u32(&mut n.popup_timeout_ms, 1000, 60_000);
        clamp_u32(&mut n.max_popups, 1, 20);

        keep_if(
            &mut self.clock.format,
            |s| matches!(s, "12h" | "24h"),
            "12h",
        );

        let w = &mut self.wallpaper;
        let mut seen = HashSet::new();
        w.folders
            .retain(|f| validate::path(f) && seen.insert(f.clone()));
        keep_if(
            &mut w.fit_mode,
            |s| matches!(s, "cover" | "contain" | "tile" | "fill"),
            "cover",
        );
        keep_if(
            &mut w.monitor,
            |s| s.is_empty() || validate::monitor_name(s),
            "",
        );
    }
}

fn settings_path() -> PathBuf {
    system::config_dir().join("settings.json")
}

/// Reads settings.json; a missing file gives the defaults. The flag says
/// the file is there but unusable (it did not parse or could not be read,
/// e.g. invalid UTF-8), so the first save backs it up.
fn load_file(path: &Path) -> (Settings, Vec<String>, bool) {
    match system::read_if_present(path) {
        Ok(Some(text)) => {
            let (settings, warnings) = Settings::parse(&text);
            let broken = !warnings.is_empty();
            (settings, warnings, broken)
        }
        Ok(None) => (Settings::default(), Vec::new(), false),
        Err(err) => (Settings::default(), vec![err], true),
    }
}

/// Serialises saves from the worker threads; with `SAVE_SEQ` only the
/// newest snapshot is written. `SAVED_SEQ` is the newest one on disk.
/// Holds the file as this app last read or wrote it, to notice an edit by
/// hand since; `None` when there was no file, and one found then was put
/// there since.
static SAVE_LOCK: Mutex<Option<Vec<u8>>> = Mutex::new(None);
static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);
static SAVED_SEQ: AtomicU64 = AtomicU64::new(0);
/// The file on disk is unusable: copy it to `settings.json.invalid` before
/// anything replaces it. Until that copy works, nothing is written.
static BACKUP_PENDING: AtomicBool = AtomicBool::new(false);

/// Copies the file at `path` to one with the extension `extension`.
fn back_up(path: &Path, extension: &str) -> Result<PathBuf, String> {
    let backup = path.with_extension(extension);
    std::fs::copy(path, &backup).map_err(|e| format!("{}: {e}", backup.display()))?;
    Ok(backup)
}

/// Writes `json` unless a newer snapshot is on its way. An error either
/// means it was not written, or, for a file edited by hand while the app
/// was open, says where that version went.
fn write_snapshot(path: &Path, json: &str, seq: u64) -> Result<(), String> {
    let mut known = SAVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    // Back up first, even when a newer snapshot replaces this one.
    if BACKUP_PENDING.load(Ordering::SeqCst) {
        if path.exists() {
            back_up(path, "json.invalid")?;
        }
        BACKUP_PENDING.store(false, Ordering::SeqCst);
    }
    if seq != SAVE_SEQ.load(Ordering::SeqCst) {
        return Ok(());
    }
    let edited = match (known.as_ref(), std::fs::read(path)) {
        (known, Ok(now)) if known.is_none_or(|known| *known != now) => {
            Some(back_up(path, "json.edited")?)
        }
        _ => None,
    };
    system::atomic_write(path, json.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    *known = Some(json.into());
    SAVED_SEQ.store(seq, Ordering::SeqCst);
    edited.map_or(Ok(()), |edited| {
        Err(format!(
            "settings.json was edited while Settings was open and has been replaced; the edited version is {}",
            system::display_path(&edited)
        ))
    })
}

type ErrorHandler = Box<dyn Fn(String)>;

/// Main-thread handle on the settings. Pages call `update`, which saves
/// after a short debounce.
pub struct Store {
    path: PathBuf,
    settings: RefCell<Settings>,
    save_timer: RefCell<Option<glib::SourceId>>,
    on_error: RefCell<Option<ErrorHandler>>,
}

impl Store {
    pub fn load() -> (Rc<Store>, Vec<String>) {
        let path = settings_path();
        let (settings, warnings, broken) = load_file(&path);
        BACKUP_PENDING.store(broken, Ordering::SeqCst);
        *SAVE_LOCK.lock().unwrap_or_else(PoisonError::into_inner) = std::fs::read(&path).ok();
        let store = Rc::new(Store {
            path,
            settings: RefCell::new(settings),
            save_timer: RefCell::default(),
            on_error: RefCell::default(),
        });
        (store, warnings)
    }

    pub fn get(&self) -> Ref<'_, Settings> {
        self.settings.borrow()
    }

    pub fn snapshot(&self) -> Settings {
        self.settings.borrow().clone()
    }

    /// Changes settings and schedules a save. Returns whether anything
    /// changed.
    pub fn update(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) -> bool {
        {
            let mut settings = self.settings.borrow_mut();
            let before = settings.clone();
            change(&mut settings);
            settings.sanitize();
            if *settings == before {
                return false;
            }
        }
        self.schedule_save();
        true
    }

    pub fn set_error_handler(&self, handler: impl Fn(String) + 'static) {
        *self.on_error.borrow_mut() = Some(Box::new(handler));
    }

    fn schedule_save(self: &Rc<Self>) {
        if let Some(timer) = self.save_timer.take() {
            timer.remove();
        }
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local_once(Duration::from_millis(200), move || {
            if let Some(store) = weak.upgrade() {
                store.save_timer.take();
                store.save_async();
            }
        });
        self.save_timer.replace(Some(timer));
    }

    fn save_async(self: &Rc<Self>) {
        let json = self.settings.borrow().to_json();
        let path = self.path.clone();
        let seq = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = Rc::downgrade(self);
        task::run(
            move || write_snapshot(&path, &json, seq),
            move |result| {
                if let (Err(err), Some(store)) = (result, weak.upgrade())
                    && let Some(handler) = store.on_error.borrow().as_ref()
                {
                    handler(err);
                }
            },
        );
    }

    /// Writes now if a save is pending, still running or failed; used on
    /// close and shutdown, when a worker thread may not get to finish.
    pub fn flush(&self) {
        match self.save_timer.take() {
            Some(timer) => timer.remove(),
            None if SAVED_SEQ.load(Ordering::SeqCst) == SAVE_SEQ.load(Ordering::SeqCst) => return,
            None => {}
        }
        let seq = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let json = self.settings.borrow().to_json();
        if let Err(err) = write_snapshot(&self.path, &json, seq) {
            eprintln!("hyprland-settings: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_keeps_given_keys_and_defaults_the_rest() {
        let text = r#"{ "appearance": { "gaps_in": 9, "glass": { "noise": 0.1 } }, "clock": { "format": "24h" },
            "notifications": { "quiet_fullscreen": true } }"#;
        let (settings, warnings) = Settings::parse(text);
        assert!(warnings.is_empty());
        assert_eq!(settings.appearance.gaps_in, 9);
        assert_eq!(settings.appearance.gaps_out, 20);
        assert_eq!(settings.appearance.glass.noise, 0.1);
        assert_eq!(settings.appearance.glass.blur_size, 8);
        assert_eq!(settings.clock.format, "24h");
        assert!(settings.notifications.quiet_fullscreen);
        assert_eq!(settings.notifications.max_popups, 5);
        assert_eq!(settings.input, Input::default());
    }

    #[test]
    fn round_trip_preserves_everything() {
        let mut settings = Settings::default();
        settings.appearance.gaps_out = 33;
        settings.appearance.glass.enabled = false;
        settings
            .wallpaper
            .folders
            .push("/home/user/Wallpapers".into());
        settings.display.monitors.insert(
            "DP-3".into(),
            MonitorOverride {
                mode: Some("1920x1080@144".into()),
                ..Default::default()
            },
        );
        let (parsed, warnings) = Settings::parse(&settings.to_json());
        assert!(warnings.is_empty());
        assert_eq!(parsed, settings);
    }

    #[test]
    fn bad_values_fall_back_key_by_key_at_any_depth() {
        let text = r#"{
            "version": "one",
            "appearance": {
                "glass": { "noise": "lots", "blur_size": 12 },
                "active_border": { "colors": ["rgba(112233ff)", 5], "angle": 90 },
                "gaps_in": -3,
                "font": "Inter 12"
            },
            "display": {
                "monitors": {
                    "DP-3": { "mode": 5, "scale": 2 },
                    "HDMI-A-1": "off",
                    "DP-1": { "mode": "1920x1080@60" }
                },
                "night_light": 7
            },
            "power": "off",
            "notifications": { "quiet_fullscreen": 1, "max_popups": 3 },
            "clock": { "format": "24h" },
            "future": { "nested": { "key": 1 } }
        }"#;
        let (s, warnings) = Settings::parse(text);
        let keys: Vec<&str> = warnings
            .iter()
            .map(|w| w.split_once(':').unwrap().0)
            .collect();
        assert_eq!(
            keys,
            [
                "appearance.active_border.colors",
                "appearance.gaps_in",
                "appearance.glass.noise",
                "display.monitors.DP-3.mode",
                "display.monitors.HDMI-A-1",
                "display.night_light",
                "notifications.quiet_fullscreen",
                "power",
                "version",
            ],
            "{warnings:?}"
        );
        let a = &s.appearance;
        assert_eq!((a.glass.noise, a.glass.blur_size), (0.04, 12));
        assert_eq!(a.active_border.colors, Gradient::default().colors);
        assert_eq!(a.active_border.angle, 90);
        assert_eq!((a.gaps_in, a.font.as_str()), (5, "Inter 12"));
        let monitors = &s.display.monitors;
        assert_eq!(monitors.keys().collect::<Vec<_>>(), ["DP-1", "DP-3"]);
        assert_eq!(
            (monitors["DP-3"].mode.as_deref(), monitors["DP-3"].scale),
            (None, 2.0)
        );
        assert_eq!(monitors["DP-1"].mode.as_deref(), Some("1920x1080@60"));
        assert_eq!(s.display.night_light, NightLight::default());
        assert_eq!(s.power, Power::default());
        let n = &s.notifications;
        assert_eq!((n.quiet_fullscreen, n.max_popups), (false, 3));
        assert_eq!(s.clock.format, "24h");
        assert_eq!(s.version, SCHEMA_VERSION);
    }

    /// Folders stand alone: a bad one is dropped, the rest kept in order.
    /// Border colours form one gradient: a bad one resets the list.
    #[test]
    fn a_bad_folder_is_dropped_alone() {
        let text = r#"{
            "wallpaper": { "folders": ["/a", 5, "/b", null], "monitor": "DP-3" },
            "appearance": { "active_border": { "colors": ["rgba(112233ff)", 5] } }
        }"#;
        let (s, warnings) = Settings::parse(text);
        let keys: Vec<&str> = warnings
            .iter()
            .map(|w| w.split_once(':').unwrap().0)
            .collect();
        assert_eq!(
            keys,
            [
                "appearance.active_border.colors",
                "wallpaper.folders[1]",
                "wallpaper.folders[3]"
            ],
            "{warnings:?}"
        );
        assert_eq!(s.wallpaper.folders, ["/a", "/b"]);
        assert_eq!(s.wallpaper.monitor, "DP-3");
        assert_eq!(
            s.appearance.active_border.colors,
            Gradient::default().colors
        );
    }

    #[test]
    fn a_file_that_is_no_object_or_valid_only_key_by_key_warns() {
        for text in ["7", r#""text""#, "not json"] {
            let (settings, warnings) = Settings::parse(text);
            assert_eq!(settings, Settings::default(), "{text}");
            assert_eq!(warnings.len(), 1, "{text}: {warnings:?}");
        }
        // A duplicate key: serde refuses it, the merge keeps the last one.
        // The saved file differs, so it still warns (and is backed up).
        let (settings, warnings) =
            Settings::parse(r#"{ "clock": { "format": "24h", "format": "12h" } }"#);
        assert_eq!(settings.clock.format, "12h");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("duplicate field"), "{warnings:?}");
    }

    #[test]
    fn sanitize_clamps_and_rejects_bad_strings() {
        let text = r#"{
            "appearance": {
                "gaps_in": 5000, "glass": { "blur_passes": 0, "shell_opacity": 7 },
                "inactive_border": "red\") os.execute(\"x",
                "active_border": { "colors": [], "angle": 400 },
                "cursor_theme": "../../etc", "color_scheme": "neon"
            },
            "input": {
                "kb_layout": "us; rm -rf", "sensitivity": -3,
                "touchpad": { "scroll_factor": 0, "tap_button_map": "rml", "drag_lock": 9, "drag_3fg": 3 },
                "gestures": { "workspace_swipe_fingers": 2, "workspace_swipe_distance": 0 }
            },
            "display": { "monitors": { "bad name": {}, "DP-3": { "mode": "1920x1080@60;x", "scale": 0 } } },
            "wallpaper": { "folders": ["/ok/path", "relative/path", "/b", "/ok/path"], "fit_mode": "zoom" }
        }"#;
        let (s, warnings) = Settings::parse(text);
        assert!(warnings.is_empty(), "{warnings:?}");
        let a = &s.appearance;
        assert_eq!(a.gaps_in, 100);
        assert_eq!(a.glass.blur_passes, 1);
        assert_eq!(a.glass.shell_opacity, 1.0);
        assert_eq!(a.inactive_border, "rgba(595959aa)");
        assert_eq!(a.active_border.colors, Gradient::default().colors);
        assert_eq!(a.active_border.angle, 40);
        assert_eq!(a.cursor_theme, "Adwaita");
        assert_eq!(a.color_scheme, "prefer-dark");
        assert_eq!(s.input.kb_layout, "us");
        assert_eq!(s.input.sensitivity, -1.0);
        let t = &s.input.touchpad;
        assert_eq!((t.scroll_factor, t.tap_button_map.as_str()), (0.1, "lrm"));
        assert_eq!((t.drag_lock, t.drag_3fg), (2, 2));
        let g = &s.input.gestures;
        assert_eq!(
            (g.workspace_swipe_fingers, g.workspace_swipe_distance),
            (0, 50)
        );
        assert_eq!(s.display.monitors.len(), 1);
        let dp3 = &s.display.monitors["DP-3"];
        assert_eq!(dp3.mode, None);
        assert_eq!(dp3.scale, 0.25);
        assert_eq!(s.wallpaper.folders, ["/ok/path", "/b"]);
        assert_eq!(s.wallpaper.fit_mode, "cover");
    }

    #[test]
    fn an_unreadable_file_is_kept_on_first_save() {
        let dir = system::scratch_dir("store-unreadable");
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{ \"clock\": { \"format\": \"24h\xff\" } }").unwrap();
        let (settings, warnings, broken) = load_file(&path);
        assert_eq!(settings, Settings::default());
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(broken, "invalid UTF-8 must be backed up, not overwritten");
        assert!(!load_file(&dir.join("missing.json")).2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// All cases share `BACKUP_PENDING` and `SAVE_LOCK`, so they run in one
    /// test.
    #[test]
    fn the_broken_file_is_backed_up_before_any_save_replaces_it() {
        let dir = system::scratch_dir("store-backup");
        let path = dir.join("settings.json");
        let backup = dir.join("settings.json.invalid");

        // The first save is overtaken by a newer snapshot before its
        // worker runs: the backup still happens.
        std::fs::write(&path, "not json").unwrap();
        *SAVE_LOCK.lock().unwrap() = Some("not json".into()); // as `load` read it
        BACKUP_PENDING.store(true, Ordering::SeqCst);
        let first = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        let second = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        write_snapshot(&path, "{}\n", first).unwrap();
        write_snapshot(&path, "{}\n", second).unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "not json");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");

        // The backup fails (a folder is in the way): later saves keep
        // failing instead of overwriting the file, until it works.
        std::fs::remove_file(&backup).unwrap();
        std::fs::create_dir(&backup).unwrap();
        std::fs::write(&path, "still broken").unwrap();
        *SAVE_LOCK.lock().unwrap() = Some("still broken".into());
        BACKUP_PENDING.store(true, Ordering::SeqCst);
        for _ in 0..2 {
            let seq = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
            assert!(write_snapshot(&path, "{}\n", seq).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "still broken");
        }
        std::fs::remove_dir(&backup).unwrap();
        let seq = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        write_snapshot(&path, "{}\n", seq).unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "still broken");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
        assert!(!BACKUP_PENDING.load(Ordering::SeqCst));

        // Edited by hand since: that version is kept, and the user told.
        let edited = dir.join("settings.json.edited");
        let save = |json: &str| {
            let seq = SAVE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
            write_snapshot(&path, json, seq)
        };
        save("{\"version\": 1}\n").unwrap();
        assert!(!edited.exists());
        std::fs::write(&path, "by hand").unwrap();
        let err = save("{}\n").unwrap_err();
        assert!(err.contains("settings.json.edited"), "{err}");
        assert_eq!(std::fs::read_to_string(&edited).unwrap(), "by hand");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
        // Told once; a deleted file is written again without a word.
        save("{\"version\": 1}\n").unwrap();
        std::fs::remove_file(&path).unwrap();
        save("{}\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
        // There was none at the start, and one is put there while the app is
        // open, such as a restored backup: kept too.
        std::fs::remove_file(&edited).unwrap();
        *SAVE_LOCK.lock().unwrap() = None;
        std::fs::write(&path, "restored").unwrap();
        let err = save("{}\n").unwrap_err();
        assert!(err.contains("settings.json.edited"), "{err}");
        assert_eq!(std::fs::read_to_string(&edited).unwrap(), "restored");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Saved lower case, like the presets it is matched against; anything
    /// but `#rrggbb` is the default (`validate::hex_rgb` has the cases).
    #[test]
    fn accent_color_is_lower_case_hex_or_the_default() {
        let parse = |value: &str| {
            let text = serde_json::json!({ "appearance": { "accent_color": value, "gaps_in": 9 } });
            let (settings, warnings) = Settings::parse(&text.to_string());
            assert!(warnings.is_empty(), "{value:?}: {warnings:?}");
            assert_eq!(settings.appearance.gaps_in, 9, "{value:?}");
            settings
        };
        let settings = parse("#E62D42");
        assert_eq!(settings.appearance.accent_color, "#e62d42");
        let json = settings.to_json();
        assert!(json.contains(r##""accent_color": "#e62d42""##), "{json}");
        assert_eq!(parse("#7cafc2ff").appearance.accent_color, DEFAULT_ACCENT);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let (settings, warnings) =
            Settings::parse(r#"{ "future": 1, "appearance": { "sparkles": true } }"#);
        assert!(warnings.is_empty());
        assert_eq!(settings, Settings::default());
    }
}
