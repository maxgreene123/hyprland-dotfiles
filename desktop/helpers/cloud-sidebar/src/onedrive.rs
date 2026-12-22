//! The OneDrive entry: onedrive.service's state from systemd and the
//! client's status file and config, with a pause/resume item and a link to
//! the website.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use gio::prelude::*;

use crate::cloudproviders::{AccountExporter, ProviderExporter};
use crate::status::{self, STOPPED};
use crate::{DEBOUNCE, TIMEOUT_MS, bind};

const UNIT: &str = "onedrive.service";
const WEBSITE: &str = "https://www.microsoft365.com/onedrive";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const ALREADY_SUBSCRIBED: &str = "org.freedesktop.systemd1.AlreadySubscribed";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub struct OneDrive {
    this: Weak<Self>,
    bus: gio::DBusConnection,
    config: PathBuf,
    account: AccountExporter,
    menu: gio::Menu,
    /// The unit's path and changes. None until systemd has loaded it.
    watched: RefCell<Option<(String, gio::SignalSubscription)>>,
    unit: RefCell<String>,
    label: Cell<Option<&'static str>>,
    pending: Cell<bool>,
    _monitors: [Option<gio::FileMonitor>; 2],
}

impl OneDrive {
    pub fn new(
        bus: &gio::DBusConnection,
        provider: &ProviderExporter,
        config: PathBuf,
    ) -> Rc<Self> {
        let onedrive = Rc::new_cyclic(|this: &Weak<Self>| {
            let menu = gio::Menu::new();
            let actions = gio::SimpleActionGroup::new();
            let add = |name, handler: fn(&Self)| {
                let action = gio::SimpleAction::new(name, None);
                let activate = bind(this, handler);
                action.connect_activate(move |_, _| activate());
                actions.add_action(&action);
            };
            add("toggle", Self::toggle);
            add("website", Self::website);
            let account = AccountExporter::new(provider, "OneDrive");
            account.set_name("OneDrive");
            account.set_icon(&gio::ThemedIcon::from_names(&[
                "onedrive-cloud",
                "ms-onedrive",
                "folder-remote",
            ]));
            account.set_menu_model(&menu);
            account.set_action_group(&actions);

            // Not the folder: a syncing client keeps writing its database there.
            let monitors = [status::STATUS_FILE, status::CONFIG_FILE].map(|name| {
                let file = config.join(name);
                let monitor = gio::File::for_path(&file)
                    .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
                    .inspect_err(|err| {
                        eprintln!("Cannot watch {}: {}", file.display(), err.message())
                    })
                    .ok()?;
                let schedule = bind(this, Self::schedule);
                monitor.connect_changed(move |_, _, _, _| schedule());
                Some(monitor)
            });
            // A fallback in case a file event or unit signal is missed.
            let refresh = bind(this, Self::refresh);
            glib::timeout_add_seconds_local(60, move || {
                refresh();
                glib::ControlFlow::Continue
            });

            Self {
                this: this.clone(),
                bus: bus.clone(),
                config,
                account,
                menu,
                watched: RefCell::default(),
                unit: RefCell::default(),
                label: Cell::default(),
                pending: Cell::default(),
                _monitors: monitors,
            }
        });
        // GDBus's 25 s, since there is nothing to serve yet.
        if let Err(err) = onedrive.watch_unit(-1) {
            eprintln!("Cannot watch {UNIT} yet: {}", err.message());
        }
        onedrive.refresh();
        onedrive
    }

    fn watch_unit(&self, timeout_ms: i32) -> Result<(), glib::Error> {
        let path = load_unit(&self.bus, timeout_ms)?;
        let schedule = bind(&self.this, Self::schedule);
        let changes = self.bus.subscribe_to_signal(
            Some(SYSTEMD),
            Some(PROPERTIES),
            Some("PropertiesChanged"),
            Some(&path),
            None,
            gio::DBusSignalFlags::NONE,
            move |_| schedule(),
        );
        self.watched.replace(Some((path, changes)));
        Ok(())
    }

    /// The unit's ActiveState, "" when it is unknown, or the last one while
    /// systemd is too busy to answer.
    fn unit_state(&self) -> String {
        if self.watched.borrow().is_none() {
            // Tried again with each refresh. Said once, at the start.
            let _ = self.watch_unit(TIMEOUT_MS);
        }
        let watched = self.watched.borrow();
        let Some((path, _)) = watched.as_ref() else {
            return String::new();
        };
        let args = (format!("{SYSTEMD}.Unit"), "ActiveState").to_variant();
        let reply = systemd(
            &self.bus,
            path,
            PROPERTIES,
            "Get",
            Some(&args),
            Some("(v)"),
            TIMEOUT_MS,
        );
        match reply {
            Err(err) if err.matches(gio::IOErrorEnum::TimedOut) => self.unit.borrow().clone(),
            reply => reply
                .ok()
                .and_then(|reply| reply.child_value(0).as_variant())
                .and_then(|state| state.str().map(str::to_owned))
                .unwrap_or_default(),
        }
    }

    /// File writes and unit changes come in bursts; refresh once after them.
    fn schedule(&self) {
        if !self.pending.replace(true) {
            glib::timeout_add_local_once(DEBOUNCE, bind(&self.this, Self::refresh));
        }
    }

    fn refresh(&self) {
        self.pending.set(false);
        let unit = self.unit_state();
        let now = glib::DateTime::now_local().expect("the clock is in GDateTime's range");
        let (status, details) = status::describe(&unit, &status::read_status(&self.config), &now);
        self.account.set_path(&status::sync_dir(&self.config));
        self.account.set_status(status as i32);
        self.account.set_status_details(&details);
        let label = if STOPPED.contains(&unit.as_str()) {
            "Resume sync"
        } else {
            "Pause sync"
        };
        self.unit.replace(unit);
        if self.label.replace(Some(label)) != Some(label) {
            self.menu.remove_all();
            self.menu.append(Some(label), Some("cloudprovider.toggle"));
            self.menu
                .append(Some("Open in browser"), Some("cloudprovider.website"));
        }
    }

    /// Stopping during the unit's start delay marks it failed; a pause is
    /// not a failure.
    fn toggle(&self) {
        if STOPPED.contains(&self.unit.borrow().as_str()) {
            spawn(&["systemctl", "--user", "start", "--no-block", UNIT]);
        } else {
            let pause =
                format!("systemctl --user stop {UNIT}; systemctl --user reset-failed {UNIT}");
            spawn(&["sh", "-c", &pause]);
        }
    }

    /// Through uwsm so the browser does not live in this service's cgroup.
    fn website(&self) {
        spawn(&["uwsm", "app", "--", "xdg-open", WEBSITE]);
    }
}

/// Subscribes to systemd, which only sends unit signals while a client is
/// subscribed, and returns the unit's object path.
fn load_unit(bus: &gio::DBusConnection, timeout_ms: i32) -> Result<String, glib::Error> {
    let subscribed = systemd(
        bus,
        SYSTEMD_PATH,
        MANAGER,
        "Subscribe",
        None,
        None,
        timeout_ms,
    );
    if let Err(err) = subscribed
        // By an earlier try, which failed after this.
        && gio::DBusError::remote_error(&err).as_deref() != Some(ALREADY_SUBSCRIBED)
    {
        return Err(err);
    }
    let args = (UNIT,).to_variant();
    let reply = systemd(
        bus,
        SYSTEMD_PATH,
        MANAGER,
        "LoadUnit",
        Some(&args),
        Some("(o)"),
        timeout_ms,
    )?;
    Ok(reply.child_value(0).str().unwrap_or_default().to_owned())
}

/// A blocking call to the systemd user manager.
fn systemd(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<&glib::Variant>,
    reply: Option<&str>,
    timeout_ms: i32,
) -> Result<glib::Variant, glib::Error> {
    let reply = reply.map(|r| glib::VariantTy::new(r).expect("valid reply type"));
    bus.call_sync(
        Some(SYSTEMD),
        path,
        interface,
        method,
        args,
        reply,
        gio::DBusCallFlags::NONE,
        timeout_ms,
        gio::Cancellable::NONE,
    )
}

/// Starts a command without waiting: GSubprocess reaps it on exit.
fn spawn(argv: &[&str]) {
    let argv: Vec<&OsStr> = argv.iter().map(OsStr::new).collect();
    if let Err(err) = gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
        eprintln!("{}", err.message());
    }
}
