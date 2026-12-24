//! Sound: output and input device, their volume and mute, and the volume
//! of every app playing sound, through `pactl` (pipewire-pulse; see
//! `pactl.rs`). While the page is shown a `pactl subscribe` child reports
//! changes, which trigger a debounced re-read; it is stopped when the page
//! is hidden or the window closes.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib};

use super::{Ctx, Page};
use crate::pactl::{self, Device, Snapshot, Stream, Target};
use crate::task::{self, Debounce, Latest};
use crate::ui;

pub const PAGE: Page = Page {
    id: "sound",
    title: "Sound",
    icon: "audio-speakers-symbolic",
    keywords: &[
        "volume",
        "audio",
        "output devices",
        "input devices",
        "speakers",
        "headphones",
        "headset",
        "microphone",
        "mute",
        "apps",
    ],
    build,
};

const REFRESH_DELAY: Duration = Duration::from_millis(150);
/// A control the user changed ignores updates from the server for this long:
/// what it had before the change would take that back for a moment.
const HOLD: Duration = Duration::from_millis(800);
/// The device chooser's item for a default that is not in the list.
const NOT_LISTED: &str = "Not in this list";
const NO_SERVER: &str = "This page needs pipewire-pulse. Restart it with \
                         “systemctl --user restart pipewire-pulse”; the page updates when it \
                         answers.";

/// When the user last changed a control.
#[derive(Default)]
struct Touched(Cell<Option<Instant>>);

impl Touched {
    fn now(&self) {
        self.0.set(Some(Instant::now()));
    }

    fn holds(&self) -> bool {
        self.0.get().is_some_and(|at| at.elapsed() < HOLD)
    }

    /// The change failed: the control shows the server's value again.
    fn failed(&self) {
        self.0.set(None);
    }
}

/// Asks the page to read the server's values again.
type Reread = Rc<dyn Fn()>;

/// Reports an error of a change, which left the control on a value the
/// server does not have, and reads again.
fn failed(ctx: &Rc<Ctx>, what: &'static str, reread: &Reread) -> impl FnOnce(String) + 'static {
    let (report, reread) = (ctx.report(what), reread.clone());
    move |err| {
        report(err);
        reread();
    }
}

/// A volume slider with a mute button for one sink, source or stream.
struct VolumeRow {
    row: adw::ActionRow,
    scale: gtk::Scale,
    mute: gtk::ToggleButton,
    target: RefCell<Option<Target>>,
    /// The volume of each channel, whose ratio a change keeps.
    channels: RefCell<Vec<f64>>,
    updating: Cell<bool>,
    touched: Touched,
    touched_mute: Touched,
    latest: Latest,
    latest_mute: Latest,
    /// Reads again after `HOLD`, if it hid a change made elsewhere or kept
    /// the range.
    settle: Debounce,
    reread: Reread,
    icons: (&'static str, &'static str),
}

impl VolumeRow {
    fn new(
        ctx: &Rc<Ctx>,
        title: &str,
        icons: (&'static str, &'static str),
        reread: &Reread,
    ) -> Rc<Self> {
        let row = adw::ActionRow::builder()
            .title(title)
            .use_markup(false)
            .build();
        let adjustment = gtk::Adjustment::new(0.0, 0.0, 100.0, 1.0, 5.0, 0.0);
        let scale = gtk::Scale::builder()
            .adjustment(&adjustment)
            .digits(0)
            .round_digits(0)
            .draw_value(false)
            .valign(gtk::Align::Center)
            .build();
        scale.add_css_class("row-slider");
        scale.add_css_class("short");
        ui::scroll_with_focus(&scale);
        scale.update_property(&[gtk::accessible::Property::Label(&format!("{title} volume"))]);
        // The scale starts at 0 and reports only changes.
        let label = gtk::Label::builder()
            .label("0 %")
            .width_chars(5)
            .xalign(1.0)
            .valign(gtk::Align::Center)
            .build();
        label.add_css_class("dim-label");
        label.add_css_class("numeric");
        let mute = gtk::ToggleButton::builder()
            .icon_name(icons.0)
            .valign(gtk::Align::Center)
            .tooltip_text("Mute")
            .build();
        mute.add_css_class("flat");
        mute.update_property(&[gtk::accessible::Property::Label(&format!("Mute {title}"))]);
        let suffix = gtk::Box::builder().spacing(6).build();
        suffix.append(&label);
        suffix.append(&scale);
        suffix.append(&mute);
        row.add_suffix(&suffix);

        let this = Rc::new(VolumeRow {
            row,
            scale: scale.clone(),
            mute: mute.clone(),
            target: RefCell::default(),
            channels: RefCell::default(),
            updating: Cell::new(false),
            touched: Touched::default(),
            touched_mute: Touched::default(),
            latest: Latest::new(Duration::from_millis(50)),
            latest_mute: Latest::new(Duration::from_millis(50)),
            settle: Debounce::default(),
            reread: reread.clone(),
            icons,
        });
        {
            let label = label.clone();
            let weak = Rc::downgrade(&this);
            let ctx = Rc::downgrade(ctx);
            scale.connect_value_changed(move |scale| {
                let percent = scale.value().round() as u32;
                label.set_label(&format!("{percent} %"));
                let (Some(this), Some(ctx)) = (weak.upgrade(), ctx.upgrade()) else {
                    return;
                };
                if this.updating.get() {
                    return;
                }
                this.touched.now();
                let Some(target) = this.target.borrow().clone() else {
                    return;
                };
                let channels = this.channels.borrow().clone();
                let report = failed(&ctx, "Volume", &this.reread);
                let weak = Rc::downgrade(&this);
                this.latest.run(
                    move || pactl::run(&pactl::volume_args(&target, percent, &channels)),
                    move |err| {
                        if let Some(this) = weak.upgrade() {
                            this.touched.failed();
                        }
                        report(err);
                    },
                );
            });
        }
        {
            let weak = Rc::downgrade(&this);
            let ctx = Rc::downgrade(ctx);
            mute.connect_toggled(move |button| {
                let Some(this) = weak.upgrade() else { return };
                this.show_mute(button.is_active());
                if this.updating.get() {
                    return;
                }
                let (Some(target), Some(ctx)) = (this.target.borrow().clone(), ctx.upgrade())
                else {
                    return;
                };
                this.touched_mute.now();
                let muted = button.is_active();
                let report = failed(&ctx, "Mute", &this.reread);
                let weak = Rc::downgrade(&this);
                // `Latest`: a quick on, off ends off.
                this.latest_mute.run(
                    move || pactl::run(&pactl::mute_args(&target, muted)),
                    move |err| {
                        if let Some(this) = weak.upgrade() {
                            this.touched_mute.failed();
                        }
                        report(err);
                    },
                );
            });
        }
        this
    }

    fn show_mute(&self, muted: bool) {
        self.mute
            .set_icon_name(if muted { self.icons.1 } else { self.icons.0 });
        self.mute
            .set_tooltip_text(Some(if muted { "Unmute" } else { "Mute" }));
    }

    /// Shows the server's values, but not in a control the user just changed.
    fn set(&self, target: Option<Target>, volume: u32, channels: &[f64], muted: bool) {
        let same_target = *self.target.borrow() == target;
        self.row.set_sensitive(target.is_some());
        self.target.replace(target);
        self.updating.set(true);
        // The class is GTK's, while the pointer holds the slider. A new range
        // would move it away from there.
        let held = same_target && (self.scale.has_css_class("dragging") || self.touched.holds());
        // At 0 % the ratio is gone from the channels, so the one before stays.
        let same_channels = same_target && self.channels.borrow().len() == channels.len();
        if !(same_channels && (held || volume == 0)) {
            self.channels.replace(channels.to_vec());
        }
        let value = f64::from(volume.min(150));
        let upper = if volume > 100 { 150.0 } else { 100.0 };
        let adjustment = self.scale.adjustment();
        let mut hidden = false;
        if !held {
            adjustment.set_upper(upper);
            self.scale.set_value(value);
        } else {
            hidden = self.scale.value() != value || adjustment.upper() != upper;
        }
        if !(same_target && self.touched_mute.holds()) {
            self.mute.set_active(muted);
            self.show_mute(muted);
        } else {
            hidden |= self.mute.is_active() != muted;
        }
        self.updating.set(false);
        if hidden {
            let reread = self.reread.clone();
            self.settle.schedule(HOLD, move || reread());
        }
    }
}

/// Output or input: the device chooser and the default device's volume.
struct Section {
    combo: adw::ComboRow,
    volume: Rc<VolumeRow>,
    /// Device names behind `combo`'s items; empty for `NOT_LISTED`.
    names: RefCell<Vec<String>>,
    updating: Cell<bool>,
    touched: Touched,
    latest: Latest,
    settle: Debounce,
    reread: Reread,
    sink: bool,
}

impl Section {
    fn new(ctx: &Rc<Ctx>, group: &adw::PreferencesGroup, sink: bool, reread: &Reread) -> Rc<Self> {
        let combo = adw::ComboRow::builder()
            .title(if sink {
                "Output device"
            } else {
                "Input device"
            })
            // Shown until `show` lists devices: with none, it changes nothing.
            .model(&gtk::StringList::new(&[Self::no_devices(sink)]))
            .sensitive(false)
            .build();
        ui::show_whole_items(&combo);
        let icons = if sink {
            ("audio-volume-high-symbolic", "audio-volume-muted-symbolic")
        } else {
            (
                "audio-input-microphone-symbolic",
                "microphone-sensitivity-muted-symbolic",
            )
        };
        let volume = VolumeRow::new(ctx, "Volume", icons, reread);
        group.add(&combo);
        group.add(&volume.row);
        let section = Rc::new(Section {
            combo: combo.clone(),
            volume,
            names: RefCell::default(),
            updating: Cell::new(false),
            touched: Touched::default(),
            latest: Latest::new(Duration::from_millis(50)),
            settle: Debounce::default(),
            reread: reread.clone(),
            sink,
        });
        let weak = Rc::downgrade(&section);
        let ctx = Rc::downgrade(ctx);
        combo.connect_selected_notify(move |combo| {
            let (Some(section), Some(ctx)) = (weak.upgrade(), ctx.upgrade()) else {
                return;
            };
            if section.updating.get() {
                return;
            }
            let Some(name) = section
                .names
                .borrow()
                .get(combo.selected() as usize)
                .filter(|name| !name.is_empty())
                .cloned()
            else {
                return;
            };
            let target = section.target(name);
            let Some(args) = pactl::default_args(&target) else {
                return;
            };
            section.touched.now();
            let report = failed(&ctx, "Could not switch device", &section.reread);
            let weak = Rc::downgrade(&section);
            section.latest.run(
                move || pactl::run(&args),
                move |err| {
                    if let Some(section) = weak.upgrade() {
                        section.touched.failed();
                    }
                    report(err);
                },
            );
        });
        section
    }

    fn no_devices(sink: bool) -> &'static str {
        if sink {
            "No output devices"
        } else {
            "No input devices"
        }
    }

    fn target(&self, name: String) -> Target {
        if self.sink {
            Target::Sink(name)
        } else {
            Target::Source(name)
        }
    }

    fn show(&self, devices: &[Device], default: &str) {
        let index = devices.iter().position(|d| d.name == default);
        let mut names: Vec<String> = devices.iter().map(|d| d.name.clone()).collect();
        let mut labels: Vec<&str> = devices.iter().map(|d| d.description.as_str()).collect();
        if devices.is_empty() {
            labels.push(Self::no_devices(self.sink));
        } else if index.is_none() {
            // The default can be a "Monitor of …" source, which is not
            // listed. The combo always shows an item, and the one it shows
            // cannot be picked, so that must not be a device.
            names.insert(0, String::new());
            labels.insert(0, NOT_LISTED);
        }
        let selected = index.unwrap_or(0) as u32;
        let held = self.touched.holds() && *self.names.borrow() == names;
        if held && self.combo.selected() != selected {
            let reread = self.reread.clone();
            self.settle.schedule(HOLD, move || reread());
        }
        self.updating.set(true);
        // With one device there is only something to pick if it is not the
        // default.
        self.combo.set_sensitive(names.len() > 1);
        if *self.names.borrow() != names {
            ui::set_combo_items(&self.combo, &labels);
            self.names.replace(names);
        }
        if !held {
            self.combo.set_selected(selected);
        }
        self.updating.set(false);
        match index.and_then(|i| devices.get(i)) {
            Some(device) => self.volume.set(
                Some(self.target(device.name.clone())),
                device.volume,
                &device.channels,
                device.mute,
            ),
            None => self.volume.set(None, 0, &[], false),
        }
    }
}

/// The running `pactl subscribe`.
struct Subscriber {
    child: gio::Subprocess,
    reader: glib::JoinHandle<()>,
}

impl Drop for Subscriber {
    fn drop(&mut self) {
        self.reader.abort();
        self.child.force_exit();
    }
}

/// `pactl` translates the events, and `pactl::relevant_event` knows them in
/// English only.
fn start_subscribe() -> Result<gio::Subprocess, glib::Error> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    );
    launcher.setenv("LC_ALL", "C", true);
    launcher.spawn(&["pactl", "subscribe"].map(std::ffi::OsStr::new))
}

struct State {
    ctx: Rc<Ctx>,
    /// Weak: the stack's map handler owns this state.
    stack: glib::WeakRef<gtk::Stack>,
    status: adw::StatusPage,
    page: adw::PreferencesPage,
    output: Rc<Section>,
    input: Rc<Section>,
    apps: adw::PreferencesGroup,
    no_apps: adw::ActionRow,
    app_rows: RefCell<BTreeMap<u32, Rc<VolumeRow>>>,
    subscriber: RefCell<Option<Subscriber>>,
    reread: Reread,
    debounce: Debounce,
    refreshing: Cell<bool>,
    again: Cell<bool>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let (state, stack) = build_state(ctx);
    // Watch and re-read whenever the page is shown; the handler owns the
    // state.
    let weak = Rc::downgrade(&state);
    let visit = move || {
        state.subscribe();
        state.refresh();
    };
    ui::on_visit(&stack, visit, move || {
        if let Some(state) = weak.upgrade() {
            state.subscriber.replace(None);
        }
    });
    stack.upcast()
}

fn build_state(ctx: &Rc<Ctx>) -> (Rc<State>, gtk::Stack) {
    let page = adw::PreferencesPage::new();
    let output_group = adw::PreferencesGroup::builder().title("Output").build();
    let input_group = adw::PreferencesGroup::builder().title("Input").build();
    let apps = adw::PreferencesGroup::builder()
        .title("Applications")
        .description("Volume of each app playing sound")
        .build();
    let no_apps = adw::ActionRow::builder()
        .title("No apps are playing sound")
        .build();
    apps.add(&no_apps);
    page.add(&output_group);
    page.add(&input_group);
    page.add(&apps);

    let (stack, status) = ui::status_stack(&page, PAGE.icon, "Sound", Some("Loading…"));

    let state = Rc::new_cyclic(|weak: &Weak<State>| {
        let weak = weak.clone();
        let reread: Reread = Rc::new(move || {
            if let Some(state) = weak.upgrade() {
                state.changed();
            }
        });
        State {
            ctx: ctx.clone(),
            stack: stack.downgrade(),
            status,
            page,
            output: Section::new(ctx, &output_group, true, &reread),
            input: Section::new(ctx, &input_group, false, &reread),
            apps,
            no_apps,
            app_rows: RefCell::default(),
            subscriber: RefCell::default(),
            reread,
            debounce: Debounce::default(),
            refreshing: Cell::new(false),
            again: Cell::new(false),
        }
    });
    (state, stack)
}

impl State {
    fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.again.set(true);
            return;
        }
        let weak = Rc::downgrade(self);
        task::read(pactl::load, move |result| {
            let Some(state) = weak.upgrade() else { return };
            match result {
                Ok(snapshot) => state.show(&snapshot),
                Err(err) => {
                    if let Some(stack) = state.stack.upgrade() {
                        ui::show_status(
                            &stack,
                            &state.status,
                            None,
                            "Sound server unavailable",
                            &format!("{NO_SERVER}\n\n{err}"),
                        );
                    }
                }
            }
            state.refreshing.set(false);
            if state.again.take() {
                state.refresh();
            }
        });
    }

    fn changed(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.debounce.schedule(REFRESH_DELAY, move || {
            if let Some(state) = weak.upgrade() {
                state.refresh();
            }
        });
    }

    /// Starts `pactl subscribe` unless it runs; restarts it if it dies
    /// while the page is shown.
    fn subscribe(self: &Rc<Self>) {
        if self.subscriber.borrow().is_some() {
            return;
        }
        let child = match start_subscribe() {
            Ok(child) => child,
            Err(err) => {
                eprintln!("hyprland-settings: pactl subscribe: {err}");
                return;
            }
        };
        let Some(stdout) = child.stdout_pipe() else {
            child.force_exit();
            return;
        };
        let lines = gio::DataInputStream::new(&stdout);
        let weak = Rc::downgrade(self);
        let reader = glib::spawn_future_local(async move {
            while let Ok(Some(line)) = lines.read_line_utf8_future(glib::Priority::DEFAULT).await {
                let Some(state) = weak.upgrade() else { return };
                if pactl::relevant_event(&line) {
                    state.changed();
                }
            }
            // pactl exited (the sound server restarted?): try again soon.
            glib::timeout_future(Duration::from_secs(2)).await;
            if let Some(state) = weak.upgrade() {
                let shown = state
                    .stack
                    .upgrade()
                    .is_some_and(|stack| ui::on_screen(&stack));
                state.subscriber.replace(None);
                if shown {
                    state.subscribe();
                    state.refresh();
                }
            }
        });
        self.subscriber.replace(Some(Subscriber { child, reader }));
    }

    fn show(self: &Rc<Self>, snapshot: &Snapshot) {
        self.output.show(&snapshot.sinks, &snapshot.default_sink);
        self.input.show(&snapshot.sources, &snapshot.default_source);
        let streams = &snapshot.streams;
        let loses_focus = self.app_rows.borrow().iter().any(|(index, row)| {
            ui::has_focus_within(&row.row) && !streams.iter().any(|s| s.index == *index)
        });
        if loses_focus {
            ui::keep_place_in_list(&self.page, || self.show_streams(streams));
        } else {
            self.show_streams(streams);
        }
        if let Some(stack) = self.stack.upgrade() {
            stack.set_visible_child_name("content");
        }
    }

    fn show_streams(self: &Rc<Self>, streams: &[Stream]) {
        let mut rows = self.app_rows.borrow_mut();
        rows.retain(|index, row| {
            let keep = streams.iter().any(|s| s.index == *index);
            if !keep {
                self.apps.remove(&row.row);
            }
            keep
        });
        for stream in streams {
            let row = rows.entry(stream.index).or_insert_with(|| {
                let row = VolumeRow::new(
                    &self.ctx,
                    &stream.app,
                    ("audio-volume-high-symbolic", "audio-volume-muted-symbolic"),
                    &self.reread,
                );
                let icon =
                    gtk::Image::from_icon_name(stream.icon.as_deref().unwrap_or(ui::APP_ICON));
                icon.set_pixel_size(24);
                row.row.add_prefix(&icon);
                self.apps.add(&row.row);
                row
            });
            row.row.set_title(&stream.app);
            row.row.set_subtitle(&stream.media);
            row.set(
                Some(Target::Stream(stream.index)),
                stream.volume,
                &stream.channels,
                stream.mute,
            );
        }
        self.no_apps.set_visible(streams.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::super::testing::{self, find, stub, wait};
    use super::*;
    use crate::system;

    /// A `pactl` with a server of its own: files in the folder `pulse` with
    /// the devices and streams, and the volume and mute of each. It logs what
    /// it is told to change.
    const PACTL: &str = r#"
cd "$HOME/pulse" || exit 1
list() {
    kind=$1; comma=; printf '['
    while IFS='|' read -r id text more; do
        set -- $(cat "$kind-volume-$id")
        case $1 in *%) left=$((${1%\%} * 65536 / 100)); right=$left;; *) left=$1; right=$2;; esac
        printf '%s{"index":%d,"name":"%s","description":"%s","mute":%s,"channel_map":"left,right",' \
            "$comma" "${id#[a-z]}" "$id" "$text" "$(cat "$kind-mute-$id")"
        printf '"volume":{"left":{"value":%s},"right":{"value":%s}},' "$left" "$right"
        printf '"properties":{"application.name":"%s","media.name":"%s"}}' "$text" "$more"
        comma=,
    done < "${kind}s"
    printf ']'
}
put() { # whole: another pactl may read it now
    cat > "new-$$"; mv "new-$$" "$1"
}
read_state() {
    [ -e down ] && { echo 'Connection refused' >&2; exit 1; }
    "$@" > "answer-$$"
    [ -e slow ] && sleep 0.1
    cat "answer-$$"; rm "answer-$$"
}
case "$*" in
    subscribe) echo subscribe >> log; exec tail -n 0 -f events;;
    '-f json info') read_state printf '{"default_sink_name":"%s","default_source_name":"%s"}' "$(cat sink)" "$(cat source)";;
    '-f json list sinks') read_state list sink;;
    '-f json list sources') read_state list source;;
    '-f json list sink-inputs') read_state list sink-input;;
    set-*)
        echo "$@" >> log
        [ -e refuse ] && { echo 'Access denied' >&2; exit 1; }
        what=${1#set-}; id=$2; shift 2
        case $what in
            default-*) echo "$id" | put "${what#default-}";;
            *-mute) case $1 in 1) echo true;; *) echo false;; esac | put "${what%-mute}-mute-$id";;
            *-volume) echo "$@" | put "${what%-volume}-volume-$id";;
        esac
        echo "Event 'change' on sink #1" >> events;;
esac
"#;

    /// The server of `PACTL`.
    struct Pulse(PathBuf);

    impl Pulse {
        /// Two outputs, two inputs and an app.
        fn start(dir: &Path) {
            stub(dir, "pactl", PACTL);
            let pulse = Self(dir.join("pulse"));
            std::fs::create_dir_all(&pulse.0).unwrap();
            std::fs::write(pulse.0.join("events"), "").unwrap();
            pulse.have("sink", &[("a", "Speakers"), ("b", "Headphones")]);
            pulse.have("source", &[("c", "Webcam"), ("d", "Headset")]);
            pulse.have("sink-input", &[("1", "Player|A song")]);
            pulse.set("sink", "a");
            pulse.set("source", "c");
            for (volume, percent) in [("sink", "b"), ("source", "d")].iter().zip([30, 20]) {
                pulse.set(
                    &format!("{}-volume-{}", volume.0, volume.1),
                    &format!("{percent}%"),
                );
            }
        }

        fn here() -> Self {
            Self(PathBuf::from(std::env::var("HOME").unwrap()).join("pulse"))
        }

        /// The devices or streams of `kind`, with 50 % each.
        fn have(&self, kind: &str, items: &[(&str, &str)]) {
            for (id, _) in items {
                self.set(&format!("{kind}-volume-{id}"), "50%");
                self.set(&format!("{kind}-mute-{id}"), "false");
            }
            let items = items.iter().map(|(id, text)| format!("{id}|{text}\n"));
            self.set(&format!("{kind}s"), &items.collect::<String>());
        }

        fn set(&self, name: &str, value: &str) {
            std::fs::write(self.0.join("new"), value).unwrap();
            std::fs::rename(self.0.join("new"), self.0.join(name)).unwrap();
        }

        /// As another program does: with an event.
        fn change(&self, name: &str, value: &str) {
            self.set(name, value);
            self.event();
        }

        fn event(&self) {
            use std::io::Write;
            let events = std::fs::File::options()
                .append(true)
                .open(self.0.join("events"));
            writeln!(events.unwrap(), "Event 'change' on sink #1").unwrap();
        }

        fn remove(&self, name: &str) {
            std::fs::remove_file(self.0.join(name)).unwrap();
        }

        /// What it was told since the last time, and nothing more.
        #[track_caller]
        fn got(&self, expected: &[&str]) {
            let read = || std::fs::read_to_string(self.0.join("log")).unwrap_or_default();
            wait(|| read().lines().count() >= expected.len());
            testing::settle(Duration::from_millis(if expected.is_empty() {
                400
            } else {
                100
            }));
            assert_eq!(read().lines().collect::<Vec<_>>(), expected);
            let _ = std::fs::remove_file(self.0.join("log"));
        }
    }

    /// The volume row under the title of `group`, or the one of an app.
    fn volume(stack: &gtk::Stack, group: &str) -> adw::ActionRow {
        let mut groups = find::<adw::PreferencesGroup>(stack).into_iter();
        match groups.find(|g| g.title() == group) {
            Some(group) => testing::row(&group, "Volume"),
            None => testing::row(stack, group),
        }
    }

    /// The percent and whether it is muted, as shown.
    fn shown(row: &adw::ActionRow) -> (String, bool) {
        let mut labels = find::<gtk::Label>(row).into_iter();
        let percent = labels.find(|label| label.text().ends_with(" %")).unwrap();
        let scale = find::<gtk::Scale>(row).remove(0);
        assert_eq!(percent.text(), format!("{} %", scale.value()));
        let mute = find::<gtk::ToggleButton>(row).remove(0);
        let tip = if mute.is_active() { "Unmute" } else { "Mute" };
        assert_eq!(mute.tooltip_text().as_deref(), Some(tip));
        (percent.text().into(), mute.is_active())
    }

    /// Apps come and go, with names that are hard to show, devices are pulled
    /// out, and the sound server stops for a while.
    #[test]
    fn every_state_can_be_read() {
        let dir = system::scratch_dir("sound-states");
        Pulse::start(&dir);
        let child = "pages::sound::tests::child_states";
        if let Some(stderr) = system::gtk_child(child, &dir) {
            assert!(!stderr.contains("markup"), "{stderr}");
        }
    }

    #[test]
    #[ignore = "run in a child process by every_state_can_be_read"]
    fn child_states() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let pulse = Pulse::here();
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let shows = |name: &str| wait(|| stack.visible_child_name().as_deref() == Some(name));
        let combo = |title: &str| testing::row::<adw::ComboRow>(&stack, title);
        let apps = || {
            let rows = find::<adw::ActionRow>(&stack).into_iter();
            let rows = rows.filter(|row| row.get_visible() && !row.is::<adw::ComboRow>());
            let titles = rows.map(|row| row.title().to_string());
            titles.filter(|title| title != "Volume").collect::<Vec<_>>()
        };
        assert!(shows("content"));
        assert_eq!(apps(), ["Player"]);
        testing::fits_narrow(&stack);

        // The one with the focus stops playing: the next one has it. One that
        // goes on in a new stream, as for the next song, keeps it.
        let ids: Vec<_> = (2..22).map(|id| id.to_string()).collect();
        let names = testing::NAMES.iter().cycle();
        let mut playing: Vec<_> = ids.iter().map(String::as_str).zip(names.copied()).collect();
        playing.insert(0, ("1", "Player"));
        pulse.have("sink-input", &playing);
        pulse.event();
        assert!(wait(|| apps().len() == 21));
        testing::fits_narrow(&stack);
        let first = testing::row::<adw::ActionRow>(&stack, "Player");
        find::<gtk::Scale>(&first)[0].grab_focus();
        playing.remove(0);
        pulse.have("sink-input", &playing);
        pulse.event();
        assert!(wait(|| apps().len() == 20));
        let next = testing::row::<adw::ActionRow>(&stack, testing::NAMES[0]);
        let focus = testing::focus(&stack).expect("the focus");
        assert!(focus == next || focus.is_ancestor(&next));
        find::<gtk::Scale>(&next)[0].grab_focus();
        playing[0].0 = "30";
        pulse.have("sink-input", &playing[..1]);
        pulse.event();
        assert!(wait(|| apps().len() == 1));
        let next = testing::row::<adw::ActionRow>(&stack, testing::NAMES[0]);
        assert_eq!(
            testing::focus(&stack),
            Some(find::<gtk::Scale>(&next).remove(0).upcast())
        );
        pulse.have("sink-input", &[]);
        pulse.event();
        assert!(wait(|| apps() == ["No apps are playing sound"]));

        // The devices go, one after the other.
        pulse.have("sink", &[("a", testing::NAMES[0])]);
        pulse.have("source", &[]);
        pulse.set("source", "");
        pulse.event();
        assert!(wait(
            || testing::picked(&combo("Input device")) == "No input devices"
        ));
        assert!(!combo("Input device").is_sensitive() && !volume(&stack, "Input").is_sensitive());
        assert_eq!(testing::picked(&combo("Output device")), testing::NAMES[0]);
        assert!(!combo("Output device").is_sensitive() && volume(&stack, "Output").is_sensitive());
        testing::fits_narrow(&stack);

        // The server stops, and comes back.
        pulse.set("down", "");
        pulse.event();
        assert!(shows("status"));
        testing::fits_narrow(&stack);
        pulse.remove("down");
        pulse.event();
        assert!(shows("content"));
        // Leaving ends the watch, and coming back starts one.
        pulse.got(&["subscribe"]);
        stack.unmap();
        pulse.change("sink-volume-a", "77%");
        testing::settle(Duration::from_millis(400));
        assert_eq!(shown(&volume(&stack, "Output")).0, "50 %");
        stack.map();
        assert!(wait(|| shown(&volume(&stack, "Output")).0 == "77 %"));
        pulse.got(&["subscribe"]);

        // Five times fast: the last one is what stays.
        for _ in 0..5 {
            let mute = find::<gtk::ToggleButton>(&volume(&stack, "Output")).remove(0);
            mute.set_active(!mute.is_active());
        }
        pulse.got(&["set-sink-mute a 1"]);
        assert!(shown(&volume(&stack, "Output")).1);
        // Gone in the middle of a change.
        testing::slide(&volume(&stack, "Output"), gtk::ScrollType::StepLeft);
        stack.unmap();
        pulse.got(&["set-sink-volume a 76%"]);
        assert_eq!(testing::toast(&toasts), None);
    }

    /// Every control, as a person uses it with the keyboard: `pactl` gets one
    /// command for it, and the control shows what came out.
    #[test]
    fn controls_do_what_they_say() {
        let dir = system::scratch_dir("sound-controls");
        Pulse::start(&dir);
        system::gtk_child("pages::sound::tests::child_controls", &dir);
    }

    #[test]
    #[ignore = "run in a child process by controls_do_what_they_say"]
    fn child_controls() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let pulse = Pulse::here();
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        assert!(wait(
            || stack.visible_child_name().as_deref() == Some("content")
        ));
        pulse.got(&["subscribe"]);
        let combo = |title: &str| testing::row::<adw::ComboRow>(&stack, title);
        let is = |group: &str, percent: &str, muted: bool| {
            wait(|| shown(&volume(&stack, group)) == (percent.to_owned(), muted))
        };

        for (group, title, kind, items, ids, other) in [
            (
                "Output",
                "Output device",
                "sink",
                ["Speakers", "Headphones"],
                ["a", "b"],
                "30 %",
            ),
            (
                "Input",
                "Input device",
                "source",
                ["Webcam", "Headset"],
                ["c", "d"],
                "20 %",
            ),
        ] {
            assert_eq!(testing::picked(&combo(title)), items[0]);
            combo(title).grab_focus();
            testing::pick(&combo(title), items[1]);
            pulse.got(&[&format!("set-default-{kind} {}", ids[1])]);
            // Now the volume is the one of the other device.
            assert!(is(group, other, false));
            assert_eq!(testing::picked(&combo(title)), items[1]);
            assert!(ui::has_focus_within(&combo(title)));
            // One that the server refuses goes back.
            pulse.set("refuse", "");
            testing::pick(&combo(title), items[0]);
            pulse.got(&[&format!("set-default-{kind} {}", ids[0])]);
            assert!(wait(|| testing::picked(&combo(title)) == items[1]));
            let error = testing::take_toast(&toasts).unwrap();
            assert!(error.starts_with("Could not switch device: "), "{error}");
            pulse.remove("refuse");
        }

        for (group, target, percent) in [
            ("Output", "set-sink-X b", 30),
            ("Input", "set-source-X d", 20),
            ("Player", "set-sink-input-X 1", 50),
        ] {
            let command =
                |what: &str, value: String| format!("{} {value}", target.replace('X', what));
            let row = || volume(&stack, group);
            for (key, change) in [
                (gtk::ScrollType::StepRight, 1),
                (gtk::ScrollType::PageRight, 6),
                (gtk::ScrollType::StepLeft, 5),
            ] {
                let percent = percent + change;
                testing::slide(&row(), key);
                pulse.got(&[&command("volume", format!("{percent}%"))]);
                assert!(is(group, &format!("{percent} %"), false));
                assert!(ui::has_focus_within(&row()));
            }
            // A burst of steps ends in one command.
            (0..5).for_each(|_| testing::slide(&row(), gtk::ScrollType::StepLeft));
            pulse.got(&[&command("volume", format!("{percent}%"))]);
            for muted in [true, false] {
                testing::enter(&find::<gtk::ToggleButton>(&row())[0]);
                pulse.got(&[&command("mute", u8::from(muted).to_string())]);
                assert!(is(group, &format!("{percent} %"), muted));
            }
            assert_eq!(testing::wheel(&row()), [gtk::PropagationPhase::None]);
        }
        assert_eq!(testing::toast(&toasts), None);
    }

    /// Another program changes the volume while the pointer holds the slider,
    /// or right after a key: the slider stays with the user, and shows what
    /// the server has once they let go.
    #[test]
    fn a_slider_in_use_does_not_jump() {
        let dir = system::scratch_dir("sound-drag");
        Pulse::start(&dir);
        system::gtk_child("pages::sound::tests::child_drag", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_slider_in_use_does_not_jump"]
    fn child_drag() {
        let ctx = testing::ctx();
        let pulse = Pulse::here();
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        assert!(wait(
            || stack.visible_child_name().as_deref() == Some("content")
        ));
        pulse.got(&["subscribe"]);
        let row = volume(&stack, "Output");
        let scale = find::<gtk::Scale>(&row).remove(0);
        let is = |percent: &str| wait(|| shown(&row).0 == percent);
        // GTK's own signal for the pointer and the wheel.
        let drag = |percent: f64| {
            let jump = gtk::ScrollType::Jump;
            scale.emit_by_name::<bool>("change-value", &[&jump, &percent]);
        };

        scale.add_css_class("dragging"); // as GTK does until the button is up
        drag(60.0);
        pulse.got(&["set-sink-volume a 60%"]);
        pulse.change("sink-volume-a", "10%");
        testing::settle(HOLD + Duration::from_millis(500));
        assert_eq!(shown(&row).0, "60 %");
        drag(61.0);
        pulse.got(&["set-sink-volume a 61%"]);
        pulse.change("sink-volume-a", "120%");
        testing::settle(HOLD + Duration::from_millis(500));
        assert_eq!((scale.value(), scale.adjustment().upper()), (61.0, 100.0));
        scale.remove_css_class("dragging");
        assert!(is("120 %"));
        assert_eq!(scale.adjustment().upper(), 150.0);
        pulse.got(&[]);

        // A key, then the other program, and a key again.
        testing::slide(&row, gtk::ScrollType::StepLeft);
        pulse.got(&["set-sink-volume a 119%"]);
        pulse.change("sink-volume-a", "40%");
        testing::settle(Duration::from_millis(300));
        assert_eq!(shown(&row).0, "119 %");
        testing::slide(&row, gtk::ScrollType::StepLeft);
        pulse.got(&["set-sink-volume a 118%"]);
        pulse.change("sink-volume-a", "40%");
        assert!(is("40 %"));
        testing::slide(&row, gtk::ScrollType::StepRight);
        pulse.got(&["set-sink-volume a 41%"]);
        // Its mute shows at once.
        pulse.change("sink-mute-a", "true");
        assert!(wait(|| shown(&row).1));
        // The default goes to the other device during a drag: the slider is
        // for that one now.
        scale.add_css_class("dragging");
        drag(70.0);
        pulse.got(&["set-sink-volume a 70%"]);
        pulse.change("sink", "b");
        assert!(is("30 %"));
        scale.remove_css_class("dragging");
        pulse.got(&[]);
    }

    /// A read that began before the change does not take it back for a
    /// moment.
    #[test]
    fn a_slow_read_does_not_take_a_change_back() {
        let dir = system::scratch_dir("sound-slow");
        Pulse::start(&dir);
        system::gtk_child("pages::sound::tests::child_slow", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_slow_read_does_not_take_a_change_back"]
    fn child_slow() {
        let ctx = testing::ctx();
        let pulse = Pulse::here();
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        assert!(wait(
            || stack.visible_child_name().as_deref() == Some("content")
        ));
        pulse.set("slow", "");
        let combo = testing::row::<adw::ComboRow>(&stack, "Output device");
        let row = volume(&stack, "Output");
        let app = volume(&stack, "Player");
        let mute = |row: &adw::ActionRow| find::<gtk::ToggleButton>(row).remove(0);
        pulse.event();
        testing::settle(REFRESH_DELAY + Duration::from_millis(100)); // it reads
        mute(&row).set_active(true);
        mute(&app).set_active(true);
        testing::pick(&combo, "Headphones");
        let end = Instant::now() + Duration::from_secs(3);
        assert!(wait(|| {
            assert!(mute(&app).is_active(), "the app is loud for a moment");
            assert_eq!(testing::picked(&combo), "Headphones");
            Instant::now() > end
        }));
        assert_eq!(shown(&row), ("30 %".into(), false));
    }

    /// A default device that is not listed does not pass for the first
    /// one, which can still be picked. The child finds a `pactl` that only
    /// logs its arguments.
    #[test]
    fn an_unlisted_default_leaves_every_device_pickable() {
        let dir = system::scratch_dir("sound");
        stub(&dir, "pactl", "echo \"$@\" >> \"$XDG_CONFIG_HOME/log\"");
        system::gtk_child("pages::sound::tests::child_unlisted_default", &dir);
    }

    #[test]
    #[ignore = "run in a child process by an_unlisted_default_leaves_every_device_pickable"]
    fn child_unlisted_default() {
        let ctx = testing::ctx();
        let reread: Reread = Rc::new(|| {});
        let section = Section::new(&ctx, &adw::PreferencesGroup::new(), false, &reread);
        let shown = || {
            let item = section.combo.selected_item();
            let label = item.and_downcast::<gtk::StringObject>().unwrap().string();
            (label.to_string(), section.combo.is_sensitive())
        };
        let monitor = "alsa_output.x.monitor";

        section.show(&[], monitor);
        assert_eq!(shown(), ("No input devices".into(), false));
        section.show(&[mic("a"), mic("b")], "b");
        assert_eq!(shown(), ("B".into(), true));
        section.show(&[mic("a")], "a");
        assert_eq!(shown(), ("A".into(), false));
        assert!(section.volume.row.is_sensitive());
        section.show(&[mic("a")], monitor);
        assert_eq!(shown(), (NOT_LISTED.into(), true));
        assert!(!section.volume.row.is_sensitive());

        // Picking the device sets it, going back to the placeholder nothing.
        section.combo.set_selected(1);
        section.combo.set_selected(0);
        let log = std::env::var("XDG_CONFIG_HOME").unwrap() + "/log";
        let written = || std::fs::read_to_string(&log).unwrap_or_default();
        assert!(wait(|| !written().is_empty()));
        assert_eq!(written(), "set-default-source a\n");
    }

    fn mic(name: &str) -> Device {
        Device {
            name: name.into(),
            description: name.to_uppercase(),
            volume: 50,
            channels: vec![32768.0; 2],
            mute: false,
        }
    }

    /// After a change that failed, the page reads again and shows what the
    /// server has, and the last of several quick changes is sent last. The
    /// child's `pactl` is slow to mute and refuses everything.
    #[test]
    fn a_failed_change_is_read_again() {
        let dir = system::scratch_dir("sound-failed");
        stub(
            &dir,
            "pactl",
            "case \"$*\" in *mute*1) sleep 0.3;; esac\necho \"$@\" >> \"$XDG_CONFIG_HOME/log\"\nexit 1",
        );
        system::gtk_child("pages::sound::tests::child_failed_change", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_failed_change_is_read_again"]
    fn child_failed_change() {
        let ctx = testing::ctx();
        let reads = Rc::new(Cell::new(0));
        let count = reads.clone();
        let reread: Reread = Rc::new(move || count.set(count.get() + 1));
        let section = Section::new(&ctx, &adw::PreferencesGroup::new(), false, &reread);
        let server = [mic("a"), mic("b")];
        section.show(&server, "a");
        let wheel = testing::wheel(&section.volume.row);
        assert_eq!(wheel, [gtk::PropagationPhase::None], "scrolls the page");

        // What the page does with the answer of a read that `failed` asked for.
        let read_again = |reads_before: i32| {
            assert!(wait(|| reads.get() > reads_before));
            section.show(&server, "a");
        };
        section.volume.scale.set_value(10.0);
        section.show(&server, "a");
        assert_eq!(section.volume.scale.value(), 10.0, "held while dragging");
        read_again(0);
        assert_eq!(section.volume.scale.value(), 50.0);
        section.combo.set_selected(1);
        read_again(1);
        assert_eq!(section.combo.selected(), 0);

        section.volume.mute.set_active(true);
        let log = std::env::var("XDG_CONFIG_HOME").unwrap() + "/log";
        testing::settle(Duration::from_millis(100)); // the first one runs
        section.volume.mute.set_active(false);
        assert!(wait(|| reads.get() == 4));
        assert_eq!(
            std::fs::read_to_string(log).unwrap(),
            "set-source-volume a 10%\nset-default-source b\n\
             set-source-mute a 1\nset-source-mute a 0\n"
        );
    }

    /// The child's `pactl` speaks another language unless told not to.
    #[test]
    fn events_are_read_in_english() {
        let dir = system::scratch_dir("sound-events");
        let script = "[ \"$LC_ALL\" = C ] && echo \"Event 'new' on sink #1\" \
                      || echo 'Ereignis »neu« auf Ziel #1'";
        stub(&dir, "pactl", script);
        system::gtk_child("pages::sound::tests::child_events", &dir);
    }

    #[test]
    #[ignore = "run in a child process by events_are_read_in_english"]
    fn child_events() {
        assert!(system::is_gtk_child(), "only run as a child");
        let (out, _) = start_subscribe()
            .unwrap()
            .communicate_utf8(None, gio::Cancellable::NONE)
            .unwrap();
        let out = out.unwrap();
        assert!(pactl::relevant_event(&out), "{out}");
    }

    /// The slider keeps the ratio of the channels, also after 0 %, where
    /// the server has none any more. The child's `pactl` logs its arguments.
    #[test]
    fn the_slider_keeps_the_balance() {
        let dir = system::scratch_dir("sound-balance");
        stub(&dir, "pactl", "echo \"$@\" >> \"$XDG_CONFIG_HOME/log\"");
        system::gtk_child("pages::sound::tests::child_balance", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_slider_keeps_the_balance"]
    fn child_balance() {
        let ctx = testing::ctx();
        let reread: Reread = Rc::new(|| {});
        let row = VolumeRow::new(&ctx, "Volume", ("a", "b"), &reread);
        let log = std::env::var("XDG_CONFIG_HOME").unwrap() + "/log";
        let sent = |percent: f64| {
            let _ = std::fs::remove_file(&log);
            row.scale.set_value(percent);
            let read = || std::fs::read_to_string(&log).unwrap_or_default();
            assert!(wait(|| !read().is_empty()));
            read()
        };
        let target = |id| Some(Target::Stream(id));

        row.set(target(1), 75, &[65536.0, 32768.0], false);
        assert_eq!(sent(60.0), "set-sink-input-volume 1 52429 26214\n");
        assert_eq!(sent(0.0), "set-sink-input-volume 1 0 0\n");
        row.touched.failed(); // `HOLD` has passed
        row.set(target(1), 0, &[0.0, 0.0], false);
        assert_eq!(sent(75.0), "set-sink-input-volume 1 65536 32768\n");
        // The balance was reset elsewhere.
        row.touched.failed();
        row.set(target(1), 75, &[49152.0, 49152.0], false);
        assert_eq!(sent(50.0), "set-sink-input-volume 1 50%\n");
        // Another stream has its own, though the slider was just moved.
        row.set(target(2), 0, &[0.0, 0.0], false);
        assert_eq!(sent(50.0), "set-sink-input-volume 2 50%\n");
    }

    /// Turned down from above 100 %, the slider ends at 100 % again, also if
    /// the server says nothing more; not while the pointer still holds it.
    #[test]
    fn the_range_follows_the_volume_down() {
        let dir = system::scratch_dir("sound-range");
        stub(&dir, "pactl", "");
        system::gtk_child("pages::sound::tests::child_range", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_range_follows_the_volume_down"]
    fn child_range() {
        let ctx = testing::ctx();
        let reads = Rc::new(Cell::new(0));
        let count = reads.clone();
        let reread: Reread = Rc::new(move || count.set(count.get() + 1));
        let row = VolumeRow::new(&ctx, "Volume", ("a", "b"), &reread);
        let server = |percent| row.set(Some(Target::Stream(1)), percent, &[], false);
        let range = || row.scale.adjustment().upper();

        server(130);
        assert_eq!(range(), 150.0);
        row.scale.add_css_class("dragging"); // as GTK does for the pointer
        row.scale.set_value(90.0);
        server(90);
        assert!(wait(|| reads.get() == 1));
        server(90);
        assert_eq!(range(), 150.0, "moves away from the pointer");
        row.scale.remove_css_class("dragging");
        assert!(wait(|| reads.get() == 2));
        server(90);
        assert_eq!((range(), row.scale.value()), (100.0, 90.0));
        // Nothing is left to wait for.
        testing::settle(HOLD + Duration::from_millis(100));
        assert_eq!(reads.get(), 2);
    }

    /// Without a sound server the page says what to do, and why.
    #[test]
    fn a_missing_sound_server_is_explained() {
        let dir = system::scratch_dir("sound-server");
        stub(&dir, "pactl", "echo 'Connection refused' >&2; exit 1");
        system::gtk_child("pages::sound::tests::child_no_server", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_missing_sound_server_is_explained"]
    fn child_no_server() {
        let (state, stack) = build_state(&testing::ctx()); // never shown
        state.refresh();
        assert!(wait(|| !state.refreshing.get()));
        assert_eq!(stack.visible_child_name().as_deref(), Some("status"));
        let text = state.status.description().unwrap();
        for part in ["systemctl --user restart", "Connection refused"] {
            assert!(text.contains(part), "{text}");
        }
    }
}
