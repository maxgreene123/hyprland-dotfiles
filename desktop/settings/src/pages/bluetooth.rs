//! Bluetooth through BlueZ on the system bus (`org.bluez`): adapter power
//! and visibility, scanning, and pairing, connecting, trusting and
//! forgetting devices, with battery levels.
//!
//! BlueZ signals trigger a debounced refresh while the page is shown; the
//! list is rebuilt only when something it shows changed (RSSI updates during
//! a scan do not count). Calls never auto-start bluetoothd.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use super::{Ctx, Page};
use crate::dbus::{self, Objects};
use crate::hypridle::duration_text;
use crate::places::{self, Groups, Name, Placed, Places};
use crate::task::{self, Debounce};
use crate::{system, ui};

pub const PAGE: Page = Page {
    id: "bluetooth",
    title: "Bluetooth",
    icon: "bluetooth-symbolic",
    keywords: &[
        "devices",
        "pairing",
        "headphones",
        "headset",
        "earbuds",
        "controller",
        "gamepad",
        "visible",
        "bluez",
        "battery",
    ],
    build,
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";

const REFRESH_DELAY: Duration = Duration::from_millis(350);
const ACTION_TIMEOUT_MS: i32 = 15_000;
/// Pairing and connecting wait for the device (and a PIN, if any).
const LONG_TIMEOUT_MS: i32 = 60_000;

#[derive(Debug, Clone, PartialEq)]
struct Adapter {
    path: String,
    alias: String,
    address: String,
    powered: bool,
    /// `on`, `off`, `off-enabling`, `on-disabling`, `off-blocked`.
    power_state: String,
    discoverable: bool,
    /// BlueZ ends `discoverable` after so many seconds; 0 is never.
    discoverable_timeout: u32,
    discovering: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Device {
    path: String,
    name: String,
    /// The device sent a name (otherwise `name` is derived from the address).
    named: bool,
    address: String,
    icon: Option<String>,
    paired: bool,
    connected: bool,
    trusted: bool,
    battery: Option<u8>,
}

/// The default adapter and its devices; `None` when there is no adapter.
type Loaded = Result<Option<(Adapter, Vec<Device>)>, glib::Error>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Power(bool),
    Discoverable(bool),
    Pair,
    CancelPair,
    Connect,
    Disconnect,
    Trust(bool),
    Forget,
}

impl Op {
    fn kind(self) -> &'static str {
        match self {
            Op::Power(_) => "power",
            Op::Discoverable(_) => "discoverable",
            Op::Pair => "pair",
            Op::CancelPair => "cancel",
            Op::Connect => "connect",
            Op::Disconnect => "disconnect",
            Op::Trust(_) => "trust",
            Op::Forget => "forget",
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Op::Power(true) => "turn Bluetooth on",
            Op::Power(false) => "turn Bluetooth off",
            Op::Discoverable(true) => "make this computer visible",
            Op::Discoverable(false) => "hide this computer",
            Op::Pair => "pair",
            Op::CancelPair => "cancel pairing",
            Op::Connect => "connect",
            Op::Disconnect => "disconnect",
            Op::Trust(_) => "change trust",
            Op::Forget => "forget the device",
        }
    }

    fn busy_key(self, path: &str) -> String {
        format!("{}:{path}", self.kind())
    }

    /// Started from a switch, which already shows the new value.
    fn is_switch(self) -> bool {
        matches!(self, Op::Power(_) | Op::Discoverable(_) | Op::Trust(_))
    }
}

/// What to do about an error of Pair or Connect for which BlueZ sends only a
/// code, such as `br-connection-page-timeout`.
fn advice(err: &glib::Error) -> Option<&'static str> {
    let text = dbus::message(err);
    let has = |codes: &[&str]| codes.iter().any(|code| text.contains(code));
    if has(&[
        "page-timeout",
        "connection-timeout",
        "connection-abort-by-local",
        "Page Timeout",
    ]) {
        return Some("it does not answer. Check that it is on and nearby");
    }
    if has(&["key-missing"]) {
        return Some("it no longer knows this computer. Forget it here, then pair it again");
    }
    if has(&[
        "Authentication Failed",
        "Authentication Rejected",
        "Authentication Timeout",
    ]) {
        return Some("it did not accept the pairing. Put it in pairing mode and try again");
    }
    None
}

/// Where the lists of devices are among the page's groups.
const PAIRED: usize = 1;
const NEARBY: usize = 2;

/// What the view shows; rendering is skipped when it is unchanged.
#[derive(Debug, Clone, PartialEq)]
enum Snapshot {
    Missing,
    Failed(String),
    NoAdapter,
    Ready {
        adapter: Adapter,
        /// None while the adapter is off.
        devices: Vec<Placed<Device>>,
        busy: Vec<String>,
        own_discovery: bool,
        manager: bool,
    },
}

struct State {
    ctx: Rc<Ctx>,
    /// Weak: the stack's map handler owns this state.
    stack: glib::WeakRef<gtk::Stack>,
    status: adw::StatusPage,
    page: adw::PreferencesPage,
    groups: Rc<Groups>,
    places: Places<Device>,
    conn: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    objects: RefCell<Objects>,
    /// Last load: adapter and devices, or the error.
    data: RefCell<Loaded>,
    shown: RefCell<Option<Snapshot>>,
    /// The device menu opened last; nothing is redrawn while it is open.
    menu: glib::WeakRef<gtk::Popover>,
    busy: RefCell<HashSet<String>>,
    /// Discovery this page started (BlueZ counts discovery per client).
    own_discovery: Cell<bool>,
    /// Starting or stopping it is running.
    switching_discovery: Cell<bool>,
    /// blueman-manager is installed.
    manager: Cell<bool>,
    debounce: Debounce,
    refreshing: Cell<bool>,
    again: Cell<bool>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let (state, stack) = build_state(ctx);
    // Leaving the page (or closing the window) ends our scan.
    let weak = Rc::downgrade(&state);
    ui::on_visit(
        &stack,
        move || {
            state.places.clear();
            state.refresh();
        },
        move || {
            if let Some(state) = weak.upgrade() {
                state.stop_discovery();
            }
        },
    );
    stack.upcast()
}

fn build_state(ctx: &Rc<Ctx>) -> (Rc<State>, gtk::Stack) {
    let page = adw::PreferencesPage::new();
    let (stack, status) = ui::status_stack(&page, PAGE.icon, "Bluetooth", Some("Loading…"));

    let state = Rc::new(State {
        ctx: ctx.clone(),
        stack: stack.downgrade(),
        status,
        groups: Rc::new(Groups::new(&page)),
        places: Places::default(),
        page,
        conn: RefCell::default(),
        subscriptions: RefCell::default(),
        objects: RefCell::default(),
        data: RefCell::new(Ok(None)),
        shown: RefCell::default(),
        menu: glib::WeakRef::new(),
        busy: RefCell::default(),
        own_discovery: Cell::new(false),
        switching_discovery: Cell::new(false),
        manager: Cell::new(false),
        debounce: Debounce::default(),
        refreshing: Cell::new(false),
        again: Cell::new(false),
    });
    {
        let weak = Rc::downgrade(&state);
        task::read(
            || Ok(system::which("blueman-manager").is_some()),
            move |found| {
                if let Some(state) = weak.upgrade() {
                    state.manager.set(found.unwrap_or(false));
                    // Only a drawn adapter shows it. Before the first load
                    // `data` would draw as "No Bluetooth adapter".
                    if matches!(&*state.data.borrow(), Ok(Some(_))) {
                        state.render();
                    }
                }
            },
        );
    }
    (state, stack)
}

/// The BlueZ calls for `op` on `path` (the device, or the adapter for
/// Power and Discoverable); `adapter` is the adapter's path.
async fn run_op(
    conn: &gio::DBusConnection,
    op: Op,
    path: &str,
    adapter: &str,
) -> Result<(), glib::Error> {
    let call = |method: &'static str, timeout: i32| {
        dbus::invoke(conn, BLUEZ, path, DEVICE, method, None, timeout)
    };
    let set = |interface: &'static str, name: &'static str, on: bool| {
        let value = on.to_variant();
        dbus::set_property(conn, BLUEZ, path, interface, name, value, ACTION_TIMEOUT_MS)
    };
    match op {
        Op::Power(on) => set(ADAPTER, "Powered", on).await,
        Op::Discoverable(on) => set(ADAPTER, "Discoverable", on).await,
        Op::Pair => {
            // Trust a newly paired device, as desktop Bluetooth panels do;
            // "already paired" is fine. `action` connects it.
            match call("Pair", LONG_TIMEOUT_MS).await {
                Err(err)
                    if dbus::error_name(&err).as_deref()
                        != Some("org.bluez.Error.AlreadyExists") =>
                {
                    return Err(err);
                }
                _ => {}
            }
            if let Err(err) = set(DEVICE, "Trusted", true).await {
                eprintln!(
                    "hyprland-settings: trusting {path}: {}",
                    dbus::message(&err)
                );
            }
            Ok(())
        }
        Op::CancelPair => call("CancelPairing", ACTION_TIMEOUT_MS).await,
        Op::Connect => call("Connect", LONG_TIMEOUT_MS).await,
        Op::Disconnect => call("Disconnect", ACTION_TIMEOUT_MS).await,
        Op::Trust(on) => set(DEVICE, "Trusted", on).await,
        Op::Forget => match dbus::object_path(path) {
            Some(device) => {
                let args = glib::Variant::tuple_from_iter([device]);
                dbus::invoke(
                    conn,
                    BLUEZ,
                    adapter,
                    ADAPTER,
                    "RemoveDevice",
                    Some(args),
                    ACTION_TIMEOUT_MS,
                )
                .await
            }
            None => Ok(()),
        },
    }
}

fn device_icon(icon: Option<&str>) -> String {
    let fallback = "bluetooth-symbolic".to_owned();
    let Some(icon) = icon.filter(|i| !i.is_empty()) else {
        return fallback;
    };
    let name = format!("{icon}-symbolic");
    let known = gdk::Display::default()
        .is_some_and(|display| gtk::IconTheme::for_display(&display).has_icon(&name));
    if known { name } else { fallback }
}

impl State {
    /// The page is on screen.
    fn on_screen(&self) -> bool {
        self.stack
            .upgrade()
            .is_some_and(|stack| ui::on_screen(&stack))
    }

    fn changed(self: &Rc<Self>) {
        if !self.on_screen() {
            return; // refreshed when shown again
        }
        let weak = Rc::downgrade(self);
        self.debounce.schedule(REFRESH_DELAY, move || {
            if let Some(state) = weak.upgrade() {
                state.refresh();
            }
        });
    }

    fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.again.set(true);
            return;
        }
        let state = self.clone();
        glib::spawn_future_local(async move {
            // A scan started during the load is not in its answer.
            let was_own = state.own_discovery.get();
            let result = state.load().await;
            if was_own
                && let Ok(Some((adapter, _))) = &result
                && !adapter.discovering
            {
                state.own_discovery.set(false);
            }
            *state.data.borrow_mut() = result;
            state.render();
            state.refreshing.set(false);
            if state.again.take() {
                state.refresh();
            }
        });
    }

    async fn connection(self: &Rc<Self>) -> Result<gio::DBusConnection, glib::Error> {
        if let Some(conn) = self.conn.borrow().clone() {
            return Ok(conn);
        }
        let conn = dbus::system_bus().await?;
        if let Some(existing) = self.conn.borrow().clone() {
            return Ok(existing);
        }
        let on_signal = Rc::downgrade(self);
        let on_owner = Rc::downgrade(self);
        let subscriptions = dbus::watch(
            &conn,
            BLUEZ,
            move || {
                if let Some(state) = on_signal.upgrade() {
                    state.changed();
                }
            },
            move || {
                if let Some(state) = on_owner.upgrade() {
                    state.own_discovery.set(false);
                    state.changed();
                }
            },
        );
        self.subscriptions.replace(subscriptions.into());
        self.conn.replace(Some(conn.clone()));
        Ok(conn)
    }

    /// The first adapter (like Quickshell's default adapter) and its devices.
    async fn load(self: &Rc<Self>) -> Loaded {
        let conn = self.connection().await?;
        let objects = dbus::managed_objects(&conn, BLUEZ).await?;
        let adapter = objects.iter().find_map(|(path, interfaces)| {
            let props = interfaces.get(ADAPTER)?;
            Some(Adapter {
                path: path.clone(),
                alias: dbus::prop_str(props, "Alias")
                    .or_else(|| dbus::prop_str(props, "Name"))
                    .unwrap_or_else(|| "Bluetooth adapter".into()),
                address: dbus::prop_str(props, "Address").unwrap_or_default(),
                powered: dbus::prop_bool(props, "Powered"),
                power_state: dbus::prop_str(props, "PowerState").unwrap_or_default(),
                discoverable: dbus::prop_bool(props, "Discoverable"),
                discoverable_timeout: props
                    .get("DiscoverableTimeout")
                    .and_then(|v| v.get::<u32>())
                    .unwrap_or(0),
                discovering: dbus::prop_bool(props, "Discovering"),
            })
        });
        let result = adapter.map(|adapter| {
            let devices = objects
                .iter()
                .filter_map(|(path, interfaces)| {
                    let props = interfaces.get(DEVICE)?;
                    if dbus::prop_str(props, "Adapter").as_deref() != Some(adapter.path.as_str()) {
                        return None;
                    }
                    let address = dbus::prop_str(props, "Address").unwrap_or_default();
                    let name = dbus::prop_str(props, "Name");
                    Some(Device {
                        path: path.clone(),
                        named: name.is_some(),
                        name: dbus::prop_str(props, "Alias")
                            .or(name)
                            .unwrap_or_else(|| address.clone()),
                        address,
                        icon: dbus::prop_str(props, "Icon"),
                        paired: dbus::prop_bool(props, "Paired"),
                        connected: dbus::prop_bool(props, "Connected"),
                        trusted: dbus::prop_bool(props, "Trusted"),
                        battery: interfaces
                            .get(BATTERY)
                            .and_then(|b| b.get("Percentage"))
                            .and_then(|v| v.get::<u8>()),
                    })
                })
                .collect();
            (adapter, devices)
        });
        self.objects.replace(objects);
        Ok(result)
    }

    // ---- actions --------------------------------------------------------

    /// Starts or stops our discovery. Nothing is saved; BlueZ ends it when
    /// we exit.
    fn toggle_discovery(self: &Rc<Self>, adapter: &str, start: bool) {
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn else { return };
        if self.switching_discovery.replace(true) {
            return; // a second click before the button changed
        }
        self.places.clear();
        let state = self.clone();
        let adapter = adapter.to_owned();
        glib::spawn_future_local(async move {
            let method = if start {
                "StartDiscovery"
            } else {
                "StopDiscovery"
            };
            let result = dbus::invoke(
                &conn,
                BLUEZ,
                &adapter,
                ADAPTER,
                method,
                None,
                ACTION_TIMEOUT_MS,
            )
            .await;
            state.switching_discovery.set(false);
            match result {
                Ok(()) => {
                    state.own_discovery.set(start);
                    if start && !state.on_screen() {
                        state.stop_discovery(); // the page was left meanwhile
                    }
                }
                Err(err) => {
                    if !start {
                        state.own_discovery.set(false);
                    }
                    let verb = if start { "start" } else { "stop" };
                    state.ctx.error(&format!(
                        "Could not {verb} scanning: {}",
                        dbus::message(&err)
                    ));
                }
            }
            state.refresh();
        });
    }

    fn adapter_path(&self) -> Option<String> {
        match &*self.data.borrow() {
            Ok(Some((adapter, _))) => Some(adapter.path.clone()),
            _ => None,
        }
    }

    fn stop_discovery(&self) {
        if !self.own_discovery.replace(false) {
            return;
        }
        let conn = self.conn.borrow().clone();
        if let (Some(conn), Some(adapter)) = (conn, self.adapter_path()) {
            glib::spawn_future_local(async move {
                let _ = dbus::invoke(
                    &conn,
                    BLUEZ,
                    &adapter,
                    ADAPTER,
                    "StopDiscovery",
                    None,
                    ACTION_TIMEOUT_MS,
                )
                .await;
            });
        }
    }

    /// Runs one operation on `path` (the adapter for Power and Discoverable;
    /// otherwise the device).
    fn action(self: &Rc<Self>, op: Op, path: &str) {
        let conn = self.conn.borrow().clone();
        let interface = match op {
            Op::Power(_) | Op::Discoverable(_) => ADAPTER,
            _ => DEVICE,
        };
        let present = self
            .objects
            .borrow()
            .get(path)
            .is_some_and(|interfaces| interfaces.contains_key(interface));
        let (Some(conn), Some(adapter), true) = (conn, self.adapter_path(), present) else {
            self.ctx
                .error("The adapter or device is no longer available.");
            // Redraw even if nothing seems changed: a switch shows a value
            // that was not applied, and is insensitive.
            self.shown.replace(None);
            self.render();
            self.changed();
            return;
        };
        let key = op.busy_key(path);
        if !self.busy.borrow_mut().insert(key.clone()) {
            if op.is_switch() {
                self.shown.replace(None);
                self.render(); // snap back: the running call decides
            }
            return;
        }
        // A switch already shows the new value and is insensitive (see
        // `switch_changed`); redrawing now would flip it back until the
        // call returns.
        if !op.is_switch() {
            self.render();
        }
        let name = match &*self.data.borrow() {
            Ok(Some((_, devices))) => devices.iter().find(|d| d.path == path),
            _ => None,
        }
        .map_or_else(|| "the device".to_owned(), |device| device.name.clone());
        let state = self.clone();
        let path = path.to_owned();
        glib::spawn_future_local(async move {
            let mut op = op;
            let mut result = run_op(&conn, op, &path, &adapter).await;
            if op == Op::Pair && result.is_ok() {
                op = Op::Connect;
                result = run_op(&conn, op, &path, &adapter).await;
                // Paired is what was asked for. Some devices cannot be
                // connected, and some connect on their own at the same time.
                if let Err(err) = &result
                    && advice(err).is_none()
                {
                    eprintln!(
                        "hyprland-settings: connecting {path}: {}",
                        dbus::message(err)
                    );
                    result = Ok(());
                }
            }
            state.busy.borrow_mut().remove(&key);
            let failed = result.is_err();
            if failed || op.is_switch() {
                // A switch is insensitive and may show a value that failed:
                // redraw even if the data looks unchanged.
                state.shown.replace(None);
            }
            if op == Op::Forget && !failed {
                state.places.remove(|device| device.path == path);
            }
            if let Err(err) = result {
                // Canceling a pairing makes Pair fail with AuthenticationCanceled.
                let canceled = matches!(
                    dbus::error_name(&err).as_deref(),
                    Some("org.bluez.Error.AuthenticationCanceled")
                ) && op == Op::Pair;
                if canceled {
                    state.ctx.toast("Pairing canceled");
                } else {
                    let what = match op {
                        Op::Pair => format!("pair with {name}"),
                        Op::Connect => format!("connect to {name}"),
                        _ => op.describe().to_owned(),
                    };
                    let why = advice(&err).map_or_else(|| dbus::message(&err), str::to_owned);
                    state.ctx.error(&format!("Could not {what}: {why}"));
                }
            }
            // After a change worked, wait for the refresh: the old data would
            // flip a switch back first, or show a new connection as not there.
            if failed {
                state.render();
            }
            state.refresh();
        });
    }

    /// A switch was flipped: it stays insensitive until the list is
    /// redrawn from BlueZ, so a flip while the call runs is not lost.
    fn switch_changed(self: &Rc<Self>, switch: &impl IsA<gtk::Widget>, op: Op, path: &str) {
        ui::lock(switch);
        self.action(op, path);
    }

    fn forget(self: &Rc<Self>, device: &Device) {
        let weak = Rc::downgrade(self);
        let path = device.path.clone();
        ui::confirm(
            &self.page,
            &format!("Forget “{}”?", device.name),
            "The pairing is removed. You will need to pair the device again to use it.",
            "Forget",
            move || {
                if let Some(state) = weak.upgrade() {
                    state.action(Op::Forget, &path);
                }
            },
        );
    }

    fn open_manager(&self) {
        if let Err(err) = system::spawn("uwsm", &["app", "--", "blueman-manager"]) {
            self.ctx
                .error(&format!("Could not open the Bluetooth manager: {err}"));
        }
    }

    // ---- view -----------------------------------------------------------

    fn group_names(&self, adapter: &Adapter) -> Vec<Name> {
        let mut names = vec![Name::Fixed("adapter".into())];
        if adapter.powered {
            names.push(Name::List("paired".into()));
            names.push(Name::List("nearby".into()));
        }
        if self.manager.get() {
            names.push(Name::Fixed("manager".into()));
        }
        names
    }

    /// The devices in the order to show them, connected ones and those with a
    /// name first; sorted when nobody is on them.
    fn arrange(self: &Rc<Self>, adapter: &Adapter, devices: &[Device]) -> Vec<Placed<Device>> {
        let listed = devices.iter().filter(|_| adapter.powered).cloned();
        let group = |device: &Device| if device.paired { PAIRED } else { NEARBY };
        let mut devices: Vec<_> = listed.map(|d| Placed::new(group(&d), d)).collect();
        devices.sort_by_key(|Placed { group, item, .. }| {
            let last = if item.paired {
                !item.connected
            } else {
                !item.named
            };
            (*group, last, item.name.to_lowercase())
        });
        let used = self.groups.used(&self.group_names(adapter));
        let same = |a: &Device, b: &Device| a.path == b.path;
        let (devices, sorted) = self.places.arrange(devices, used, |_| usize::MAX, same);
        if !sorted {
            self.render_when_free();
        }
        devices
    }

    /// Redraws once nobody is on the devices: the lists are sorted then.
    fn render_when_free(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.groups.when_free(move || {
            if let Some(state) = weak.upgrade() {
                state.render();
            }
        });
    }

    fn snapshot(self: &Rc<Self>) -> Snapshot {
        match &*self.data.borrow() {
            Err(err) if dbus::service_missing(err) => Snapshot::Missing,
            Err(err) => Snapshot::Failed(dbus::message(err)),
            Ok(None) => Snapshot::NoAdapter,
            Ok(Some((adapter, devices))) => {
                let mut busy: Vec<String> = self.busy.borrow().iter().cloned().collect();
                busy.sort();
                Snapshot::Ready {
                    adapter: adapter.clone(),
                    devices: self.arrange(adapter, devices),
                    busy,
                    own_discovery: self.own_discovery.get(),
                    manager: self.manager.get(),
                }
            }
        }
    }

    fn show_status(&self, icon: &str, title: &str, description: &str) {
        self.groups.clear();
        if let Some(stack) = self.stack.upgrade() {
            ui::show_status(&stack, &self.status, Some(icon), title, description);
        }
    }

    fn render(self: &Rc<Self>) {
        if self.menu.upgrade().is_some_and(|menu| menu.is_mapped()) {
            return; // a redraw would close it; closing it redraws
        }
        if self.groups.is_pressed() {
            return self.render_when_free();
        }
        let snapshot = self.snapshot();
        if self.shown.borrow().as_ref() == Some(&snapshot) {
            return;
        }
        self.shown.replace(Some(snapshot.clone()));
        let (adapter, devices) = match snapshot {
            Snapshot::Missing => {
                return self.show_status(
                    "bluetooth-disabled-symbolic",
                    "Bluetooth service is not running",
                    "Start it with “systemctl enable --now bluetooth”; the page updates when it appears.",
                );
            }
            Snapshot::Failed(message) => {
                return self.show_status(
                    "bluetooth-disabled-symbolic",
                    "Bluetooth unavailable",
                    &message,
                );
            }
            Snapshot::NoAdapter => {
                return self.show_status(
                    "bluetooth-disabled-symbolic",
                    "No Bluetooth adapter",
                    "BlueZ is running but reports no adapter. Check that it is plugged in and not blocked (rfkill).",
                );
            }
            Snapshot::Ready {
                adapter, devices, ..
            } => (adapter, devices),
        };
        let busy = self.busy.borrow().clone();
        let names = self.group_names(&adapter);
        ui::keep_place_in_list(&self.page, || {
            let groups = self.groups.named(&names);
            groups[0].set_title("Bluetooth");
            let is_empty = |group| devices.iter().all(|device| device.group != group);
            if adapter.powered {
                groups[PAIRED].set_title("My Devices");
                let none = is_empty(PAIRED).then_some("No paired devices yet.");
                groups[PAIRED].set_description(none);
                self.describe_nearby(&groups[NEARBY], &adapter, is_empty(NEARBY));
            }
            let mut rows: Vec<(adw::PreferencesGroup, gtk::Widget)> = Vec::new();
            for row in self.adapter_rows(&adapter, &busy) {
                rows.push((groups[0].clone(), row.upcast()));
            }
            for Placed { group, item, gone } in &devices {
                let row = match gone {
                    true => places::gone_row(&item.name),
                    false => self.device_row(item, &busy),
                };
                rows.push((groups[*group].clone(), row.upcast()));
            }
            if self.manager.get() {
                let last = groups.last().expect("the adapter has a group");
                rows.push((last.clone(), self.manager_row().upcast()));
            }
            self.groups.show(rows);
        });
        if let Some(stack) = self.stack.upgrade() {
            stack.set_visible_child_name("content");
        }
    }

    /// The switches of the adapter.
    fn adapter_rows(
        self: &Rc<Self>,
        adapter: &Adapter,
        busy: &HashSet<String>,
    ) -> [adw::SwitchRow; 2] {
        let blocked = adapter.power_state == "off-blocked";
        let subtitle = if blocked {
            "Blocked by rfkill".to_owned()
        } else if adapter.powered {
            format!("{} · {}", adapter.alias, adapter.address)
        } else {
            "Off".to_owned()
        };
        let power = adw::SwitchRow::builder()
            .active(adapter.powered)
            .sensitive(!busy.contains(&Op::Power(true).busy_key(&adapter.path)))
            .build();
        ui::set_plain_text(&power, "Bluetooth", &subtitle);
        let weak = Rc::downgrade(self);
        let path = adapter.path.clone();
        power.connect_active_notify(move |row| {
            if let Some(state) = weak.upgrade() {
                state.switch_changed(row, Op::Power(row.is_active()), &path);
            }
        });

        let visible = adw::SwitchRow::builder()
            .active(adapter.discoverable)
            .sensitive(
                adapter.powered && !busy.contains(&Op::Discoverable(true).busy_key(&adapter.path)),
            )
            .build();
        let how_long = match adapter.discoverable_timeout {
            0 => "while this is on".to_owned(),
            seconds => format!("for {} after you turn this on", duration_text(seconds)),
        };
        ui::set_plain_text(
            &visible,
            "Visible to nearby devices",
            &format!("Shown as “{}” {how_long}", adapter.alias),
        );
        let weak = Rc::downgrade(self);
        let path = adapter.path.clone();
        visible.connect_active_notify(move |row| {
            if let Some(state) = weak.upgrade() {
                state.switch_changed(row, Op::Discoverable(row.is_active()), &path);
            }
        });
        [power, visible]
    }

    fn describe_nearby(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        adapter: &Adapter,
        is_empty: bool,
    ) {
        group.set_title("Nearby Devices");
        let own = self.own_discovery.get() && adapter.discovering;
        let header = gtk::Box::builder()
            .spacing(6)
            .valign(gtk::Align::Center)
            .build();
        if adapter.discovering {
            header.append(&adw::Spinner::new());
        }
        let scan = gtk::Button::builder()
            .label(if own { "Stop" } else { "Scan" })
            .build();
        scan.add_css_class("flat");
        let weak = Rc::downgrade(self);
        let path = adapter.path.clone();
        scan.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.toggle_discovery(&path, !own);
            }
        });
        header.append(&scan);
        group.set_header_suffix(Some(&header));
        group.set_description(Some(match (adapter.discovering, is_empty) {
            (true, _) => "Searching… Put the device in pairing mode.",
            (false, true) => "Scan to find devices in pairing mode.",
            (false, false) => "Found in the last scan.",
        }));
    }

    fn manager_row(self: &Rc<Self>) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title("Bluetooth Manager")
            .subtitle("Blueman: file transfer, audio profiles and other device settings")
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
        let weak = Rc::downgrade(self);
        row.connect_activated(move |_| {
            if let Some(state) = weak.upgrade() {
                state.open_manager();
            }
        });
        row
    }

    fn device_row(self: &Rc<Self>, device: &Device, busy: &HashSet<String>) -> adw::ActionRow {
        let is_busy = |op: Op| busy.contains(&op.busy_key(&device.path));
        // `Op::Pair` goes on to connect once the device is paired, and then
        // there is no pairing left to cancel.
        let pairing = is_busy(Op::Pair) && !device.paired;
        let connecting = is_busy(Op::Connect) || (is_busy(Op::Pair) && device.paired);
        let working = pairing || connecting || is_busy(Op::Disconnect) || is_busy(Op::Forget);

        let mut parts: Vec<String> = Vec::new();
        parts.push(
            if pairing {
                "Pairing…"
            } else if connecting {
                "Connecting…"
            } else if is_busy(Op::Disconnect) {
                "Disconnecting…"
            } else if device.connected {
                "Connected"
            } else if device.paired {
                "Not connected"
            } else {
                "Not paired"
            }
            .to_owned(),
        );
        if let Some(battery) = device.battery {
            parts.push(format!("Battery {battery}%"));
        }
        if !device.named {
            parts.push(device.address.clone());
        }
        let row = adw::ActionRow::builder()
            .title(&device.name)
            .subtitle(parts.join(" · "))
            .use_markup(false)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(&device_icon(
            device.icon.as_deref(),
        )));
        if working {
            row.add_suffix(&adw::Spinner::new());
        }

        // Pairing first: BlueZ reports the link as connected before it bonds.
        let (label, op) = if pairing {
            ("Cancel", Op::CancelPair)
        } else if device.connected {
            ("Disconnect", Op::Disconnect)
        } else if device.paired {
            ("Connect", Op::Connect)
        } else {
            ("Pair", Op::Pair)
        };
        let button = gtk::Button::builder()
            .label(label)
            .valign(gtk::Align::Center)
            .sensitive(!working || op == Op::CancelPair)
            .build();
        let weak = Rc::downgrade(self);
        let path = device.path.clone();
        button.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.action(op, &path);
            }
        });
        row.add_suffix(&button);

        if device.paired {
            row.add_suffix(&self.device_menu(device, is_busy(Op::Trust(true))));
        }
        row
    }

    /// Trust and forget, behind a menu button.
    fn device_menu(self: &Rc<Self>, device: &Device, trusting: bool) -> gtk::MenuButton {
        let trusted = gtk::Switch::builder()
            .active(device.trusted)
            .sensitive(!trusting)
            .valign(gtk::Align::Center)
            .build();
        trusted.update_property(&[gtk::accessible::Property::Label("Trusted")]);
        let trusted_label = gtk::Label::builder()
            .label("Trusted")
            .tooltip_text("Lets the device connect without asking")
            .xalign(0.0)
            .hexpand(true)
            .build();
        let trusted_box = gtk::Box::builder().spacing(12).build();
        trusted_box.append(&trusted_label);
        trusted_box.append(&trusted);

        let forget = gtk::Button::builder().label("Forget Device…").build();
        forget.add_css_class("flat");
        forget.add_css_class("destructive-action");

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        content.append(&trusted_box);
        content.append(&forget);
        let popover = gtk::Popover::builder().child(&content).build();
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("More")
            .valign(gtk::Align::Center)
            .popover(&popover)
            .build();
        menu.add_css_class("flat");
        menu.update_property(&[gtk::accessible::Property::Label("More options")]);

        let weak = Rc::downgrade(self);
        popover.connect_show(move |popover| {
            if let Some(state) = weak.upgrade() {
                state.menu.set(Some(popover));
            }
        });
        let weak = Rc::downgrade(self);
        popover.connect_closed(move |_| {
            // Not from here: a redraw frees the popover, and GTK is not done
            // with it.
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(state) = weak.upgrade() {
                    state.render();
                }
            });
        });
        // Weak: the controls are inside the popover.
        let popover = popover.downgrade();
        let weak = Rc::downgrade(self);
        let path = device.path.clone();
        let menu_popover = popover.clone();
        trusted.connect_active_notify(move |switch| {
            if let Some(popover) = menu_popover.upgrade() {
                popover.popdown();
            }
            if let Some(state) = weak.upgrade() {
                state.switch_changed(switch, Op::Trust(switch.is_active()), &path);
            }
        });
        let weak = Rc::downgrade(self);
        let target = device.clone();
        forget.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            if let Some(state) = weak.upgrade() {
                state.forget(&target);
            }
        });
        menu
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::super::testing::{self, Bus, find, wait};
    use super::*;

    /// What the BlueZ of a test has around its adapter `/a`, and the calls it
    /// got.
    struct Radio {
        adapter: bool,
        powered: bool,
        visible: bool,
        /// DiscoverableTimeout, in seconds.
        timeout: u32,
        discovering: bool,
        devices: Vec<Gadget>,
        calls: Vec<String>,
        /// The error of the next call that changes something.
        error: Option<(&'static str, &'static str)>,
        /// How long a call that changes something, and a read, take.
        call_time: Duration,
        read_time: Duration,
    }

    /// Its address ends in the first number.
    #[derive(Clone, Default)]
    struct Gadget {
        number: u8,
        name: Option<String>,
        paired: bool,
        connected: bool,
        trusted: bool,
        battery: Option<u8>,
    }

    impl Default for Radio {
        fn default() -> Self {
            Self {
                adapter: true,
                powered: true,
                visible: false,
                timeout: 180,
                discovering: false,
                devices: Vec::new(),
                calls: Vec::new(),
                error: None,
                call_time: Duration::ZERO,
                read_time: Duration::ZERO,
            }
        }
    }

    fn nearby(number: u8, name: &str) -> Gadget {
        Gadget {
            number,
            name: (!name.is_empty()).then(|| name.to_owned()),
            ..Gadget::default()
        }
    }

    fn paired(number: u8, name: &str) -> Gadget {
        Gadget {
            paired: true,
            trusted: true,
            ..nearby(number, name)
        }
    }

    impl Radio {
        fn of(devices: &[Gadget]) -> Self {
            Self {
                devices: devices.to_vec(),
                ..Self::default()
            }
        }

        fn objects(&self) -> String {
            if !self.adapter {
                return "@a{oa{sa{sv}}} {}".into();
            }
            let mut objects = format!(
                "'/a': {{'org.bluez.Adapter1': {{'Alias': <'pc'>, 'Address': <'02:00:00:00:00:00'>,
                     'Powered': <{}>, 'Discoverable': <{}>, 'DiscoverableTimeout': <uint32 {}>,
                     'Discovering': <{}>}}}}",
                self.powered, self.visible, self.timeout, self.discovering
            );
            for device in &self.devices {
                let address = format!("02:00:00:00:00:{:02X}", device.number);
                let name = match &device.name {
                    Some(name) => format!("'Name': <'{name}'>, 'Alias': <'{name}'>"),
                    None => format!("'Alias': <'{}'>", address.replace(':', "-")),
                };
                objects += &format!(
                    ", '/a/{}': {{'org.bluez.Device1': {{'Adapter': <objectpath '/a'>, {name},
                         'Address': <'{address}'>, 'Paired': <{}>, 'Connected': <{}>,
                         'Trusted': <{}>}}",
                    device.number, device.paired, device.connected, device.trusted
                );
                if let Some(battery) = device.battery {
                    objects +=
                        &format!(", 'org.bluez.Battery1': {{'Percentage': <byte {battery}>}}");
                }
                objects += "}";
            }
            format!("{{{objects}}}")
        }
    }

    struct Bluez(gio::DBusConnection, Arc<Mutex<Radio>>);

    impl Bluez {
        fn start(radio: Radio) -> Self {
            let radio = Arc::new(Mutex::new(radio));
            let state = radio.clone();
            let conn = Bus::serve(BLUEZ, move |message| Self::answer(&state, message));
            Self(conn, radio)
        }

        fn answer(
            radio: &Mutex<Radio>,
            message: &gio::DBusMessage,
        ) -> Result<Option<glib::Variant>, (&'static str, &'static str)> {
            let path = message.path().unwrap_or_default().to_string();
            let member = message.member().unwrap_or_default();
            if member == "GetManagedObjects" {
                let (text, time) = {
                    let radio = radio.lock().unwrap();
                    (radio.objects(), radio.read_time)
                };
                std::thread::sleep(time);
                return Ok(Bus::objects(&text));
            }
            // "Set Powered true /a", "RemoveDevice /a/1", "Pair /a/1".
            let body = message.body();
            let arg = |index: usize| body.as_ref().and_then(|body| body.try_child_value(index));
            let on = arg(2).and_then(|value| value.as_variant()?.get::<bool>());
            let name = arg(1).and_then(|name| name.str().map(str::to_owned));
            let (call, path) = match (member.as_str(), arg(0), name, on) {
                ("Set", _, Some(name), Some(on)) => (format!("Set {name} {on}"), path),
                ("RemoveDevice", Some(device), ..) => (member.into(), device.str().unwrap().into()),
                _ => (member.into(), path),
            };
            let time = {
                let mut radio = radio.lock().unwrap();
                radio.calls.push(format!("{call} {path}"));
                radio.call_time
            };
            std::thread::sleep(time);
            let mut radio = radio.lock().unwrap();
            if let Some(error) = radio.error.take() {
                return Err(error);
            }
            let is_device = |device: &Gadget| path == format!("/a/{}", device.number);
            let mut none = Gadget::default();
            if call == "RemoveDevice" {
                radio.devices.retain(|device| !is_device(device));
                return Ok(None);
            }
            match call.as_str() {
                "Set Powered true" => radio.powered = true,
                "Set Powered false" => radio.powered = false,
                "Set Discoverable true" => radio.visible = true,
                "Set Discoverable false" => radio.visible = false,
                "StartDiscovery" => radio.discovering = true,
                "StopDiscovery" => radio.discovering = false,
                _ => {}
            }
            let device = radio.devices.iter_mut().find(|device| is_device(device));
            let device = device.unwrap_or(&mut none);
            match call.as_str() {
                "Pair" => device.paired = true,
                "Connect" => device.connected = true,
                "Disconnect" => device.connected = false,
                "Set Trusted true" => device.trusted = true,
                "Set Trusted false" => device.trusted = false,
                _ => {}
            }
            Ok(None)
        }

        /// Changes what it has, and says so.
        fn change(&self, change: impl FnOnce(&mut Radio)) {
            change(&mut self.1.lock().unwrap());
            testing::signal(&self.0, "/a");
        }

        /// The calls that change something since the last time.
        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.1.lock().unwrap().calls)
        }
    }

    /// The titles in the group called `title`, in order.
    fn titles(stack: &gtk::Stack, title: &str) -> Vec<String> {
        let mut groups = find::<adw::PreferencesGroup>(stack).into_iter();
        let group = groups.find(|group| group.title() == title).expect(title);
        let rows = find::<adw::ActionRow>(&group).into_iter();
        rows.map(|row| row.title().into()).collect()
    }

    /// A scan finds devices and their names while somebody is about to click
    /// one, and a device that is paired there goes to the other list later.
    #[test]
    fn devices_keep_their_places_under_the_pointer() {
        let dir = system::scratch_dir("bluetooth-places");
        testing::stub(&dir, "blueman-manager", "");
        system::gtk_child("pages::bluetooth::tests::child_places", &dir);
    }

    #[test]
    #[ignore = "run in a child process by devices_keep_their_places_under_the_pointer"]
    fn child_places() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        let bluez = Bluez::start(Radio::of(&[
            nearby(1, "Mouse"),
            nearby(2, ""),
            nearby(3, "Lamp"),
            paired(4, "Speaker"),
            paired(5, "Keyboard"),
        ]));
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let row = |name: &str| testing::row::<adw::ActionRow>(&stack, name);
        let near = |names: &[&str]| wait(|| titles(&stack, "Nearby Devices") == names);
        let mine = |names: &[&str]| wait(|| titles(&stack, "My Devices") == names);
        assert!(wait(
            || stack.visible_child_name().as_deref() == Some("content")
        ));
        assert!(near(&["Lamp", "Mouse", "02-00-00-00-00-02"]));
        assert!(mine(&["Keyboard", "Speaker"]));

        // A name arrives, one is gone, and there are new ones in both lists.
        testing::point(&row("Mouse"), true);
        bluez.change(|radio| {
            radio.devices[1].name = Some("Buds".into());
            radio.devices.remove(2);
            radio.devices.push(nearby(6, "Alarm"));
            radio.devices.push(paired(7, "Headset"));
        });
        assert!(near(&["Lamp", "Mouse", "Buds", "Alarm"]));
        assert_eq!(row("Lamp").subtitle().as_deref(), Some("No longer found"));
        assert_eq!(find::<gtk::Button>(&row("Lamp")).len(), 0);
        assert!(mine(&["Keyboard", "Speaker"]), "moves the list below");
        // One is paired, and stays there.
        testing::enter(&testing::button(&row("Buds"), "Pair"));
        assert!(wait(
            || row("Buds").subtitle().as_deref() == Some("Connected")
        ));
        testing::settle(Duration::from_millis(600));
        assert!(near(&["Lamp", "Mouse", "Buds", "Alarm"]));
        assert_eq!(
            bluez.calls(),
            ["Pair /a/2", "Set Trusted true /a/2", "Connect /a/2"]
        );
        // The pointer goes.
        testing::point(&row("Mouse"), false);
        assert!(near(&["Alarm", "Mouse"]));
        assert!(mine(&["Buds", "Headset", "Keyboard", "Speaker"]));
        assert!(testing::focus(&stack).is_some_and(|f| f.is_ancestor(&row("Buds"))));

        // One that connects, or is taken away, among the own devices.
        testing::point(&row("Buds"), true);
        bluez.change(|radio| {
            let mut devices = radio.devices.iter_mut();
            devices.find(|d| d.number == 4).unwrap().connected = true;
            radio.devices.push(nearby(8, "Clock"));
        });
        assert!(near(&["Alarm", "Mouse", "Clock"]));
        assert!(mine(&["Buds", "Headset", "Keyboard", "Speaker"]));
        assert!(
            testing::row::<adw::ActionRow>(&stack, "Speaker")
                .subtitle()
                .as_deref()
                == Some("Connected")
        );
        testing::enter(&testing::button(&stack, "Scan"));
        assert!(near(&["Alarm", "Clock", "Mouse"]));
        assert!(mine(&["Buds", "Speaker", "Headset", "Keyboard"]));
        // Leaving and coming back sorts, too.
        bluez.change(|radio| radio.devices.push(nearby(9, "Bell")));
        assert!(near(&["Alarm", "Clock", "Mouse", "Bell"]));
        stack.unmap();
        stack.map();
        assert!(near(&["Alarm", "Bell", "Clock", "Mouse"]));
    }

    /// A device changes while a mouse button is held down on "Pair", or right
    /// after Enter: a redraw then would take the button away before it clicks.
    #[test]
    fn a_click_is_not_lost_to_a_redraw() {
        let dir = system::scratch_dir("bluetooth-press");
        system::gtk_child("pages::bluetooth::tests::child_press", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_click_is_not_lost_to_a_redraw"]
    fn child_press() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        let bluez = Bluez::start(Radio::of(&[nearby(1, "Mouse")]));
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let page = find::<adw::PreferencesPage>(&stack).remove(0);
        let shown = |name: &str| titles(&stack, "Nearby Devices").contains(&name.to_owned());
        let visible = || stack.visible_child_name().as_deref() == Some("content");
        assert!(wait(|| visible() && shown("Mouse")));

        let pair = testing::button(&stack, "Pair");
        page.set_state_flags(gtk::StateFlags::ACTIVE, false); // as GTK does
        bluez.change(|radio| radio.devices.push(nearby(2, "Lamp")));
        testing::settle(Duration::from_millis(700));
        assert!(pair.is_ancestor(&stack) && !shown("Lamp"));
        page.unset_state_flags(gtk::StateFlags::ACTIVE);
        assert!(wait(|| shown("Lamp")));

        // The signal arrives, and just before the redraw comes Enter.
        bluez.change(|radio| radio.devices.push(nearby(3, "Clock")));
        testing::settle(REFRESH_DELAY - Duration::from_millis(100));
        testing::enter(&testing::button(
            &testing::row::<adw::ActionRow>(&stack, "Mouse"),
            "Pair",
        ));
        assert!(wait(|| shown("Clock")));
        assert!(wait(|| bluez.1.lock().unwrap().calls.len() == 3));
        assert_eq!(bluez.calls()[0], "Pair /a/1");
    }

    /// BlueZ ends the visibility on its own. The switch says when, and
    /// follows without asking for anything.
    #[test]
    fn visibility_says_when_it_ends() {
        let dir = system::scratch_dir("bluetooth-visible");
        system::gtk_child("pages::bluetooth::tests::child_visible", &dir);
    }

    #[test]
    #[ignore = "run in a child process by visibility_says_when_it_ends"]
    fn child_visible() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        let bluez = Bluez::start(Radio::default());
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let content = || stack.visible_child_name().as_deref() == Some("content");
        assert!(wait(content));
        let visible = || testing::row::<adw::SwitchRow>(&stack, "Visible to nearby devices");
        let text = || visible().subtitle().unwrap_or_default();

        assert_eq!(text(), "Shown as “pc” for 3 minutes after you turn this on");
        assert!(!visible().is_active());
        testing::enter(&visible());
        assert!(wait(|| visible().is_active() && visible().is_sensitive()));
        assert_eq!(bluez.calls(), ["Set Discoverable true /a"]);
        // The three minutes are over.
        bluez.change(|radio| radio.visible = false);
        assert!(wait(|| !visible().is_active()));
        // Somebody changed the time in BlueZ's configuration.
        for (seconds, how_long) in [
            (90, "for 90 seconds after you turn this on"),
            (0, "while this is on"),
        ] {
            bluez.change(|radio| radio.timeout = seconds);
            assert!(wait(|| text() == format!("Shown as “pc” {how_long}")));
        }
        assert!(bluez.calls().is_empty());
    }

    /// The headset is paired but does not answer yet, and then it does. The
    /// page says so, and does not go back to "Not connected" in between.
    #[test]
    fn a_connect_that_fails_after_pairing_is_explained() {
        let dir = system::scratch_dir("bluetooth-pair");
        system::gtk_child("pages::bluetooth::tests::child_pair", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_connect_that_fails_after_pairing_is_explained"]
    fn child_pair() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let _bus = Bus::start();
        // Paired, and how often Connect was called.
        let device = Mutex::new((false, 0));
        let _bluez = Bus::serve(BLUEZ, move |message| {
            let mut device = device.lock().unwrap();
            match message.member().as_deref() {
                Some("GetManagedObjects") => {
                    let (paired, connected) = (device.0, device.1 == 2);
                    if connected {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    return Ok(Bus::objects(&format!(
                        "{{'/a': {{'org.bluez.Adapter1': {{'Alias': <'pc'>, 'Powered': <true>}}}},
                           '/a/d': {{'org.bluez.Device1': {{'Adapter': <objectpath '/a'>,
                               'Name': <'Headset'>, 'Paired': <{paired}>, 'Connected': <{connected}>}}}}}}"
                    )));
                }
                Some("Pair") => device.0 = true,
                Some("Connect") => {
                    device.1 += 1;
                    if device.1 == 1 {
                        return Err(("org.bluez.Error.Failed", "br-connection-page-timeout"));
                    }
                }
                _ => {}
            }
            Ok(None)
        });

        let (state, stack) = build_state(&ctx); // never shown
        state.refresh();
        let shown = || {
            let rows = find::<adw::ActionRow>(&stack).into_iter();
            let mut rows = rows.filter(|row| row.title() == "Headset");
            rows.next().and_then(|row| row.subtitle())
        };
        assert!(wait(|| shown().as_deref() == Some("Not paired")));
        state.action(Op::Pair, "/a/d");
        assert!(wait(|| shown().as_deref() == Some("Not connected")));
        assert_eq!(
            testing::toast(&toasts).as_deref(),
            Some(
                "Could not connect to Headset: it does not answer. Check that it is on and nearby"
            )
        );
        state.action(Op::Connect, "/a/d");
        assert_eq!(shown().as_deref(), Some("Connecting…"));
        assert!(wait(|| shown().as_deref() != Some("Connecting…")));
        assert_eq!(shown().as_deref(), Some("Connected"));
    }

    /// The texts are those of bluetoothd 5.88.
    #[test]
    fn codes_of_bluez_are_explained() {
        let advice = |text| {
            advice(&gio::DBusError::new_for_dbus_error(
                "org.bluez.Error.Failed",
                text,
            ))
        };
        for text in [
            "br-connection-page-timeout",
            "le-connection-abort-by-local",
            "Page Timeout",
        ] {
            assert!(advice(text).is_some_and(|a| a.contains("does not answer")));
        }
        assert!(advice("br-connection-key-missing").is_some_and(|a| a.contains("Forget it")));
        assert!(advice("Authentication Failed").is_some_and(|a| a.contains("pairing mode")));
        assert_eq!(advice("br-connection-profile-unavailable"), None);
    }

    /// The menu of a device is closed after the device changed: the redraw
    /// waits until GTK is done with the menu it frees.
    #[test]
    fn a_closing_menu_is_not_freed_by_the_redraw() {
        let dir = system::scratch_dir("bluetooth-menu");
        system::gtk_child("pages::bluetooth::tests::child_menu", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_closing_menu_is_not_freed_by_the_redraw"]
    fn child_menu() {
        let (state, stack) = build_state(&testing::ctx()); // never shown
        let adapter = Adapter {
            path: "/a".into(),
            alias: "pc".into(),
            address: String::new(),
            powered: true,
            power_state: "on".into(),
            discoverable: false,
            discoverable_timeout: 0,
            discovering: false,
        };
        let device = Device {
            path: "/a/d".into(),
            name: "Mouse".into(),
            named: true,
            address: String::new(),
            icon: None,
            paired: true,
            connected: false,
            trusted: true,
            battery: Some(80),
        };
        let load = |battery| {
            let device = Device {
                battery: Some(battery),
                ..device.clone()
            };
            *state.data.borrow_mut() = Ok(Some((adapter.clone(), vec![device])));
        };
        load(80);
        state.render();
        let menu = find::<gtk::Popover>(&stack).remove(0);
        load(79);
        menu.emit_by_name::<()>("closed", &[]);
        assert!(menu.is_ancestor(&stack), "freed while it closes");
        assert!(wait(|| !menu.is_ancestor(&stack)));
        assert_eq!(find::<gtk::Popover>(&stack).len(), 1);
    }

    /// From the keyboard: a paired device has the focus on its next button,
    /// and a forgotten one leaves it on the row that takes its place.
    #[test]
    fn pairing_and_forgetting_keep_the_focus() {
        let dir = system::scratch_dir("bluetooth-focus");
        testing::stub(&dir, "blueman-manager", "");
        system::gtk_child("pages::bluetooth::tests::child_focus", &dir);
    }

    #[test]
    #[ignore = "run in a child process by pairing_and_forgetting_keep_the_focus"]
    fn child_focus() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        // Name, paired, connected. Pair and Connect take their time.
        let devices = Mutex::new(vec![
            ("Alpha", true, false),
            ("Beta", true, false),
            ("Headset", false, false),
        ]);
        let _bluez = Bus::serve(BLUEZ, move |message| {
            let member = message.member().unwrap_or_default();
            if ["Pair", "Connect"].contains(&member.as_str()) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut devices = devices.lock().unwrap();
            let path = message.path().unwrap_or_default();
            let at = devices.iter().position(|d| path == format!("/a/{}", d.0));
            match (member.as_str(), at) {
                ("GetManagedObjects", _) => {
                    let devices = devices.iter().map(|(name, paired, connected)| {
                        format!(
                            ", '/a/{name}': {{'org.bluez.Device1': {{'Adapter': <objectpath '/a'>,
                                 'Name': <'{name}'>, 'Paired': <{paired}>, 'Connected': <{connected}>}}}}"
                        )
                    });
                    return Ok(Bus::objects(&format!(
                        "{{'/a': {{'org.bluez.Adapter1': {{'Alias': <'pc'>, 'Powered': <true>}}}}{}}}",
                        devices.collect::<String>()
                    )));
                }
                ("Pair", Some(at)) => devices[at].1 = true,
                ("Connect", Some(at)) => devices[at].2 = true,
                ("RemoveDevice", _) => {
                    let gone = message.body().unwrap().child_value(0);
                    devices.retain(|d| gone.str() != Some(&format!("/a/{}", d.0)));
                }
                _ => {}
            }
            Ok(None)
        });

        let (state, stack) = build_state(&ctx);
        let window = adw::Window::builder().content(&stack).build(); // never shown
        let focus = || gtk::prelude::GtkWindowExt::focus(&window);
        let row = |name: &str| testing::row::<adw::ActionRow>(&stack, name);
        let button = |name: &str| find::<gtk::Button>(&row(name)).remove(0);
        let idle = || state.busy.borrow().is_empty() && !state.refreshing.get();
        state.refresh();
        assert!(wait(|| state.manager.get() && idle()));

        button("Headset").grab_focus();
        button("Headset").emit_clicked();
        assert_eq!(button("Headset").label().as_deref(), Some("Cancel"));
        assert_eq!(focus(), Some(button("Headset").upcast()));
        // BlueZ reports each step, and the page follows.
        assert!(wait(|| {
            state.refresh();
            row("Headset").subtitle().as_deref() == Some("Connecting…")
        }));
        assert_eq!(focus(), Some(row("Headset").upcast()));
        assert!(wait(idle));
        assert_eq!(button("Headset").label().as_deref(), Some("Disconnect"));
        assert_eq!(focus(), Some(button("Headset").upcast()));

        // The headset is still in its place, below the others.
        for (name, next) in [
            ("Alpha", "Beta"),
            ("Headset", "Bluetooth Manager"),
            ("Beta", "Bluetooth Manager"),
        ] {
            let menu = find::<gtk::MenuButton>(&row(name)).remove(0);
            menu.child_focus(gtk::DirectionType::TabForward);
            assert!(focus().is_some_and(|focus| focus.is_ancestor(&menu)));
            state.action(Op::Forget, &format!("/a/{name}"));
            assert!(wait(idle));
            assert_eq!(focus(), Some(row(next).upcast()), "after {name}");
        }
    }
}
