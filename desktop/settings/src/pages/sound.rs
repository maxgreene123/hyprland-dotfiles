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
/// A slider the user moved ignores updates from the server for this long,
/// so it does not jump back while dragging.
const HOLD: Duration = Duration::from_millis(800);
/// The device chooser's item for a default that is not in the list.
const NOT_LISTED: &str = "Not in this list";
const NO_SERVER: &str = "This page needs pipewire-pulse. Restart it with \
                         “systemctl --user restart pipewire-pulse”; the page updates when it \
                         answers.";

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
    touched: Cell<Option<Instant>>,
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
            touched: Cell::new(None),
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
                this.touched.set(Some(Instant::now()));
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
                            this.touched.set(None);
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
                let muted = button.is_active();
                // `Latest`: a quick on, off ends off.
                this.latest_mute.run(
                    move || pactl::run(&pactl::mute_args(&target, muted)),
                    failed(&ctx, "Mute", &this.reread),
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

    /// Shows the server's values, unless the user just moved the slider.
    fn set(&self, target: Option<Target>, volume: u32, channels: &[f64], muted: bool) {
        let same_target = *self.target.borrow() == target;
        self.row.set_sensitive(target.is_some());
        self.target.replace(target);
        self.updating.set(true);
        // The class is GTK's, while the pointer holds the slider. A new range
        // would move it away from there.
        let held = same_target
            && (self.scale.has_css_class("dragging")
                || self.touched.get().is_some_and(|at| at.elapsed() < HOLD));
        // At 0 % the ratio is gone from the channels, so the one before stays.
        let same_channels = same_target && self.channels.borrow().len() == channels.len();
        if !(same_channels && (held || volume == 0)) {
            self.channels.replace(channels.to_vec());
        }
        let value = f64::from(volume.min(150));
        let upper = if volume > 100 { 150.0 } else { 100.0 };
        let adjustment = self.scale.adjustment();
        if !held {
            adjustment.set_upper(upper);
            self.scale.set_value(value);
        } else if self.scale.value() != value || adjustment.upper() != upper {
            let reread = self.reread.clone();
            self.settle.schedule(HOLD, move || reread());
        }
        self.mute.set_active(muted);
        self.show_mute(muted);
        self.updating.set(false);
    }
}

/// Output or input: the device chooser and the default device's volume.
struct Section {
    combo: adw::ComboRow,
    volume: Rc<VolumeRow>,
    /// Device names behind `combo`'s items; empty for `NOT_LISTED`.
    names: RefCell<Vec<String>>,
    updating: Cell<bool>,
    latest: Latest,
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
            latest: Latest::new(Duration::from_millis(50)),
            sink,
        });
        let weak = Rc::downgrade(&section);
        let ctx = Rc::downgrade(ctx);
        let reread = reread.clone();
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
            section.latest.run(
                move || pactl::run(&args),
                failed(&ctx, "Could not switch device", &reread),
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
        self.updating.set(true);
        // With one device there is only something to pick if it is not the
        // default.
        self.combo.set_sensitive(names.len() > 1);
        if *self.names.borrow() != names {
            ui::set_combo_items(&self.combo, &labels);
            self.names.replace(names);
        }
        self.combo.set_selected(index.unwrap_or(0) as u32);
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
        self.show_streams(&snapshot.streams);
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
    use super::super::testing::{self, stub, wait};
    use super::*;
    use crate::system;

    /// A default device that is not listed does not pass for the first
    /// one, which can still be picked. The child finds a `pactl` that only
    /// logs its arguments.
    #[test]
    fn an_unlisted_default_leaves_every_device_pickable() {
        let dir = system::scratch_dir("sound");
        std::fs::create_dir_all(dir.join("config")).unwrap();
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
        std::fs::create_dir_all(dir.join("config")).unwrap();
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
        let settle = Instant::now() + Duration::from_millis(100);
        wait(|| Instant::now() > settle); // the first one runs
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
        std::fs::create_dir_all(dir.join("config")).unwrap();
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
        row.touched.set(None); // `HOLD` has passed
        row.set(target(1), 0, &[0.0, 0.0], false);
        assert_eq!(sent(75.0), "set-sink-input-volume 1 65536 32768\n");
        // The balance was reset elsewhere.
        row.touched.set(None);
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
        let settled = Instant::now() + HOLD + Duration::from_millis(100);
        wait(|| Instant::now() > settled);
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
