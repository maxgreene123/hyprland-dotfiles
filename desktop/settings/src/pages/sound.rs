//! Sound: output and input device, their volume and mute, and the volume
//! of every app playing sound, through `pactl` (pipewire-pulse; see
//! `pactl.rs`). While the page is shown a `pactl subscribe` child reports
//! changes, which trigger a debounced re-read; it is stopped when the page
//! is hidden or the window closes.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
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
        "output",
        "input",
        "speakers",
        "headphones",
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

/// A volume slider with a mute button for one sink, source or stream.
struct VolumeRow {
    row: adw::ActionRow,
    scale: gtk::Scale,
    mute: gtk::ToggleButton,
    target: RefCell<Option<Target>>,
    updating: Cell<bool>,
    touched: Cell<Option<Instant>>,
    latest: Latest,
    icons: (&'static str, &'static str),
}

impl VolumeRow {
    fn new(ctx: &Rc<Ctx>, title: &str, icons: (&'static str, &'static str)) -> Rc<Self> {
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
            .width_request(220)
            .valign(gtk::Align::Center)
            .build();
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
            updating: Cell::new(false),
            touched: Cell::new(None),
            latest: Latest::new(Duration::from_millis(50)),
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
                this.latest.run(
                    move || pactl::run(&pactl::volume_args(&target, percent)),
                    ctx.report("Volume"),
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
                ctx.run("Mute", move || {
                    pactl::run(&pactl::mute_args(&target, muted))
                });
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
    fn set(&self, target: Option<Target>, volume: u32, muted: bool) {
        let same_target = *self.target.borrow() == target;
        self.row.set_sensitive(target.is_some());
        self.target.replace(target);
        self.updating.set(true);
        let held = same_target && self.touched.get().is_some_and(|at| at.elapsed() < HOLD);
        if !held {
            let adjustment = self.scale.adjustment();
            adjustment.set_upper(if volume > 100 { 150.0 } else { 100.0 });
            self.scale.set_value(f64::from(volume.min(150)));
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
    sink: bool,
}

impl Section {
    fn new(ctx: &Rc<Ctx>, group: &adw::PreferencesGroup, sink: bool) -> Rc<Self> {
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
        let icons = if sink {
            ("audio-volume-high-symbolic", "audio-volume-muted-symbolic")
        } else {
            (
                "audio-input-microphone-symbolic",
                "microphone-sensitivity-muted-symbolic",
            )
        };
        let volume = VolumeRow::new(ctx, "Volume", icons);
        group.add(&combo);
        group.add(&volume.row);
        let section = Rc::new(Section {
            combo: combo.clone(),
            volume,
            names: RefCell::default(),
            updating: Cell::new(false),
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
            ctx.run("Could not switch device", move || pactl::run(&args));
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
                device.mute,
            ),
            None => self.volume.set(None, 0, false),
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
    debounce: Debounce,
    refreshing: Cell<bool>,
    again: Cell<bool>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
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
    let output = Section::new(ctx, &output_group, true);
    let input = Section::new(ctx, &input_group, false);
    page.add(&output_group);
    page.add(&input_group);
    page.add(&apps);

    let (stack, status) = ui::status_stack(&page, PAGE.icon, "Sound", Some("Loading…"));

    let state = Rc::new(State {
        ctx: ctx.clone(),
        stack: stack.downgrade(),
        status,
        output,
        input,
        apps,
        no_apps,
        app_rows: RefCell::default(),
        subscriber: RefCell::default(),
        debounce: Debounce::default(),
        refreshing: Cell::new(false),
        again: Cell::new(false),
    });
    let weak = Rc::downgrade(&state);
    stack.connect_unmap(move |_| {
        if let Some(state) = weak.upgrade() {
            state.subscriber.replace(None);
        }
    });
    // Watch and re-read whenever the page is shown; the handler owns the
    // state.
    stack.connect_map(move |_| {
        state.subscribe();
        state.refresh();
    });
    stack.upcast()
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
                            &err,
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
        let argv = ["pactl", "subscribe"].map(std::ffi::OsStr::new);
        let child = match gio::Subprocess::newv(
            &argv,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        ) {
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
                let shown = state.stack.upgrade().is_some_and(|stack| stack.is_mapped());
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
                stream.mute,
            );
        }
        self.no_apps.set_visible(streams.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::{store, system};

    /// A default device that is not listed does not pass for the first
    /// one, which can still be picked. The child finds a `pactl` that only
    /// logs its arguments.
    #[test]
    fn an_unlisted_default_leaves_every_device_pickable() {
        let dir = system::scratch_dir("sound");
        let pactl = dir.join("bin/pactl");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(
            &pactl,
            "#!/bin/sh\necho \"$@\" >> \"$XDG_CONFIG_HOME/log\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&pactl, std::fs::Permissions::from_mode(0o755)).unwrap();
        system::gtk_child("pages::sound::tests::child_unlisted_default", &dir);
    }

    #[test]
    #[ignore = "run in a child process by an_unlisted_default_leaves_every_device_pickable"]
    fn child_unlisted_default() {
        assert!(system::is_gtk_child(), "only run as a child");
        adw::init().expect("a display");
        let (store, _) = store::Store::load();
        let applier = crate::hypr::Applier::new(&store.get());
        let ctx = Rc::new(Ctx {
            applier,
            store,
            toasts: glib::WeakRef::new(),
            window: glib::WeakRef::new(),
        });
        let section = Section::new(&ctx, &adw::PreferencesGroup::new(), false);
        let mic = |name: &str| Device {
            name: name.into(),
            description: name.to_uppercase(),
            volume: 50,
            mute: false,
        };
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
        let context = glib::MainContext::default();
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            while context.iteration(false) {}
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            std::fs::read_to_string(log).unwrap(),
            "set-default-source a\n"
        );
    }
}
