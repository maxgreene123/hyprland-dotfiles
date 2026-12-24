//! Display: mode, scale and VRR per monitor as an `hl.monitor` override in
//! generated.lua (live only until confirmed within 15 seconds, then saved),
//! night light through wl-gammarelay-rs, and the vibrance shader.
//!
//! "Config default" means no override: hyprland.lua's own monitor rule,
//! with its hand-written 270 Hz modeline that the kernel does not list,
//! stays in charge.
//!
//! An `hl.monitor` call builds on the rule Hyprland already has for the
//! same `output` text, and a modeline in that rule is tried before any
//! mode: such a rule pins its mode. hyprland.lua names its monitor by
//! description, so the override here, by output name, is a rule of its own
//! and wins as the later one. A trial Hyprland does not follow is ended
//! with a pointer to hyprland.lua.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use super::{Ctx, Page};
use crate::hypr::{self, MonitorInfo};
use crate::store::{MonitorOverride, NightLight};
use crate::task::{self, Latest};
use crate::{gamma, system, ui};

pub const PAGE: Page = Page {
    id: "display",
    title: "Display",
    icon: "video-display-symbolic",
    keywords: &[
        "monitor",
        "screen resolution",
        "refresh rate",
        "hz",
        "mode",
        "scale",
        "scaling",
        "vrr",
        "variable",
        "adaptive sync",
        "freesync",
        "g-sync",
        "night light",
        "blue light",
        "color temperature",
        "colour temperature",
        "brightness",
        "gamma",
        "vibrance",
    ],
    build,
};

/// Seconds before an unconfirmed monitor change is reverted.
const CONFIRM_SECONDS: u32 = if cfg!(test) { 3 } else { 15 };
/// How long Hyprland gets to switch modes before it is asked which one runs.
const MODE_CHECK: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 1500 });
/// How long a night light change gets before the page reads what there is now.
const NIGHT_SETTLE: Duration = Duration::from_millis(500);
const SCALES: [f64; 8] = [1.0, 1.25, 1.5, 1.6, 1.75, 2.0, 2.5, 3.0];
const VRR_LABELS: [&str; 4] = ["Off", "On", "Fullscreen only", "Fullscreen games and video"];

/// A mode from `availableModes`, as stored in settings.json.
#[derive(Debug, Clone, PartialEq)]
struct Mode {
    /// `1920x1080@239.76`
    value: String,
    label: String,
    width: u32,
    height: u32,
    refresh: f64,
}

/// Parses `1920x1080@239.76Hz` (hyprctl) or `1920x1080@239.76` (stored).
fn parse_mode(text: &str) -> Option<Mode> {
    let text = text.trim().trim_end_matches("Hz");
    let (size, rate) = text.split_once('@')?;
    let (width, height) = size.split_once('x')?;
    let (width, height): (u32, u32) = (width.parse().ok()?, height.parse().ok()?);
    let refresh: f64 = rate
        .parse()
        .ok()
        .filter(|r: &f64| r.is_finite() && *r > 0.0)?;
    let value = format!("{width}x{height}@{rate}");
    if !hypr::validate::monitor_mode(&value) {
        return None;
    }
    let hz = format!("{refresh:.2}");
    let hz = hz.trim_end_matches('0').trim_end_matches('.');
    Some(Mode {
        // A line that is too long breaks before the rate, not inside it.
        label: format!("{width} × {height} · {hz}\u{a0}Hz"),
        value,
        width,
        height,
        refresh,
    })
}

/// What a search in the mode list looks at, for "1920 × 1080 · 144 Hz":
/// "1920x1080 144 Hz" and "1920 x 1080 144 Hz".
fn mode_search_text(label: &str) -> String {
    let label = label.replace(" · ", " ").replace('\u{a0}', " ");
    format!("{} {}", label.replace(" × ", "x"), label.replace('×', "x"))
}

/// Whether `info` runs the mode `wanted`. A keyword such as `preferred`
/// names no mode to compare with.
fn mode_took(info: &MonitorInfo, wanted: &str) -> bool {
    parse_mode(wanted).is_none_or(|mode| {
        (mode.width, mode.height) == (info.width, info.height)
            && (mode.refresh - info.refresh_rate).abs() < 1.0
    })
}

/// Opens hyprland.lua in the default text editor, started as the editor
/// keybind starts it.
fn open_config(ctx: &Ctx) {
    let path = system::hypr_dir().join("hyprland.lua");
    let editor = gio::AppInfo::default_for_type("text/plain", false).and_then(|app| app.id());
    let opened = match (editor, path.to_str()) {
        (Some(id), Some(path)) => system::spawn("uwsm", &["app", "--", id.as_str(), path]),
        _ => Err("no default text editor".to_owned()),
    };
    if let Err(err) = opened {
        let path = system::display_path(&path);
        ctx.error(&format!("Could not open {path}: {err}"));
    }
}

/// The modes to offer: parsed, without duplicates, largest and fastest
/// first.
fn mode_list(available: &[String]) -> Vec<Mode> {
    let mut modes: Vec<Mode> = Vec::new();
    for mode in available.iter().filter_map(|m| parse_mode(m)) {
        if !modes.iter().any(|m| m.value == mode.value) {
            modes.push(mode);
        }
    }
    modes.sort_by(|a, b| {
        (u64::from(b.width) * u64::from(b.height))
            .cmp(&(u64::from(a.width) * u64::from(a.height)))
            .then(b.width.cmp(&a.width))
            .then(b.refresh.total_cmp(&a.refresh))
    });
    modes
}

/// Scales that give a whole-pixel logical size for `width` × `height`,
/// plus `current` if it is not one of them.
fn scale_options(width: u32, height: u32, current: f64) -> Vec<f64> {
    let whole = |size: u32, scale: f64| {
        let logical = f64::from(size) / scale;
        (logical - logical.round()).abs() < 1e-6
    };
    let mut scales: Vec<f64> = SCALES
        .into_iter()
        .filter(|&s| width == 0 || (whole(width, s) && whole(height, s)))
        .collect();
    if current.is_finite() && current > 0.0 && !scales.iter().any(|s| (s - current).abs() < 1e-6) {
        scales.push(current);
        scales.sort_by(f64::total_cmp);
    }
    scales
}

/// `scale` if a mode of this size allows it, else the nearest scale that
/// it does.
fn nearest_scale(width: u32, height: u32, scale: f64) -> f64 {
    let distance = |s: &f64| (s - scale).abs();
    scale_options(width, height, 0.0)
        .into_iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .unwrap_or(1.0)
}

/// What the monitor runs now, under its name.
fn current(info: &MonitorInfo) -> String {
    format!(
        "Now {} × {} at {:.2} Hz, scale {}",
        info.width,
        info.height,
        info.refresh_rate,
        scale_label(info.scale)
    )
}

fn scale_label(scale: f64) -> String {
    format!("{} %", hypr::lua_num(scale * 100.0))
}

const VIBRANCE_SUBTITLE: &str = "Boosts colour saturation with a screen shader (hyprshade)";

fn vibrance_script() -> PathBuf {
    system::home_dir().join(".config/hypr/scripts/vibrance.sh")
}

/// The rows of one monitor; changes are a draft until Apply.
struct Card {
    name: String,
    /// What Hyprland said last.
    info: RefCell<MonitorInfo>,
    modes: Vec<Mode>,
    mode_row: adw::ComboRow,
    scale_row: adw::ComboRow,
    scales: RefCell<Vec<f64>>,
    vrr_row: adw::ComboRow,
    apply_row: adw::ButtonRow,
    group: adw::PreferencesGroup,
    /// The stored override the rows were last set from.
    stored: RefCell<Option<MonitorOverride>>,
    updating: Cell<bool>,
}

/// A change waiting for "Keep Changes": live only (`Applier::set_preview`)
/// until then.
struct Pending {
    dialog: adw::AlertDialog,
    timer: Option<glib::SourceId>,
    output: String,
    draft: MonitorOverride,
}

struct State {
    ctx: Rc<Ctx>,
    /// Weak: the page's map handler owns this state.
    page: glib::WeakRef<adw::PreferencesPage>,
    loading: adw::PreferencesGroup,
    loading_row: adw::ActionRow,
    night: adw::PreferencesGroup,
    color: adw::PreferencesGroup,
    night_switch: adw::SwitchRow,
    vibrance_switch: adw::SwitchRow,
    cards: RefCell<Vec<Rc<Card>>>,
    pending: RefCell<Option<Pending>>,
    gamma: Latest,
    vibrance: Latest,
    monitor_reads: ui::Reads,
    /// A change of the setting outdates a read too.
    night_reads: ui::Reads,
    vibrance_reads: ui::Reads,
    /// Re-reads the monitors on hotplug.
    hotplug: RefCell<Option<ui::MonitorWatch>>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let (state, page) = build_state(ctx);
    // Re-read whenever the page is shown; the handler owns the state.
    ui::on_visit(&page, move || state.load(), || {});
    page.upcast()
}

fn build_state(ctx: &Rc<Ctx>) -> (Rc<State>, adw::PreferencesPage) {
    let page = adw::PreferencesPage::new();
    let loading = adw::PreferencesGroup::builder().title("Monitors").build();
    let row = adw::ActionRow::builder().title("Loading monitors…").build();
    loading.add(&row);
    page.add(&loading);

    let settings = ctx.store.get().display.clone();
    let night = adw::PreferencesGroup::builder()
        .title("Night Light")
        .description("Warmer colours and software dimming through wl-gammarelay-rs")
        .build();
    let night_switch = adw::SwitchRow::builder()
        .title("Night light")
        .active(settings.night_light.enabled)
        .build();
    night.add(&night_switch);
    let color = adw::PreferencesGroup::builder().title("Colour").build();
    let vibrance_switch = adw::SwitchRow::builder()
        .title("Vibrance")
        .subtitle(VIBRANCE_SUBTITLE)
        .active(settings.vibrance)
        .build();
    color.add(&vibrance_switch);

    let state = Rc::new(State {
        ctx: ctx.clone(),
        page: page.downgrade(),
        loading,
        loading_row: row,
        night: night.clone(),
        color: color.clone(),
        night_switch: night_switch.clone(),
        vibrance_switch: vibrance_switch.clone(),
        cards: RefCell::default(),
        pending: RefCell::default(),
        gamma: Latest::new(Duration::from_millis(40)),
        vibrance: Latest::new(Duration::from_millis(40)),
        monitor_reads: ui::Reads::default(),
        night_reads: ui::Reads::default(),
        vibrance_reads: ui::Reads::default(),
        hotplug: RefCell::default(),
    });

    // Weak references: the state holds these rows' groups.
    let temperature = {
        let state = Rc::downgrade(&state);
        ui::slider_row(
            "Colour temperature",
            Some("Kelvin; lower is warmer"),
            (1500.0, 6500.0, 100.0),
            0,
            settings.night_light.temperature.into(),
            move |v| {
                if let Some(state) = state.upgrade() {
                    state.set_night(|n| n.temperature = v.round() as u32);
                }
            },
        )
    };
    let brightness = {
        let state = Rc::downgrade(&state);
        ui::slider_row(
            "Brightness",
            Some("Dims the picture, not the backlight"),
            (0.3, 1.0, 0.01),
            2,
            settings.night_light.brightness,
            move |v| {
                if let Some(state) = state.upgrade() {
                    state.set_night(|n| n.brightness = v);
                }
            },
        )
    };
    for row in [&temperature, &brightness] {
        night_switch
            .bind_property("active", row, "sensitive")
            .sync_create()
            .build();
        night.add(row);
    }
    {
        let state = Rc::downgrade(&state);
        night_switch.connect_active_notify(move |row| {
            if let Some(state) = state.upgrade() {
                let on = row.is_active();
                state.set_night(|n| n.enabled = on);
            }
        });
    }
    {
        let state = Rc::downgrade(&state);
        vibrance_switch.connect_active_notify(move |row| {
            if let Some(state) = state.upgrade() {
                state.set_vibrance(row.is_active());
            }
        });
    }
    page.add(&night);
    page.add(&color);

    // Closing the window while a change waits for confirmation reverts
    // it, like the timeout would.
    if let Some(window) = ctx.window() {
        let weak = Rc::downgrade(&state);
        window.connect_close_request(move |_| {
            if let Some(state) = weak.upgrade() {
                state.resolve(false, true);
            }
            glib::Propagation::Proceed
        });
    }
    {
        let weak = Rc::downgrade(&state);
        let watch = ui::MonitorWatch::new(&page, move || {
            if let Some(state) = weak.upgrade() {
                state.load();
            }
        });
        state.hotplug.replace(watch);
    }
    (state, page)
}

impl State {
    /// Reads the monitors and the live night light and vibrance state.
    fn load(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let read = self.monitor_reads.start();
        task::read(hypr::monitors, move |result| {
            if let Some(state) = weak.upgrade()
                && state.monitor_reads.is_newest(read)
            {
                state.show_monitors(result);
            }
        });
        self.read_night();
        self.read_vibrance();
    }

    /// Shows what wl-gammarelay-rs has now.
    fn read_night(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let read = self.night_reads.start();
        task::read(gamma::read, move |result| {
            let Some(state) = weak.upgrade() else { return };
            if !state.night_reads.is_newest(read) {
                return;
            }
            let text = match result {
                Ok((kelvin, brightness)) => format!(
                    "Now {kelvin} K at {} % brightness",
                    (brightness * 100.0).round()
                ),
                Err(_) => {
                    "wl-gammarelay-rs is not running; the setting applies at next login".to_owned()
                }
            };
            state.night_switch.set_subtitle(&text);
        });
    }

    fn read_vibrance(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let read = self.vibrance_reads.start();
        task::read(
            || system::run("hyprshade", &["current"]),
            move |result| {
                let Some(state) = weak.upgrade() else { return };
                if !state.vibrance_reads.is_newest(read) {
                    return;
                }
                let now = match result {
                    Ok(current) if current.contains("vibrance") => " · now on",
                    Ok(_) => " · now off",
                    Err(_) => "",
                };
                state
                    .vibrance_switch
                    .set_subtitle(&format!("{VIBRANCE_SUBTITLE}{now}"));
            },
        );
    }

    fn show_monitors(self: &Rc<Self>, result: Result<Vec<MonitorInfo>, String>) {
        if self.pending.borrow().is_some() {
            return; // keep the rows the dialog is about
        }
        let Some(page) = self.page.upgrade() else {
            return;
        };
        if let Ok(monitors) = &result
            && self.update_cards(monitors)
        {
            return;
        }
        ui::keep_place(&page, || self.replace_cards(&page, result));
    }

    /// Shows what changed in the rows there are, if they are for `monitors`:
    /// new ones would lose a choice not applied yet, and close an open list.
    fn update_cards(&self, monitors: &[MonitorInfo]) -> bool {
        let cards = self.cards.borrow();
        let same = !cards.is_empty()
            && cards.len() == monitors.len()
            && cards
                .iter()
                .zip(monitors)
                .all(|(card, now)| card.is_for(now));
        if same {
            for (card, now) in cards.iter().zip(monitors) {
                card.update(now, self.stored(&now.name).as_ref());
            }
        }
        same
    }

    fn replace_cards(
        self: &Rc<Self>,
        page: &adw::PreferencesPage,
        result: Result<Vec<MonitorInfo>, String>,
    ) {
        for card in self.cards.take() {
            page.remove(&card.group);
        }
        // Monitor groups go first, so take the others off and re-add them.
        for group in [&self.loading, &self.night, &self.color] {
            if group.is_ancestor(page) {
                page.remove(group);
            }
        }
        match result {
            Ok(monitors) if !monitors.is_empty() => {
                let cards: Vec<_> = monitors.into_iter().map(|m| self.card(m)).collect();
                for card in &cards {
                    page.add(&card.group);
                }
                self.cards.replace(cards);
            }
            Ok(_) => {
                self.set_loading_text("No monitors reported by Hyprland");
                page.add(&self.loading);
            }
            Err(err) => {
                self.set_loading_text(&format!("Could not read monitors: {err}"));
                page.add(&self.loading);
            }
        }
        page.add(&self.night);
        page.add(&self.color);
    }

    fn set_loading_text(&self, text: &str) {
        self.loading_row.set_title(&glib::markup_escape_text(text));
    }

    // ---- monitors ---------------------------------------------------------

    fn card(self: &Rc<Self>, info: MonitorInfo) -> Rc<Card> {
        let mut modes = mode_list(&info.available_modes);
        // A saved mode the output does not list (or a keyword such as
        // `preferred`) stays selectable, so the rows show what is saved.
        if let Some(saved) = self.stored(&info.name).and_then(|o| o.mode)
            && !modes.iter().any(|m| m.value == saved)
        {
            let mut mode = parse_mode(&saved).unwrap_or_else(|| Mode {
                value: saved.clone(),
                label: saved.clone(),
                width: info.width,
                height: info.height,
                refresh: 0.0,
            });
            mode.label.push_str(" (saved)");
            modes.insert(0, mode);
        }
        let title = if info.model.is_empty() {
            info.name.clone()
        } else {
            format!("{} · {}", info.name, info.model)
        };
        let group = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(&title))
            .description(current(&info))
            .build();

        let mut labels = vec!["Config default (hyprland.lua)"];
        labels.extend(modes.iter().map(|m| m.label.as_str()));
        let mode_row = adw::ComboRow::builder()
            .title("Mode")
            .subtitle("Config default keeps the monitor rule in hyprland.lua, including a hand-written modeline")
            .model(&gtk::StringList::new(&labels))
            .enable_search(true)
            .build();
        // "1920x1080" and "144" find a mode too.
        let label = gtk::StringObject::this_expression("string");
        mode_row.set_expression(Some(label.chain_closure::<String>(glib::closure!(
            |_: Option<glib::Object>, label: &str| mode_search_text(label)
        ))));
        mode_row.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
        ui::pick_first_match(&mode_row);
        let scale_row = adw::ComboRow::builder()
            .title("Scale")
            .model(&gtk::StringList::new(&[]))
            .build();
        let vrr_row = adw::ComboRow::builder()
            .title("Variable refresh rate")
            .subtitle(
                "May flicker: some panels, like the VG259QM this config is written for, \
                 change brightness with the refresh rate (see hyprland.lua)",
            )
            .model(&gtk::StringList::new(&VRR_LABELS[..3]))
            .build();
        let apply_row = adw::ButtonRow::builder()
            .title("Apply")
            .sensitive(false)
            .build();
        apply_row.add_css_class("suggested-action");
        for row in [&mode_row, &vrr_row] {
            ui::show_whole_items(row); // their subtitles are long
        }
        for row in [&mode_row, &scale_row, &vrr_row] {
            group.add(row);
        }
        group.add(&apply_row);

        let card = Rc::new(Card {
            name: info.name.clone(),
            info: RefCell::new(info),
            modes,
            mode_row: mode_row.clone(),
            scale_row: scale_row.clone(),
            scales: RefCell::default(),
            vrr_row: vrr_row.clone(),
            apply_row: apply_row.clone(),
            group,
            stored: RefCell::default(),
            updating: Cell::new(false),
        });
        card.show(self.stored(&card.name).as_ref());

        let weak = Rc::downgrade(&card);
        mode_row.connect_selected_notify(move |_| {
            if let Some(card) = weak.upgrade()
                && !card.updating.get()
            {
                card.mode_changed();
            }
        });
        for row in [&scale_row, &vrr_row] {
            let weak = Rc::downgrade(&card);
            row.connect_selected_notify(move |_| {
                if let Some(card) = weak.upgrade()
                    && !card.updating.get()
                {
                    card.update_apply(card.draft() != card.stored_cache());
                }
            });
        }
        let state = Rc::downgrade(self);
        let weak = Rc::downgrade(&card);
        apply_row.connect_activated(move |_| {
            if let (Some(state), Some(card)) = (state.upgrade(), weak.upgrade()) {
                state.apply(&card);
            }
        });
        card
    }

    /// The stored override for an output, only if it sets a mode (one
    /// without a mode renders nothing).
    fn stored(&self, output: &str) -> Option<MonitorOverride> {
        self.ctx
            .store
            .get()
            .display
            .monitors
            .get(output)
            .filter(|m| m.mode.is_some())
            .cloned()
    }

    fn apply(self: &Rc<Self>, card: &Rc<Card>) {
        let output = card.name.clone();
        let previous = self.stored(&output);
        let draft = card.draft();
        if draft == previous {
            return;
        }
        let ctx = &self.ctx;
        match draft {
            None => {
                ctx.store.update(|s| {
                    s.display.monitors.remove(&output);
                });
                ctx.apply_hyprland();
                ctx.toast(&format!(
                    "{output} uses the monitor rule from hyprland.lua again (Hyprland reloads)"
                ));
                card.show(None);
                self.reload_soon();
            }
            Some(draft) => {
                // Nothing could confirm it.
                let Some(window) = ctx.window() else { return };
                // On trial: evaluated live only. settings.json and
                // generated.lua keep the previous rule until "Keep", so a
                // mode that blanks the screen is gone after a power cycle.
                ctx.applier
                    .set_preview(Some((output.clone(), draft.clone())));
                ctx.apply_hyprland();
                card.show(Some(&draft));
                self.ask_keep(&window, output.clone(), draft.clone());
                self.check_mode_soon(output, draft);
            }
        }
    }

    fn ask_keep(
        self: &Rc<Self>,
        window: &adw::ApplicationWindow,
        output: String,
        draft: MonitorOverride,
    ) {
        let body = |left: u32| format!("The previous settings come back in {left} seconds.");
        let dialog = adw::AlertDialog::new(
            Some("Keep these display settings?"),
            Some(&body(CONFIRM_SECONDS)),
        );
        dialog.add_responses(&[("revert", "Revert"), ("keep", "Keep Changes")]);
        dialog.set_response_appearance("keep", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("revert"));
        dialog.set_close_response("revert");
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            if let Some(state) = weak.upgrade() {
                // The dialog closes itself after a response.
                state.resolve(response == "keep", false);
            }
        });
        let left = Cell::new(CONFIRM_SECONDS);
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_seconds_local(1, move || {
            let Some(state) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            left.set(left.get().saturating_sub(1));
            if left.get() == 0 {
                if let Some(pending) = state.pending.borrow_mut().as_mut() {
                    pending.timer = None; // this source ends by returning Break
                }
                state.resolve(false, true);
                return glib::ControlFlow::Break;
            }
            if let Some(pending) = state.pending.borrow().as_ref() {
                pending.dialog.set_body(&body(left.get()));
            }
            glib::ControlFlow::Continue
        });
        self.pending.replace(Some(Pending {
            dialog: dialog.clone(),
            timer: Some(timer),
            output,
            draft,
        }));
        dialog.present(Some(window));
        // In a narrow window the last response is the first button, and GTK
        // gives the focus to that: Enter would keep a mode nobody can read.
        let buttons = ui::find::<gtk::Button>(&dialog).into_iter();
        let revert = buttons.filter(|button| button.label().is_some_and(|label| label == "Revert"));
        revert.for_each(|button| dialog.set_focus(Some(&button)));
    }

    /// Asks Hyprland, once it has had time to switch, whether it runs the
    /// mode on trial. If its config pins another one, the trial ends.
    fn check_mode_soon(self: &Rc<Self>, output: String, draft: MonitorOverride) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(MODE_CHECK, move || {
            task::read(hypr::monitors, move |result| {
                let Some(state) = weak.upgrade() else { return };
                let monitors = result.unwrap_or_default();
                let Some(info) = monitors.iter().find(|m| m.name == output) else {
                    return;
                };
                // Not kept or reverted meanwhile, nor a later trial.
                let on_trial = state
                    .pending
                    .borrow()
                    .as_ref()
                    .is_some_and(|p| p.output == output && p.draft == draft);
                let took = draft.mode.as_deref().is_none_or(|m| mode_took(info, m));
                if on_trial && !took {
                    state.resolve(false, true);
                    state.say_pinned(info);
                }
            });
        });
    }

    /// Says that hyprland.lua decides this monitor's mode, and offers to
    /// open it.
    fn say_pinned(&self, info: &MonitorInfo) {
        let Some(window) = self.ctx.window() else {
            return;
        };
        let body = format!(
            "{} stays at {} × {} at {:.2} Hz. Its monitor rule in hyprland.lua sets a mode \
             that a mode chosen here cannot replace, such as a modeline. Change the mode there.",
            info.name, info.width, info.height, info.refresh_rate
        );
        let dialog = adw::AlertDialog::new(Some("Hyprland kept its mode"), Some(&body));
        dialog.add_responses(&[("close", "Close"), ("open", "Open hyprland.lua")]);
        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("open"));
        dialog.set_close_response("close");
        let ctx = Rc::downgrade(&self.ctx);
        dialog.connect_response(None, move |_, response| {
            if response == "open"
                && let Some(ctx) = ctx.upgrade()
            {
                open_config(&ctx);
            }
        });
        dialog.present(Some(&window));
    }

    /// Ends a pending change: keeps it (saved to settings.json, written to
    /// generated.lua), or ends the trial, which puts the previous rule
    /// back live. On window close the app stays alive until that is done
    /// (`hypr::Applier`).
    fn resolve(self: &Rc<Self>, keep: bool, close_dialog: bool) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if let Some(timer) = pending.timer {
            timer.remove();
        }
        if close_dialog {
            pending.dialog.force_close();
        }
        let ctx = &self.ctx;
        ctx.applier.set_preview(None);
        let Pending { output, draft, .. } = pending;
        if keep {
            ctx.store.update(|s| {
                s.display.monitors.insert(output, draft);
            });
        } else {
            for card in self.cards.borrow().iter().filter(|c| c.name == output) {
                card.show(self.stored(&output).as_ref());
            }
            ctx.toast("Display settings reverted");
        }
        ctx.apply_hyprland();
        self.reload_soon();
    }

    /// Re-reads the monitors once Hyprland has applied the change.
    fn reload_soon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(1200), move || {
            if let Some(state) = weak.upgrade() {
                state.load();
            }
        });
    }

    // ---- night light and vibrance ----------------------------------------

    fn set_night(self: &Rc<Self>, change: impl FnOnce(&mut NightLight)) {
        let ctx = &self.ctx;
        if !ctx.store.update(|s| change(&mut s.display.night_light)) {
            return;
        }
        ctx.apply_hyprland(); // the session-start part of generated.lua
        // `load` read the "Now …" text before this change, or is about to.
        // After the last change of a burst it is read again.
        let change = self.night_reads.start();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(NIGHT_SETTLE, move || {
            if let Some(state) = weak.upgrade()
                && state.night_reads.is_newest(change)
            {
                state.read_night();
            }
        });
        let night = ctx.store.get().display.night_light.clone();
        let (kelvin, brightness) = if night.enabled {
            (night.temperature, night.brightness)
        } else {
            (gamma::NEUTRAL_KELVIN, 1.0)
        };
        self.gamma.run(
            move || gamma::apply(kelvin, brightness),
            ctx.report("Night light"),
        );
    }

    fn set_vibrance(self: &Rc<Self>, on: bool) {
        let ctx = &self.ctx;
        if !ctx.store.update(|s| s.display.vibrance = on) {
            return;
        }
        ctx.apply_hyprland();
        // `load` read the "now on/off" suffix before this change, or is
        // about to.
        self.vibrance_reads.start();
        self.vibrance_switch.set_subtitle(VIBRANCE_SUBTITLE);
        let (weak, report) = (Rc::downgrade(self), ctx.report("Vibrance"));
        // `Latest`: quick on, off ends off, however the runs interleave.
        self.vibrance.run(
            move || {
                let script = vibrance_script();
                let script = script.to_str().ok_or("vibrance.sh path is not UTF-8")?;
                system::run(script, &[if on { "on" } else { "off" }]).map(|_| ())
            },
            move |err| {
                report(err);
                if let Some(state) = weak.upgrade() {
                    state.read_vibrance(); // the switch shows what is saved
                }
            },
        );
    }
}

impl Card {
    /// Whether these rows can show `now`: the same monitor with the same
    /// modes.
    fn is_for(&self, now: &MonitorInfo) -> bool {
        let info = self.info.borrow();
        (&info.name, &info.model, &info.available_modes)
            == (&now.name, &now.model, &now.available_modes)
    }

    /// Shows what Hyprland says now; a choice not applied yet stays.
    fn update(&self, now: &MonitorInfo, stored: Option<&MonitorOverride>) {
        let chosen = self.draft() != self.stored_cache();
        self.group.set_description(Some(&current(now)));
        self.info.replace(now.clone());
        if !chosen {
            self.show(stored);
        }
    }

    fn stored_cache(&self) -> Option<MonitorOverride> {
        self.stored.borrow().clone()
    }

    /// Sets the rows to `stored` (or the config default and live values).
    fn show(&self, stored: Option<&MonitorOverride>) {
        self.updating.set(true);
        self.stored.replace(stored.cloned());
        let index = stored
            .and_then(|o| o.mode.as_deref())
            .and_then(|mode| self.modes.iter().position(|m| m.value == mode))
            .map_or(0, |i| i + 1);
        self.mode_row.set_selected(index as u32);
        let scale = stored.map_or_else(|| self.info.borrow().scale, |o| o.scale);
        self.fill_scales(scale);
        let vrr = stored.map_or_else(|| u32::from(self.info.borrow().vrr), |o| o.vrr);
        let labels = if vrr == 3 {
            &VRR_LABELS[..]
        } else {
            &VRR_LABELS[..3]
        };
        ui::set_combo_items(&self.vrr_row, labels);
        self.vrr_row.set_selected(vrr.min(3));
        self.set_override_rows(index != 0);
        self.updating.set(false);
        self.update_apply(false);
    }

    fn set_override_rows(&self, overriding: bool) {
        for row in [&self.scale_row, &self.vrr_row] {
            row.set_sensitive(overriding);
        }
    }

    fn selected_mode(&self) -> Option<&Mode> {
        match self.mode_row.selected() {
            0 | gtk::INVALID_LIST_POSITION => None,
            i => self.modes.get(i as usize - 1),
        }
    }

    /// The selected mode's size; without one, the size now.
    fn size(&self) -> (u32, u32) {
        let info = self.info.borrow();
        self.selected_mode()
            .map_or((info.width, info.height), |m| (m.width, m.height))
    }

    /// `scale` is in use, or saved, at the selected mode's size. Such a
    /// scale is fine even if it is not a listed one: hyprctl reports 4/3
    /// as 1.33.
    fn scale_in_use(&self, scale: f64) -> bool {
        let info = self.info.borrow();
        let live = (info.width, info.height) == self.size() && info.scale == scale;
        let saved = self.stored_cache().is_some_and(|stored| {
            let mode = self
                .modes
                .iter()
                .find(|m| Some(&m.value) == stored.mode.as_ref());
            mode.is_some_and(|m| (m.width, m.height) == self.size()) && stored.scale == scale
        });
        live || saved
    }

    /// Scale choices for the selected mode's size, selecting `scale`.
    fn fill_scales(&self, scale: f64) {
        let (width, height) = self.size();
        let scales = scale_options(width, height, scale);
        let labels: Vec<String> = scales.iter().map(|s| scale_label(*s)).collect();
        ui::set_combo_items(&self.scale_row, &labels);
        let index = scales
            .iter()
            .position(|s| (s - scale).abs() < 1e-6)
            .unwrap_or(0);
        self.scale_row.set_selected(index as u32);
        self.scales.replace(scales);
    }

    fn mode_changed(&self) {
        let overriding = self.selected_mode().is_some();
        self.updating.set(true);
        // Keep the chosen scale where the new size allows it; back on the
        // config default, show what the config gives.
        let scale = if overriding {
            let chosen = self.chosen_scale();
            let (width, height) = self.size();
            if self.scale_in_use(chosen) {
                chosen
            } else {
                nearest_scale(width, height, chosen)
            }
        } else {
            self.info.borrow().scale
        };
        self.fill_scales(scale);
        if !overriding {
            self.vrr_row.set_selected(u32::from(self.info.borrow().vrr));
        }
        self.set_override_rows(overriding);
        self.updating.set(false);
        self.update_apply(self.draft() != self.stored_cache());
    }

    fn chosen_scale(&self) -> f64 {
        self.scales
            .borrow()
            .get(self.scale_row.selected() as usize)
            .copied()
            .unwrap_or(1.0)
    }

    fn update_apply(&self, changed: bool) {
        if !changed && self.apply_row.is_focus() {
            // The row loses the focus, which would go to the search field.
            ui::focus_new(self.mode_row.upcast_ref());
        }
        self.apply_row.set_sensitive(changed);
    }

    /// The override the rows describe; `None` for the config default.
    fn draft(&self) -> Option<MonitorOverride> {
        let mode = self.selected_mode()?;
        let stored = self.stored_cache();
        let info = self.info.borrow();
        Some(MonitorOverride {
            mode: Some(mode.value.clone()),
            // Keep the layout: the stored position, else where it is now.
            position: stored
                .map(|s| s.position)
                .unwrap_or_else(|| format!("{}x{}", info.x, info.y)),
            scale: self.chosen_scale(),
            vrr: self.vrr_row.selected().min(3),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{self, row, stub, wait};
    use super::*;

    /// A trial that Hyprland does not follow, as with a modeline in the
    /// rule for the same output, is ended and explained; one it follows
    /// waits for its answer. The child's `hyprctl` reports the mode in
    /// monitors.json whatever it is told.
    #[test]
    fn a_trial_hyprland_does_not_follow_is_ended() {
        let dir = system::scratch_dir("display-pinned");
        testing::stub_session(&dir, &[("hyprctl", FROM_FILE)]);
        for (path, text) in [
            (
                "config/mimeapps.list",
                "[Default Applications]\ntext/plain=an-editor.desktop\n",
            ),
            (
                "data/applications/an-editor.desktop",
                "[Desktop Entry]\nType=Application\nName=Editor\nExec=true %f\nMimeType=text/plain;\n",
            ),
        ] {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        system::gtk_child("pages::display::tests::child_pinned_mode", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_trial_hyprland_does_not_follow_is_ended"]
    fn child_pinned_mode() {
        let ctx = testing::ctx();
        let report = |width, height, rate| {
            report(&[("DP-9", "Left", width, height, rate, false)]);
        };
        report(1920, 1080, 269.95);
        let state = RefCell::new(None);
        let window = testing::open_app(&ctx, || {
            let (built, page) = build_state(&ctx);
            state.replace(Some(built));
            page.upcast()
        });
        let state = state.take().unwrap();
        let heading = || {
            let dialog = window.visible_dialog().and_downcast::<adw::AlertDialog>();
            dialog.and_then(|dialog| dialog.heading()).map(String::from)
        };
        let try_mode = |label: &str| {
            state.load();
            assert!(wait(|| !state.cards.borrow().is_empty()));
            let card = state.cards.borrow()[0].clone();
            testing::pick(&card.mode_row, label);
            testing::enter(&card.apply_row);
            assert!(wait(|| state.pending.borrow().is_some()));
        };

        // On the modeline, and staying there.
        let path = system::hypr_dir().join("hyprland.lua");
        let open = format!("uwsm app -- an-editor.desktop {}", path.display());
        for (button, commands) in [
            ("Open hyprland.lua", vec![open.as_str()]),
            ("Close", vec![]),
        ] {
            try_mode("1280 × 720 · 60\u{a0}Hz");
            assert!(wait(|| state.pending.borrow().is_none()));
            assert_eq!(heading().as_deref(), Some("Hyprland kept its mode"));
            assert!(ctx.store.get().display.monitors.is_empty());
            let page = window.content().unwrap();
            // Also when it is answered after the monitors are read again.
            testing::settle(Duration::from_millis(1500));
            testing::press(&testing::dialog(&page), button);
            assert!(testing::no_dialog(&page));
            testing::expect_commands(&["uwsm"], &commands);
            let focus = testing::focus(&page).expect("the focus");
            let mode = row::<adw::ComboRow>(&page, "Mode");
            assert!(focus == mode || focus.is_ancestor(&mode), "{focus:?}");
            assert_eq!(testing::picked(&mode), DEFAULT);
        }

        // Hyprland switches: the trial goes on until it is answered.
        report(1280, 720, 60.0);
        try_mode("1920 × 1080 · 144\u{a0}Hz");
        report(1920, 1080, 144.0);
        testing::settle(MODE_CHECK + Duration::from_millis(700));
        assert_eq!(heading().as_deref(), Some("Keep these display settings?"));
        state.resolve(true, true);
        let kept = ctx.store.get().display.monitors["DP-9"].mode.clone();
        assert_eq!(kept.as_deref(), Some("1920x1080@144.00"));
    }

    /// A mode is found by what people type, and Apply does not lose the
    /// focus to the search field when it starts a trial.
    #[test]
    fn the_monitor_rows_work_from_the_keyboard() {
        let dir = system::scratch_dir("display-rows");
        stub(&dir, "hyprctl", HYPRCTL);
        system::gtk_child("pages::display::tests::child_monitor_rows", &dir);
    }

    /// Two modes for one monitor, and `ok` to everything else.
    const HYPRCTL: &str = "case \"$*\" in *monitors*) echo '[{\"name\": \"DP-3\", \
         \"width\": 1920, \"height\": 1080, \"refreshRate\": 269.95, \"scale\": 1.0, \
         \"availableModes\": [\"1920x1080@144.00Hz\", \"1280x720@60.00Hz\"]}]';; \
         *) echo ok;; esac";

    #[test]
    #[ignore = "run in a child process by the_monitor_rows_work_from_the_keyboard"]
    fn child_monitor_rows() {
        let (state, page) = build_state(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        state.load();
        assert!(wait(|| !state.cards.borrow().is_empty()));
        let card = state.cards.borrow()[0].clone();

        let found = |search: &str| -> Vec<String> {
            let filter = gtk::StringFilter::new(card.mode_row.expression());
            filter.set_match_mode(card.mode_row.search_match_mode());
            filter.set_search(Some(search));
            let modes = gtk::FilterListModel::new(card.mode_row.model(), Some(filter));
            let modes = (0..modes.n_items()).map(|i| modes.item(i));
            let modes = modes.map(|mode| mode.and_downcast::<gtk::StringObject>());
            modes.map(|mode| mode.unwrap().string().into()).collect()
        };
        assert_eq!(found("1280x7"), ["1280 × 720 · 60\u{a0}Hz"]);
        assert_eq!(found("1280 x 720"), found("1280x7"));
        assert_eq!(found("144 hz"), ["1920 × 1080 · 144\u{a0}Hz"]);
        assert_eq!(found("config").len(), 1);
        // Down and Enter pick the first match, which has the focus.
        for (typed, picked) in [("0", 1), ("720", 2), ("hz", 1)] {
            // Also when the mode chosen before is a later match.
            testing::pick_by_search(&window, &card.mode_row, typed);
            assert_eq!(card.mode_row.selected(), picked, "{typed:?}");
        }

        card.update_apply(true);
        card.apply_row.grab_focus();
        assert!(card.apply_row.is_focus());
        card.update_apply(false);
        let focus = gtk::prelude::GtkWindowExt::focus(&window);
        assert_eq!(focus.as_ref(), Some(card.mode_row.upcast_ref()));
    }

    /// After a change too, the page says what runs, or that nothing does.
    /// The child's `busctl` works once there is a file `night`; there is no
    /// vibrance.sh.
    #[test]
    fn a_change_leaves_the_status_true() {
        let dir = system::scratch_dir("display-status");
        stub(&dir, "hyprctl", HYPRCTL);
        stub(
            &dir,
            "busctl",
            "cd \"$XDG_CONFIG_HOME\"; [ -e night ] || exit 1; all=\"$*\"\n\
             case \"$*\" in *get*Temperature*) cat night;; *get*) echo d 1;; \
             *Temperature*) echo \"${all#*Temperature }\" > night;; esac",
        );
        stub(&dir, "hyprshade", "echo vibrance");
        system::gtk_child("pages::display::tests::child_status", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_change_leaves_the_status_true"]
    fn child_status() {
        let (state, _page) = build_state(&testing::ctx());
        state.load();
        let night = || state.night_switch.subtitle().unwrap_or_default();
        let vibrance = || state.vibrance_switch.subtitle().unwrap_or_default();
        let missing = "wl-gammarelay-rs is not running; the setting applies at next login";
        assert!(wait(|| night() == missing));
        assert!(wait(|| vibrance().ends_with("now on")));

        state.set_night(|night| night.enabled = true);
        assert_eq!(night(), missing);
        let config = std::env::var("XDG_CONFIG_HOME").unwrap();
        std::fs::write(format!("{config}/night"), "q 6500").unwrap();
        state.set_night(|night| night.temperature = 3000);
        assert!(wait(|| night() == "Now 3000 K at 100 % brightness"));

        state.set_vibrance(true);
        assert!(!vibrance().contains("now"));
        assert!(wait(|| vibrance().ends_with("now on")));
    }

    /// From `hyprctl monitors -j` on the VG259QM (the 270 Hz modeline is
    /// not among them).
    fn available() -> Vec<String> {
        [
            "1920x1080@144.00Hz",
            "1920x1080@239.76Hz",
            "1920x1080@60.00Hz",
            "1920x1080@60.00Hz",
            "1280x720@60.00Hz",
            "2560x1440@59.95Hz",
            "garbage",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn modes_parse_and_validate() {
        let mode = parse_mode("1920x1080@239.76Hz").unwrap();
        assert_eq!(mode.value, "1920x1080@239.76");
        assert_eq!(mode.label, "1920 × 1080 · 239.76\u{a0}Hz");
        assert_eq!(
            parse_mode("1920x1080@60.00Hz").unwrap().label,
            "1920 × 1080 · 60\u{a0}Hz"
        );
        assert_eq!(parse_mode("1920x1080@144").unwrap().value, "1920x1080@144");
        assert!(parse_mode("modeline 630.12 1920").is_none());
        assert!(parse_mode("1920x1080@0Hz").is_none());
        assert!(hypr::validate::monitor_mode(
            &parse_mode("640x480@59.94Hz").unwrap().value
        ));
    }

    #[test]
    fn mode_list_dedups_and_sorts() {
        let values: Vec<_> = mode_list(&available())
            .into_iter()
            .map(|m| m.value)
            .collect();
        assert_eq!(
            values,
            [
                "2560x1440@59.95",
                "1920x1080@239.76",
                "1920x1080@144.00",
                "1920x1080@60.00",
                "1280x720@60.00",
            ]
        );
    }

    #[test]
    fn scales_keep_whole_logical_pixels() {
        assert_eq!(
            scale_options(1920, 1080, 1.0),
            [1.0, 1.25, 1.5, 1.6, 2.0, 2.5, 3.0]
        );
        // 1.75 gives 617.14 logical rows at 1080p, but a stored value stays.
        assert!(scale_options(1920, 1080, 1.75).contains(&1.75));
        assert_eq!(scale_label(1.25), "125 %");
    }

    #[test]
    fn a_mode_that_hyprland_did_not_take_is_noticed() {
        // The VG259QM on its 270 Hz modeline.
        let info = MonitorInfo {
            name: "DP-3".into(),
            width: 1920,
            height: 1080,
            refresh_rate: 269.95001,
            ..Default::default()
        };
        assert!(!mode_took(&info, "1920x1080@144.00"));
        assert!(!mode_took(&info, "1280x720@60.00"));
        assert!(mode_took(&info, "1920x1080@270"));
        // Hyprland reports 59.94 for a mode asked for as 60, and the like.
        let info = MonitorInfo {
            refresh_rate: 59.94,
            ..info
        };
        assert!(mode_took(&info, "1920x1080@60.00"));
        // Nothing to compare a keyword with.
        assert!(mode_took(&info, "preferred"));
        // Picking another mode moves the scale to one it allows.
        assert_eq!(nearest_scale(1920, 1080, 1.5), 1.5);
        assert_eq!(nearest_scale(1280, 1024, 1.5), 1.6);
        assert_eq!(nearest_scale(832, 624, 1.5), 1.6);
        assert_eq!(nearest_scale(1366, 768, 1.5), 1.0);
    }

    /// The monitors come from a file that a test changes (`report`). Once
    /// there is a file `refuses`, Hyprland refuses every change.
    const FROM_FILE: &str = "case \"$*\" in *monitors*) exec cat \"$HOME/monitors.json\";; esac\n\
         [ -e \"$HOME/refuses\" ] && { echo 'bad rule'; exit 0; }; echo ok";

    fn report(monitors: &[(&str, &str, u32, u32, f64, bool)]) {
        let monitors = monitors.iter().map(|(name, model, width, height, rate, vrr)| {
            serde_json::json!({
                "name": name, "model": model, "width": width, "height": height,
                "refreshRate": rate, "x": 0, "y": 0, "scale": 1.0, "vrr": vrr,
                "availableModes": ["1920x1080@144.00Hz", "1920x1080@60.00Hz", "1280x720@60.00Hz"],
            })
        });
        let text = serde_json::Value::from_iter(monitors).to_string();
        std::fs::write(system::home_dir().join("monitors.json"), text).unwrap();
    }

    const LEFT: (&str, &str, u32, u32, f64, bool) = ("DP-9", "Left", 1920, 1080, 270.0, false);
    const RIGHT: (&str, &str, u32, u32, f64, bool) = ("DP-8", "Right", 1920, 1080, 60.0, false);

    /// The group of the monitor called `name`.
    fn monitor(page: &impl IsA<gtk::Widget>, name: &str) -> adw::PreferencesGroup {
        let mut groups = testing::find::<adw::PreferencesGroup>(page).into_iter();
        let found = groups.find(|group| group.title().starts_with(name));
        found.expect(name)
    }

    /// What the rows of a monitor show: mode, scale, VRR, and whether Apply
    /// can be used.
    fn shown(group: &adw::PreferencesGroup) -> (String, String, String, bool) {
        let combo = |title| testing::picked(&row(group, title)).replace('\u{a0}', " ");
        let apply = row::<adw::ButtonRow>(group, "Apply").is_sensitive();
        (
            combo("Mode"),
            combo("Scale"),
            combo("Variable refresh rate"),
            apply,
        )
    }

    fn rows(mode: &str, scale: &str, vrr: &str, apply: bool) -> (String, String, String, bool) {
        (mode.into(), scale.into(), vrr.into(), apply)
    }

    const DEFAULT: &str = "Config default (hyprland.lua)";

    /// A change is on trial until it is kept: on Revert, Escape, no answer
    /// or a closed window the rows, the file and Hyprland go back.
    #[test]
    fn a_monitor_change_is_kept_or_goes_back() {
        let dir = system::scratch_dir("display-trial");
        testing::stub_session(&dir, &[("hyprctl", FROM_FILE)]);
        system::gtk_child("pages::display::tests::child_trial", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_monitor_change_is_kept_or_goes_back"]
    fn child_trial() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        report(&[LEFT, RIGHT]);
        let window = testing::open_app(&ctx, || build(&ctx));
        let page = window.content().unwrap();
        let loaded = || {
            let groups = testing::find::<adw::PreferencesGroup>(&page);
            groups.iter().any(|group| group.title() == "DP-8 · Right")
        };
        assert!(wait(loaded));
        testing::fits_narrow(&page);
        let (left, right) = (monitor(&page, "DP-9"), monitor(&page, "DP-8"));
        let combo = |title: &str| row::<adw::ComboRow>(&right, title);
        let before = rows(DEFAULT, "100 %", "Off", false);
        assert_eq!(
            (shown(&left), shown(&right)),
            (before.clone(), before.clone())
        );
        assert!(!combo("Scale").is_sensitive() && !combo("Variable refresh rate").is_sensitive());

        let file = || {
            let file = system::hypr_dir().join("generated.lua");
            std::fs::read_to_string(file).unwrap_or_default()
        };
        let lua = |scale: &str, vrr: u32| {
            format!(
                "hyprctl eval hl.monitor({{ output = \"DP-8\", mode = \"1280x720@60.00\", \
                 position = \"0x0\", scale = {scale}, vrr = {vrr} }})"
            )
        };
        let sent =
            |expected: &[&str]| testing::expect_commands(&["hl.monitor", "reload"], expected);
        let choose = || {
            testing::pick(&combo("Mode"), "1280 × 720 · 60\u{a0}Hz");
            testing::pick(&combo("Scale"), "125 %");
            testing::pick(&combo("Variable refresh rate"), "Fullscreen only");
            assert_eq!(
                shown(&right),
                rows("1280 × 720 · 60 Hz", "125 %", "Fullscreen only", true)
            );
        };
        let focused = |title: &str| {
            let (focus, row) = (testing::focus(&page), combo(title));
            focus.is_some_and(|focus| focus == row || focus.is_ancestor(&row))
        };
        let on_trial = || {
            choose();
            testing::enter(&row::<adw::ButtonRow>(&right, "Apply"));
            let dialog = testing::dialog(&page);
            assert_eq!(
                dialog.heading().as_deref(),
                Some("Keep these display settings?")
            );
            let body = "The previous settings come back in 3 seconds.";
            assert_eq!(dialog.body(), body);
            // Enter takes the mode back, also where the buttons are stacked.
            let focus = AdwDialogExt::focus(&dialog).and_downcast::<gtk::Button>();
            assert_eq!(focus.and_then(|b| b.label()).as_deref(), Some("Revert"));
            report(&[LEFT, ("DP-8", "Right", 1280, 720, 60.0, false)]);
            dialog
        };
        // Nothing is saved, and the rows show it at once.
        let went_back = |what: &str| {
            assert!(testing::no_dialog(&page), "{what}");
            assert_eq!(shown(&right), before, "{what}");
            assert_eq!(
                testing::take_toast(&toasts).as_deref(),
                Some("Display settings reverted")
            );
            report(&[LEFT, RIGHT]);
            assert!(ctx.store.get().display.monitors.is_empty());
        };

        ctx.apply_hyprland(); // the rest of the options, once
        sent(&[]);
        for what in ["Revert", "Escape", "no answer", "closed"] {
            let dialog = on_trial();
            sent(&[&lua("1.25", 2)]);
            assert!(
                !file().contains("hl.monitor"),
                "{what}: written before it is kept"
            );
            match what {
                "Revert" => testing::press(&dialog, "Revert"),
                "Escape" => assert!(dialog.close()),
                "closed" => gtk::prelude::GtkWindowExt::close(&window),
                _ => {
                    let body = "The previous settings come back in 1 seconds.";
                    assert!(wait(|| dialog.body() == body));
                    assert!(wait(|| dialog.root().is_none()));
                }
            }
            went_back(what);
            sent(&["hyprctl reload"]);
            assert!(focused("Mode"), "{what}: {:?}", testing::focus(&page));
        }

        // Kept: saved, for the next start too.
        let dialog = on_trial();
        sent(&[&lua("1.25", 2)]);
        testing::press(&dialog, "Keep Changes");
        assert!(testing::no_dialog(&page) && focused("Mode"));
        let kept = |vrr: &str, apply: bool| rows("1280 × 720 · 60 Hz", "125 %", vrr, apply);
        assert_eq!(shown(&right), kept("Fullscreen only", false));
        // Something else chosen before the monitors are read again stays.
        testing::pick(&combo("Variable refresh rate"), "On");
        sent(&[]); // it runs already
        assert!(file().contains("scale = 1.25, vrr = 2 })"));
        let now = || right.description().unwrap_or_default();
        assert!(wait(|| now() == "Now 1280 × 720 at 60.00 Hz, scale 100 %"));
        assert_eq!(shown(&right), kept("On", true));
        assert_eq!(shown(&left), before);
        testing::pick(&combo("Variable refresh rate"), "Fullscreen only");
        assert_eq!(shown(&right), kept("Fullscreen only", false));
        assert_eq!(testing::toast(&toasts), None);

        // Back to the rule in hyprland.lua, without a question.
        testing::pick(&combo("Mode"), DEFAULT);
        assert!(!combo("Scale").is_sensitive());
        report(&[LEFT, RIGHT]);
        testing::enter(&row::<adw::ButtonRow>(&right, "Apply"));
        sent(&["hyprctl reload"]);
        assert!(!file().contains("hl.monitor") && focused("Mode"));
        assert!(ctx.store.get().display.monitors.is_empty());
        let text = "DP-8 uses the monitor rule from hyprland.lua again (Hyprland reloads)";
        assert_eq!(testing::take_toast(&toasts).as_deref(), Some(text));
        assert_eq!(shown(&right), before);

        // Hyprland refuses the rule: that is told, and nothing is kept.
        std::fs::write(system::home_dir().join("refuses"), "").unwrap();
        let dialog = on_trial();
        assert!(wait(|| testing::toast(&toasts).is_some()));
        let text = testing::take_toast(&toasts).unwrap();
        assert!(text.contains("bad rule"), "{text}");
        testing::press(&dialog, "Revert");
        assert!(testing::no_dialog(&page));
        assert_eq!(shown(&right), before);
    }

    /// What the page says without a monitor, and with ones that are hard to
    /// show; the switches below stay in reach.
    #[test]
    fn says_what_is_wrong_with_the_monitors() {
        let dir = system::scratch_dir("display-states");
        testing::stub_session(&dir, &[("hyprctl", FROM_FILE)]);
        system::gtk_child("pages::display::tests::child_states", &dir);
    }

    #[test]
    #[ignore = "run in a child process by says_what_is_wrong_with_the_monitors"]
    fn child_states() {
        let (state, page) = build_state(&testing::ctx());
        let _window = testing::open(&page);
        let says = |text: &str| wait(|| state.loading_row.title() == text);
        let groups = || {
            let groups = testing::find::<adw::PreferencesGroup>(&page);
            let titles = groups.iter().map(|group| group.title().to_string());
            titles.collect::<Vec<_>>()
        };
        // hyprctl fails, as without Hyprland.
        state.load();
        assert!(wait(|| state
            .loading_row
            .title()
            .starts_with("Could not read monitors: ")));
        testing::fits_narrow(&page);
        report(&[]);
        state.load();
        assert!(says("No monitors reported by Hyprland"));
        assert_eq!(groups(), ["Monitors", "Night Light", "Colour"]);
        testing::fits_narrow(&page);
        assert!(row::<adw::SwitchRow>(&page, "Vibrance").is_sensitive());

        // A model has 13 letters at most.
        let names = ["ULTRAGEAR+ 27", "بيت الجبل", "🎧🏠 Zoë", "AT&T <guest>"];
        let named = names.map(|name| ("DP-9", name, 1920, 1080, 270.0, true));
        report(&named);
        state.load();
        assert!(wait(|| groups().len() == 6));
        let titles =
            names.map(|name| glib::markup_escape_text(&format!("DP-9 · {name}")).to_string());
        assert_eq!(groups()[..4], titles);
        testing::fits_narrow(&page);

        // One is unplugged while the focus is on a control below.
        let vibrance = row::<adw::SwitchRow>(&page, "Vibrance");
        vibrance.grab_focus();
        report(&named[..1]);
        for _ in 0..5 {
            state.load();
        }
        assert!(wait(|| groups().len() == 3));
        assert!(vibrance.is_focus() || ui::has_focus_within(&vibrance));
    }

    /// The night light and the vibrance from the keyboard: what is set now,
    /// at the next login, and what is said when it does not work.
    #[test]
    fn colours_change_now_and_at_login() {
        let dir = system::scratch_dir("display-colours");
        let light = "[ -e \"$HOME/broken\" ] && { echo 'no service' >&2; exit 1; }\n\
             case \"$*\" in *get*Temperature*) echo q 4000;; *get*) echo d 0.5;; esac";
        testing::stub_session(
            &dir,
            &[
                ("hyprctl", FROM_FILE),
                ("busctl", light),
                ("hyprshade", "cat \"$HOME/shader\""),
            ],
        );
        // Not in place yet.
        let script = "echo vibrance.sh $1 >> \"$HOME/commands\"\n\
             [ $1 = on ] && echo vibrance > \"$HOME/shader\" || echo > \"$HOME/shader\"";
        testing::stub(&dir, "vibrance.sh", script);
        std::fs::create_dir_all(dir.join(".config/hypr/scripts")).unwrap();
        system::gtk_child("pages::display::tests::child_colours", &dir);
    }

    #[test]
    #[ignore = "run in a child process by colours_change_now_and_at_login"]
    fn child_colours() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        report(&[LEFT]);
        let page = build(&ctx);
        let _window = testing::open(&page);
        let night = row::<adw::SwitchRow>(&page, "Night light");
        let slider = |title: &str| row::<adw::ActionRow>(&page, title);
        let sent = |kelvin: u32, brightness: &str| {
            let set = "busctl --user -- set-property rs.wl-gammarelay / rs.wl.gammarelay";
            let expected = [
                format!("{set} Temperature q {kelvin}"),
                format!("{set} Brightness d {brightness}"),
            ];
            testing::expect_commands(&["set-property"], &expected.each_ref().map(|s| s.as_str()));
        };
        let file = || {
            let file = system::hypr_dir().join("generated.lua");
            std::fs::read_to_string(file).unwrap_or_default()
        };
        let now = || night.subtitle().unwrap_or_default();
        assert!(wait(|| now() == "Now 4000 K at 50 % brightness"));
        assert!(
            !slider("Colour temperature").is_sensitive() && !slider("Brightness").is_sensitive()
        );

        testing::enter(&night);
        sent(4500, "1");
        assert!(night.is_active() && (night.is_focus() || ui::has_focus_within(&night)));
        assert!(wait(|| file().contains("Temperature q 4500")));
        for (title, key, kelvin, brightness) in [
            (
                "Colour temperature",
                gtk::ScrollType::StepBackward,
                4400,
                "1",
            ),
            ("Colour temperature", gtk::ScrollType::Start, 1500, "1"),
            ("Colour temperature", gtk::ScrollType::End, 6500, "1"),
            ("Brightness", gtk::ScrollType::StepBackward, 6500, "0.99"),
            ("Brightness", gtk::ScrollType::Start, 6500, "0.3"),
        ] {
            testing::slide(&slider(title), key);
            sent(kelvin, brightness);
            let shell = format!("Temperature q {kelvin}");
            assert!(wait(|| file().contains(&shell)));
            assert!(file().contains(&format!("Brightness d {brightness}")));
        }
        testing::enter(&night);
        sent(6500, "1");
        assert!(!slider("Brightness").is_sensitive());
        assert!(wait(|| !file().contains("Temperature")));
        assert_eq!(testing::toast(&toasts), None);
        // Without the service the setting is kept for the next login.
        std::fs::write(system::home_dir().join("broken"), "").unwrap();
        testing::enter(&night);
        assert!(wait(|| testing::toast(&toasts).is_some()));
        let text = testing::take_toast(&toasts).unwrap();
        assert!(
            text.starts_with("Night light: ") && text.contains("no service"),
            "{text}"
        );
        let missing = "wl-gammarelay-rs is not running; the setting applies at next login";
        assert!(wait(|| now() == missing));
        assert!(night.is_active() && ctx.store.get().display.night_light.enabled);
        assert!(wait(|| file().contains("Temperature q 6500")));
        testing::fits_narrow(&page);

        let vibrance = row::<adw::SwitchRow>(&page, "Vibrance");
        testing::enter(&vibrance);
        assert!(wait(|| testing::toast(&toasts).is_some()));
        let text = testing::take_toast(&toasts).unwrap();
        assert!(text.starts_with("Vibrance: "), "{text}");
        testing::enter(&vibrance);
        assert!(wait(|| testing::toast(&toasts).is_some()));
        testing::take_toast(&toasts);
        let home = system::home_dir();
        let script = home.join(".config/hypr/scripts/vibrance.sh");
        std::fs::rename(home.join("bin/vibrance.sh"), script).unwrap();
        for on in ["on", "off"] {
            testing::enter(&vibrance);
            testing::expect_commands(&["vibrance.sh"], &[&format!("vibrance.sh {on}")]);
            // Not what it was before the change.
            assert_eq!(vibrance.subtitle().as_deref(), Some(VIBRANCE_SUBTITLE));
            assert_eq!(ctx.store.get().display.vibrance, on == "on");
            assert!(vibrance.is_focus() || ui::has_focus_within(&vibrance));
        }
        assert_eq!(testing::toast(&toasts), None);
    }
}
