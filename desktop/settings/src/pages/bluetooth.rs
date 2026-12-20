//! Bluetooth through BlueZ on the system bus (`org.bluez`): adapter power
//! and visibility, scanning, and pairing, connecting, trusting and
//! forgetting devices, with battery levels. Replaces the Bluetooth half of
//! the old Quickshell ConnectionsPage.qml.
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
use crate::task::{self, Debounce};
use crate::{system, ui};

pub const PAGE: Page = Page {
    id: "bluetooth",
    title: "Bluetooth",
    icon: "bluetooth-symbolic",
    keywords: &["devices", "pair", "headphones", "bluez", "battery"],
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

/// What the view shows; rendering is skipped when it is unchanged.
#[derive(Debug, Clone, PartialEq)]
enum Snapshot {
    Missing,
    Failed(String),
    NoAdapter,
    Ready {
        adapter: Adapter,
        devices: Vec<Device>,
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
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    conn: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    objects: RefCell<Objects>,
    /// Last load: adapter and devices, or the error.
    data: RefCell<Loaded>,
    shown: RefCell<Option<Snapshot>>,
    busy: RefCell<HashSet<String>>,
    /// Discovery this page started (BlueZ counts discovery per client).
    own_discovery: Cell<bool>,
    /// blueman-manager is installed.
    manager: Cell<bool>,
    debounce: Debounce,
    refreshing: Cell<bool>,
    again: Cell<bool>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let (stack, status) = ui::status_stack(&page, PAGE.icon, "Bluetooth", Some("Loading…"));

    let state = Rc::new(State {
        ctx: ctx.clone(),
        stack: stack.downgrade(),
        status,
        page,
        groups: RefCell::default(),
        conn: RefCell::default(),
        subscriptions: RefCell::default(),
        objects: RefCell::default(),
        data: RefCell::new(Ok(None)),
        shown: RefCell::default(),
        busy: RefCell::default(),
        own_discovery: Cell::new(false),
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
                    state.render();
                }
            },
        );
    }
    {
        // Leaving the page (or closing the window) ends our scan, like the
        // Quickshell page did when it closed.
        let weak = Rc::downgrade(&state);
        stack.connect_unmap(move |_| {
            if let Some(state) = weak.upgrade() {
                state.stop_discovery();
            }
        });
    }
    stack.connect_map(move |_| state.refresh());
    stack.upcast()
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
    fn changed(self: &Rc<Self>) {
        if !self.stack.upgrade().is_some_and(|stack| stack.is_mapped()) {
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
            let result = state.load().await;
            if let Ok(Some((adapter, _))) = &result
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
        let state = self.clone();
        let adapter = adapter.to_owned();
        glib::spawn_future_local(async move {
            let method = if start {
                "StartDiscovery"
            } else {
                "StopDiscovery"
            };
            let result = dbus::call(
                &conn,
                BLUEZ,
                &adapter,
                ADAPTER,
                method,
                None,
                None,
                ACTION_TIMEOUT_MS,
            )
            .await;
            match result {
                Ok(_) => state.own_discovery.set(start),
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

    fn stop_discovery(&self) {
        if !self.own_discovery.replace(false) {
            return;
        }
        let conn = self.conn.borrow().clone();
        let adapter = match &*self.data.borrow() {
            Ok(Some((adapter, _))) => Some(adapter.path.clone()),
            _ => None,
        };
        if let (Some(conn), Some(adapter)) = (conn, adapter) {
            glib::spawn_future_local(async move {
                let _ = dbus::call(
                    &conn,
                    BLUEZ,
                    &adapter,
                    ADAPTER,
                    "StopDiscovery",
                    None,
                    None,
                    ACTION_TIMEOUT_MS,
                )
                .await;
            });
        }
    }

    /// Runs one operation on `path` (the adapter for Power, Discoverable
    /// and Forget's RemoveDevice; otherwise the device).
    fn action(self: &Rc<Self>, op: Op, path: &str) {
        let conn = self.conn.borrow().clone();
        let adapter = match &*self.data.borrow() {
            Ok(Some((adapter, _))) => Some(adapter.path.clone()),
            _ => None,
        };
        let interface = match op {
            Op::Power(_) | Op::Discoverable(_) => ADAPTER,
            _ => DEVICE,
        };
        let present = self
            .objects
            .borrow()
            .get(path)
            .is_some_and(|interfaces| interfaces.contains_key(interface));
        let (Some(conn), Some(adapter), true) = (conn, adapter, present) else {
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
        let state = self.clone();
        let path = path.to_owned();
        glib::spawn_future_local(async move {
            let call = |method: &'static str, timeout: i32| {
                dbus::invoke(&conn, BLUEZ, &path, DEVICE, method, None, timeout)
            };
            let set = |interface: &'static str, name: &'static str, on: bool| {
                let value = on.to_variant();
                dbus::set_property(
                    &conn,
                    BLUEZ,
                    &path,
                    interface,
                    name,
                    value,
                    ACTION_TIMEOUT_MS,
                )
            };
            let result = match op {
                Op::Power(on) => set(ADAPTER, "Powered", on).await,
                Op::Discoverable(on) => set(ADAPTER, "Discoverable", on).await,
                Op::Pair => {
                    // Trust and connect a newly paired device, as desktop
                    // Bluetooth panels do; "already paired" is fine.
                    let paired = match call("Pair", LONG_TIMEOUT_MS).await {
                        Err(err)
                            if dbus::error_name(&err).as_deref()
                                == Some("org.bluez.Error.AlreadyExists") =>
                        {
                            Ok(())
                        }
                        other => other,
                    };
                    match paired {
                        Ok(()) => {
                            if let Err(err) = set(DEVICE, "Trusted", true).await {
                                eprintln!(
                                    "hyprland-settings: trusting {path}: {}",
                                    dbus::message(&err)
                                );
                            }
                            call("Connect", LONG_TIMEOUT_MS).await
                        }
                        Err(err) => Err(err),
                    }
                }
                Op::CancelPair => call("CancelPairing", ACTION_TIMEOUT_MS).await,
                Op::Connect => call("Connect", LONG_TIMEOUT_MS).await,
                Op::Disconnect => call("Disconnect", ACTION_TIMEOUT_MS).await,
                Op::Trust(on) => set(DEVICE, "Trusted", on).await,
                Op::Forget => match dbus::object_path(&path) {
                    Some(device) => {
                        let args = glib::Variant::tuple_from_iter([device]);
                        dbus::invoke(
                            &conn,
                            BLUEZ,
                            &adapter,
                            ADAPTER,
                            "RemoveDevice",
                            Some(args),
                            ACTION_TIMEOUT_MS,
                        )
                        .await
                    }
                    None => Ok(()),
                },
            };
            state.busy.borrow_mut().remove(&key);
            let failed = result.is_err();
            if failed || op.is_switch() {
                // A switch is insensitive and may show a value that failed:
                // redraw even if the data looks unchanged.
                state.shown.replace(None);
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
                    state.ctx.error(&format!(
                        "Could not {}: {}",
                        op.describe(),
                        dbus::message(&err)
                    ));
                }
            }
            // After a switch change worked, wait for the refresh: the old
            // data would flip the switch back first.
            if failed || !op.is_switch() {
                state.render();
            }
            state.refresh();
        });
    }

    /// A switch was flipped: it stays insensitive until the list is
    /// redrawn from BlueZ, so a flip while the call runs is not lost.
    fn switch_changed(self: &Rc<Self>, switch: &impl IsA<gtk::Widget>, op: Op, path: &str) {
        switch.set_sensitive(false);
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

    fn snapshot(&self) -> Snapshot {
        match &*self.data.borrow() {
            Err(err) if dbus::service_missing(err) => Snapshot::Missing,
            Err(err) => Snapshot::Failed(dbus::message(err)),
            Ok(None) => Snapshot::NoAdapter,
            Ok(Some((adapter, devices))) => {
                let mut busy: Vec<String> = self.busy.borrow().iter().cloned().collect();
                busy.sort();
                Snapshot::Ready {
                    adapter: adapter.clone(),
                    devices: devices.clone(),
                    busy,
                    own_discovery: self.own_discovery.get(),
                    manager: self.manager.get(),
                }
            }
        }
    }

    fn show_status(&self, icon: &str, title: &str, description: &str) {
        for group in self.groups.take() {
            self.page.remove(&group);
        }
        if let Some(stack) = self.stack.upgrade() {
            ui::show_status(&stack, &self.status, Some(icon), title, description);
        }
    }

    fn render(self: &Rc<Self>) {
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
        for group in self.groups.take() {
            self.page.remove(&group);
        }
        let busy = self.busy.borrow().clone();
        let mut groups = vec![self.adapter_group(&adapter, &busy)];
        if adapter.powered {
            let (mut paired, mut nearby): (Vec<Device>, Vec<Device>) =
                devices.into_iter().partition(|d| d.paired);
            paired.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
            nearby.sort_by_key(|d| (!d.named, d.name.to_lowercase()));
            groups.push(self.paired_group(&paired, &busy));
            groups.push(self.nearby_group(&adapter, &nearby, &busy));
        }
        if self.manager.get() {
            groups.push(self.manager_group());
        }
        for group in &groups {
            self.page.add(group);
        }
        self.groups.replace(groups);
        if let Some(stack) = self.stack.upgrade() {
            stack.set_visible_child_name("content");
        }
    }

    fn adapter_group(
        self: &Rc<Self>,
        adapter: &Adapter,
        busy: &HashSet<String>,
    ) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("Bluetooth").build();
        let blocked = adapter.power_state == "off-blocked";
        let subtitle = if blocked {
            "Blocked by rfkill".to_owned()
        } else if adapter.powered {
            format!("{} · {}", adapter.alias, adapter.address)
        } else {
            "Off".to_owned()
        };
        let power = adw::SwitchRow::builder()
            .title("Bluetooth")
            .subtitle(subtitle)
            .use_markup(false)
            .active(adapter.powered)
            .sensitive(!busy.contains(&Op::Power(true).busy_key(&adapter.path)))
            .build();
        let weak = Rc::downgrade(self);
        let path = adapter.path.clone();
        power.connect_active_notify(move |row| {
            if let Some(state) = weak.upgrade() {
                state.switch_changed(row, Op::Power(row.is_active()), &path);
            }
        });
        group.add(&power);

        let visible = adw::SwitchRow::builder()
            .title("Visible to nearby devices")
            .subtitle(format!("Shown as “{}” while this is on", adapter.alias))
            .use_markup(false)
            .active(adapter.discoverable)
            .sensitive(
                adapter.powered && !busy.contains(&Op::Discoverable(true).busy_key(&adapter.path)),
            )
            .build();
        let weak = Rc::downgrade(self);
        let path = adapter.path.clone();
        visible.connect_active_notify(move |row| {
            if let Some(state) = weak.upgrade() {
                state.switch_changed(row, Op::Discoverable(row.is_active()), &path);
            }
        });
        group.add(&visible);
        group
    }

    fn paired_group(
        self: &Rc<Self>,
        devices: &[Device],
        busy: &HashSet<String>,
    ) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder().title("My Devices").build();
        if devices.is_empty() {
            group.set_description(Some("No paired devices yet."));
        }
        for device in devices {
            group.add(&self.device_row(device, busy));
        }
        group
    }

    fn nearby_group(
        self: &Rc<Self>,
        adapter: &Adapter,
        devices: &[Device],
        busy: &HashSet<String>,
    ) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::builder()
            .title("Nearby Devices")
            .build();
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
        group.set_description(Some(match (adapter.discovering, devices.is_empty()) {
            (true, _) => "Searching… Put the device in pairing mode.",
            (false, true) => "Scan to find devices in pairing mode.",
            (false, false) => "Found in the last scan.",
        }));
        for device in devices {
            group.add(&self.device_row(device, busy));
        }
        group
    }

    fn manager_group(self: &Rc<Self>) -> adw::PreferencesGroup {
        let group = adw::PreferencesGroup::new();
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
        group.add(&row);
        group
    }

    fn device_row(self: &Rc<Self>, device: &Device, busy: &HashSet<String>) -> adw::ActionRow {
        let is_busy = |op: Op| busy.contains(&op.busy_key(&device.path));
        let pairing = is_busy(Op::Pair);
        let working =
            pairing || is_busy(Op::Connect) || is_busy(Op::Disconnect) || is_busy(Op::Forget);

        let mut parts: Vec<String> = Vec::new();
        parts.push(
            if pairing {
                "Pairing…"
            } else if is_busy(Op::Connect) {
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

        // Same choice as the Quickshell page.
        let (label, op) = if device.connected {
            ("Disconnect", Op::Disconnect)
        } else if pairing {
            ("Cancel", Op::CancelPair)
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
        let path = device.path.clone();
        trusted.connect_active_notify(move |switch| {
            if let Some(state) = weak.upgrade() {
                state.switch_changed(switch, Op::Trust(switch.is_active()), &path);
            }
        });
        let weak = Rc::downgrade(self);
        let target = device.clone();
        forget.connect_clicked(move |_| {
            popover.popdown();
            if let Some(state) = weak.upgrade() {
                state.forget(&target);
            }
        });
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_keys_are_per_operation_and_object() {
        assert_eq!(
            Op::Pair.busy_key("/org/bluez/hci0/dev_1"),
            "pair:/org/bluez/hci0/dev_1"
        );
        assert_eq!(
            Op::Power(true).busy_key("/a"),
            Op::Power(false).busy_key("/a")
        );
        assert_ne!(Op::Connect.busy_key("/a"), Op::Disconnect.busy_key("/a"));
        assert!(Op::Power(false).is_switch() && Op::Trust(true).is_switch());
        assert!(!Op::Pair.is_switch() && !Op::Forget.is_switch());
    }

    #[test]
    fn snapshots_ignore_nothing_they_show() {
        let adapter = Adapter {
            path: "/org/bluez/hci0".into(),
            alias: "pc".into(),
            address: "00:11".into(),
            powered: true,
            power_state: "on".into(),
            discoverable: false,
            discovering: false,
        };
        let a = Snapshot::Ready {
            adapter: adapter.clone(),
            devices: vec![],
            busy: vec![],
            own_discovery: false,
            manager: true,
        };
        let b = Snapshot::Ready {
            adapter: Adapter {
                discovering: true,
                ..adapter
            },
            devices: vec![],
            busy: vec![],
            own_discovery: false,
            manager: true,
        };
        assert_ne!(a, b);
    }
}
