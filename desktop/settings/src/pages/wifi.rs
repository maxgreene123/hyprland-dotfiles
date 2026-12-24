//! Wi-Fi through iwd on the system bus (`net.connman.iwd`): device power,
//! scan, the ordered network list, connect, disconnect, forget, and an own
//! `net.connman.iwd.Agent` that asks for passwords.
//!
//! While the page is shown, iwd signals trigger a debounced refresh
//! (350 ms) and it re-reads every minute; iwd restarting always refreshes,
//! to register the agent again. Calls never auto-start iwd.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use super::{Ctx, Page};
use crate::dbus::{self, Objects};
use crate::places::{self, Groups, Name, Placed, Places};
use crate::task::Debounce;
use crate::ui;

pub const PAGE: Page = Page {
    id: "wifi",
    title: "Wi-Fi",
    icon: "network-wireless-symbolic",
    keywords: &[
        "forget network",
        "saved networks",
        "wireless",
        "internet",
        "iwd",
        "password",
        "ssid",
    ],
    build,
};

const IWD: &str = "net.connman.iwd";
const DEVICE: &str = "net.connman.iwd.Device";
const STATION: &str = "net.connman.iwd.Station";
const NETWORK: &str = "net.connman.iwd.Network";
const KNOWN_NETWORK: &str = "net.connman.iwd.KnownNetwork";
const AGENT_MANAGER: &str = "net.connman.iwd.AgentManager";
const AGENT_INTERFACE: &str = "net.connman.iwd.Agent";
const AGENT_PATH: &str = "/io/github/maxgreene123/Settings/WifiAgent";
const AGENT_CANCELED: &str = "net.connman.iwd.Agent.Error.Canceled";

const AGENT_XML: &str = r#"<node><interface name="net.connman.iwd.Agent">
<method name="Release"/>
<method name="RequestPassphrase"><arg type="o" direction="in"/><arg type="s" direction="out"/></method>
<method name="RequestPrivateKeyPassphrase"><arg type="o" direction="in"/><arg type="s" direction="out"/></method>
<method name="RequestUserNameAndPassword"><arg type="o" direction="in"/><arg type="s" direction="out"/><arg type="s" direction="out"/></method>
<method name="RequestUserPassword"><arg type="o" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
<method name="Cancel"><arg type="s" direction="in"/></method>
</interface></node>"#;

const REFRESH_DELAY: Duration = Duration::from_millis(350);
const RECONCILE_SECONDS: u32 = 60;
const ACTION_TIMEOUT_MS: i32 = 15_000;
/// Connect waits for the password, 120 seconds at most (iwd then cancels
/// the prompt), and for the association after it.
const CONNECT_TIMEOUT_MS: i32 = 180_000;
/// Networks listed before "Show all".
const SHOWN_NETWORKS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
struct Network {
    path: String,
    name: String,
    /// iwd type: `open`, `psk`, `8021x`, `wep`.
    security: String,
    strength: u8,
    connected: bool,
    /// KnownNetwork object path when the network is saved. A saved network
    /// that no adapter finds has it for `path`, too.
    known: Option<String>,
}

impl Network {
    /// Whether the two are one network, also if only one is in range.
    fn is(&self, other: &Self) -> bool {
        self.path == other.path
            || self.known.as_ref() == Some(&other.path)
            || other.known.as_ref() == Some(&self.path)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Device {
    path: String,
    name: String,
    powered: bool,
    /// It has a station, which finds networks (not as an access point).
    station: bool,
    /// Station state: `connected`, `disconnected`, `connecting`, ...; the
    /// device's mode (`ap`) without a station.
    state: String,
    scanning: bool,
    networks: Vec<Network>,
}

/// iwd reports strength in 100 × dBm; −100 dBm is 0 % and −50 dBm or
/// better is 100 %.
fn signal_percent(strength: i16) -> u8 {
    (2.0 * (f64::from(strength) / 100.0 + 100.0))
        .clamp(0.0, 100.0)
        .round() as u8
}

fn signal_icon(percent: u8) -> &'static str {
    match percent {
        75.. => "network-wireless-signal-excellent-symbolic",
        50.. => "network-wireless-signal-good-symbolic",
        25.. => "network-wireless-signal-ok-symbolic",
        1.. => "network-wireless-signal-weak-symbolic",
        0 => "network-wireless-signal-none-symbolic",
    }
}

fn security_label(kind: &str) -> &str {
    match kind {
        "open" => "Open",
        "psk" => "WPA Personal",
        "8021x" => "Enterprise (802.1X)",
        "wep" => "WEP",
        "" | "unknown" => "Unknown security",
        other => other,
    }
}

fn state_label(device: &Device) -> String {
    if !device.powered {
        return "Off".into();
    }
    match device.state.as_str() {
        "connected" => match device.networks.iter().find(|n| n.connected) {
            Some(network) => format!("Connected to {}", network.name),
            None => "Connected".into(),
        },
        "connecting" => "Connecting…".into(),
        "disconnecting" => "Disconnecting…".into(),
        "roaming" => "Roaming…".into(),
        "disconnected" | "station" => "Not connected".into(),
        "ap" => "Access point".into(),
        other => other.to_owned(),
    }
}

/// Whether iwd takes `text` as the password of a WPA network, WPA3 too.
fn is_passphrase(text: &str) -> bool {
    (8..=63).contains(&text.len()) && text.bytes().all(|byte| (b' '..=b'~').contains(&byte))
}

/// Interfaces that are up, from /sys/class/net. Blocking.
fn active_links() -> Vec<String> {
    let mut links: Vec<String> = std::fs::read_dir("/sys/class/net")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() != "lo")
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("operstate"))
                .is_ok_and(|state| state.trim() == "up")
        })
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    links.sort();
    links
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Scan,
    Connect,
    Disconnect,
    Forget,
    Power(bool),
}

impl Op {
    /// The interface the target object must still have.
    fn interface(self) -> &'static str {
        match self {
            Op::Scan | Op::Disconnect => STATION,
            Op::Connect => NETWORK,
            Op::Forget => KNOWN_NETWORK,
            Op::Power(_) => DEVICE,
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Op::Scan => "scan",
            Op::Connect => "connect",
            Op::Disconnect => "disconnect",
            Op::Forget => "forget the network",
            Op::Power(true) => "turn Wi-Fi on",
            Op::Power(false) => "turn Wi-Fi off",
        }
    }

    fn busy_key(self, path: &str) -> String {
        let kind = match self {
            Op::Scan => "scan",
            Op::Connect => "connect",
            Op::Disconnect => "disconnect",
            Op::Forget => "forget",
            Op::Power(_) => "power",
        };
        format!("{kind}:{path}")
    }
}

/// What failed and, for a password that iwd refused, what to do: iwd itself
/// says "Operation failed" or "Argument format is invalid". It asks for the
/// password again at the next try.
fn failure(op: Op, network: Option<&Network>, err: &glib::Error) -> String {
    let what = match network {
        Some(network) if op == Op::Connect => format!("connect to {}", network.name),
        _ => op.describe().to_owned(),
    };
    let password = op == Op::Connect && network.is_some_and(|n| n.security == "psk");
    let why = match dbus::error_name(err).as_deref() {
        Some("net.connman.iwd.InvalidFormat") if password => {
            "the password has 8 to 63 characters, none of them accented".to_owned()
        }
        Some("net.connman.iwd.Failed") if password => {
            "check the password, or move closer if the signal is weak".to_owned()
        }
        _ => dbus::message(err),
    };
    format!("Could not {what}: {why}")
}

/// A password request from iwd waiting for the user.
struct Prompt {
    id: u64,
    invocation: gio::DBusMethodInvocation,
    username: bool,
    dialog: adw::AlertDialog,
}

struct State {
    ctx: Rc<Ctx>,
    /// Weak: the stack's map handler owns this state.
    stack: glib::WeakRef<gtk::Stack>,
    status: adw::StatusPage,
    page: adw::PreferencesPage,
    groups: Rc<Groups>,
    places: Places<Network>,
    conn: RefCell<Option<gio::DBusConnection>>,
    subscriptions: RefCell<Vec<gio::SignalSubscription>>,
    /// Our exported agent object.
    agent: RefCell<Option<gio::RegistrationId>>,
    /// The iwd AgentManager the agent is registered with.
    agent_manager: RefCell<Option<String>>,
    agent_error: RefCell<Option<String>>,
    objects: RefCell<Objects>,
    devices: RefCell<Vec<Device>>,
    /// The last read failed, and the page says so.
    unavailable: Cell<bool>,
    links: RefCell<Vec<String>>,
    prompt: RefCell<Option<Prompt>>,
    prompt_id: Cell<u64>,
    debounce: Debounce,
    reads: ui::Reads,
    refreshing: Cell<bool>,
    again: Cell<bool>,
    /// Devices whose full network list is shown.
    expanded: RefCell<HashSet<String>>,
    /// Calls in flight, as `Op::busy_key`.
    busy: RefCell<HashSet<String>>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    build_state(ctx).1.upcast()
}

fn build_state(ctx: &Rc<Ctx>) -> (Rc<State>, gtk::Stack) {
    let page = adw::PreferencesPage::new();
    let (stack, status) = ui::status_stack(&page, PAGE.icon, "Wi-Fi", Some("Loading…"));

    let state = Rc::new(State {
        ctx: ctx.clone(),
        stack: stack.downgrade(),
        status,
        groups: Rc::new(Groups::new(&page)),
        places: Places::default(),
        page,
        conn: RefCell::default(),
        subscriptions: RefCell::default(),
        agent: RefCell::default(),
        agent_manager: RefCell::default(),
        agent_error: RefCell::default(),
        objects: RefCell::default(),
        devices: RefCell::default(),
        unavailable: Cell::new(false),
        links: RefCell::default(),
        prompt: RefCell::default(),
        prompt_id: Cell::new(0),
        debounce: Debounce::default(),
        reads: ui::Reads::default(),
        refreshing: Cell::new(false),
        again: Cell::new(false),
        expanded: RefCell::default(),
        busy: RefCell::default(),
    });

    // Re-read every minute, only while the page is on screen.
    let weak = Rc::downgrade(&state);
    glib::timeout_add_seconds_local(RECONCILE_SECONDS, move || match weak.upgrade() {
        Some(state) => {
            if state.shown() {
                state.refresh();
            }
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    // Closing the window ends the agent. Not the page's own unrealize: the
    // split view moves (unrealizes) its content whenever it collapses or
    // expands, which would cancel an open password prompt.
    if let Some(window) = ctx.window() {
        let weak = Rc::downgrade(&state);
        window.connect_unrealize(move |_| {
            if let Some(state) = weak.upgrade() {
                state.shutdown();
            }
        });
    }
    // Refresh whenever the page is shown; the handler owns the state.
    let visited = state.clone();
    let visit = move || {
        visited.places.clear();
        visited.refresh();
    };
    ui::on_visit(&stack, visit, || {});
    (state, stack)
}

impl State {
    /// The page is on screen.
    fn shown(&self) -> bool {
        self.stack
            .upgrade()
            .is_some_and(|stack| ui::on_screen(&stack))
    }

    /// Requests a refresh soon; requests within the delay are merged.
    fn changed(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.debounce.schedule(REFRESH_DELAY, move || {
            if let Some(state) = weak.upgrade() {
                state.refresh();
            }
        });
    }

    /// iwd started, stopped or restarted: its agent list is gone.
    fn owner_changed(self: &Rc<Self>) {
        self.agent_manager.replace(None);
        self.cancel_prompt("Wireless service restarted.");
        self.changed();
    }

    fn shutdown(&self) {
        self.cancel_prompt("Settings closed.");
        let conn = self.conn.borrow().clone();
        let manager = self.agent_manager.take();
        if let (Some(conn), Some(manager)) = (conn.clone(), manager)
            && let Some(path) = dbus::object_path(AGENT_PATH)
        {
            glib::spawn_future_local(async move {
                let args = glib::Variant::tuple_from_iter([path]);
                let _ = dbus::invoke(
                    &conn,
                    IWD,
                    &manager,
                    AGENT_MANAGER,
                    "UnregisterAgent",
                    Some(args),
                    dbus::READ_TIMEOUT_MS,
                )
                .await;
            });
        }
        if let (Some(conn), Some(id)) = (conn, self.agent.take()) {
            let _ = conn.unregister_object(id);
        }
    }

    fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.again.set(true);
            return;
        }
        let state = self.clone();
        let read = self.reads.start();
        glib::spawn_future_local(async move {
            let result = state.load().await;
            let links = gio::spawn_blocking(active_links).await.unwrap_or_default();
            if state.reads.is_newest(read) {
                state.links.replace(links);
                state.unavailable.set(result.is_err());
                match result {
                    Ok(devices) => {
                        state.devices.replace(devices);
                        state.render();
                    }
                    Err(err) => {
                        state.objects.replace(Objects::new());
                        state.devices.replace(Vec::new());
                        state.show_unavailable(&err);
                    }
                }
            }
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
            IWD,
            move || {
                // A hidden page refreshes when it is shown again.
                if let Some(state) = on_signal.upgrade()
                    && state.shown()
                {
                    state.changed();
                }
            },
            move || {
                if let Some(state) = on_owner.upgrade() {
                    state.owner_changed();
                }
            },
        );
        self.subscriptions.replace(subscriptions.into());
        self.export_agent(&conn);
        self.conn.replace(Some(conn.clone()));
        Ok(conn)
    }

    /// Reads devices and networks.
    async fn load(self: &Rc<Self>) -> Result<Vec<Device>, glib::Error> {
        let conn = self.connection().await?;
        let objects = dbus::managed_objects(&conn, IWD).await?;
        self.register_agent(&conn, &objects).await;
        let mut devices = Vec::new();
        for (path, interfaces) in &objects {
            let Some(device) = interfaces.get(DEVICE) else {
                continue;
            };
            let station = interfaces.get(STATION);
            let powered = dbus::prop_bool(device, "Powered");
            let mut networks = Vec::new();
            if powered && station.is_some() {
                let ordered = dbus::call(
                    &conn,
                    IWD,
                    path,
                    STATION,
                    "GetOrderedNetworks",
                    None,
                    Some("(a(on))"),
                    dbus::READ_TIMEOUT_MS,
                )
                .await;
                if let Ok(reply) = ordered {
                    for entry in reply.child_value(0).iter() {
                        let Some(net_path) = entry.child_value(0).str().map(str::to_owned) else {
                            continue;
                        };
                        let strength = entry.child_value(1).get::<i16>().unwrap_or(i16::MIN);
                        let props = objects.get(&net_path).and_then(|i| i.get(NETWORK));
                        let prop = |key: &str| props.and_then(|p| dbus::prop_str(p, key));
                        networks.push(Network {
                            name: prop("Name").unwrap_or_else(|| "Wi-Fi network".into()),
                            security: prop("Type").unwrap_or_else(|| "unknown".into()),
                            strength: signal_percent(strength),
                            connected: props.is_some_and(|p| dbus::prop_bool(p, "Connected")),
                            known: prop("KnownNetwork").filter(|k| k.len() > 1),
                            path: net_path,
                        });
                    }
                }
            }
            devices.push(Device {
                path: path.clone(),
                name: dbus::prop_str(device, "Name").unwrap_or_else(|| "Wi-Fi".into()),
                powered,
                station: station.is_some(),
                state: station
                    .and_then(|s| dbus::prop_str(s, "State"))
                    .or_else(|| dbus::prop_str(device, "Mode"))
                    .unwrap_or_else(|| "disconnected".into()),
                scanning: station.is_some_and(|s| dbus::prop_bool(s, "Scanning")),
                networks,
            });
        }
        self.objects.replace(objects);
        Ok(devices)
    }

    // ---- agent ----------------------------------------------------------

    fn export_agent(self: &Rc<Self>, conn: &gio::DBusConnection) {
        let info = gio::DBusNodeInfo::for_xml(AGENT_XML)
            .ok()
            .and_then(|node| node.lookup_interface(AGENT_INTERFACE));
        let Some(info) = info else {
            self.agent_error
                .replace(Some("the agent interface did not parse".into()));
            return;
        };
        let weak = Rc::downgrade(self);
        let result = conn
            .register_object(AGENT_PATH, &info)
            .method_call(
                move |_, sender, _, _, method, params, invocation| match weak.upgrade() {
                    Some(state) => {
                        state.agent_call(sender.map(str::to_owned), method, params, invocation)
                    }
                    None => invocation.return_dbus_error(AGENT_CANCELED, "Settings closed."),
                },
            )
            .build();
        match result {
            Ok(id) => {
                self.agent.replace(Some(id));
            }
            Err(err) => {
                eprintln!("hyprland-settings: Wi-Fi agent: {err}");
                self.agent_error.replace(Some(err.message().to_owned()));
            }
        }
    }

    /// Registers the agent with iwd's AgentManager once per iwd instance.
    async fn register_agent(&self, conn: &gio::DBusConnection, objects: &Objects) {
        if self.agent.borrow().is_none() {
            return;
        }
        let Some(manager) = objects
            .iter()
            .find(|(_, interfaces)| interfaces.contains_key(AGENT_MANAGER))
            .map(|(path, _)| path.clone())
        else {
            return;
        };
        if self.agent_manager.borrow().as_deref() == Some(manager.as_str()) {
            return;
        }
        let Some(path) = dbus::object_path(AGENT_PATH) else {
            return;
        };
        let args = glib::Variant::tuple_from_iter([path]);
        let result = dbus::invoke(
            conn,
            IWD,
            &manager,
            AGENT_MANAGER,
            "RegisterAgent",
            Some(args),
            dbus::READ_TIMEOUT_MS,
        )
        .await;
        match result {
            Err(err)
                if dbus::error_name(&err).as_deref() != Some("net.connman.iwd.AlreadyExists") =>
            {
                let text = dbus::message(&err);
                if self.agent_error.borrow().as_deref() != Some(text.as_str()) {
                    eprintln!("hyprland-settings: registering the Wi-Fi agent: {text}");
                }
                self.agent_error.replace(Some(text));
            }
            _ => {
                self.agent_manager.replace(Some(manager));
                self.agent_error.replace(None);
            }
        }
    }

    fn agent_call(
        self: &Rc<Self>,
        sender: Option<String>,
        method: &str,
        params: glib::Variant,
        invocation: gio::DBusMethodInvocation,
    ) {
        let method = method.to_owned();
        let state = self.clone();
        glib::spawn_future_local(async move {
            // Only the iwd owner may request credentials from this exported object.
            let conn = state.conn.borrow().clone();
            let owner = match conn {
                Some(conn) => dbus::name_owner(&conn, IWD).await,
                None => None,
            };
            if owner.is_none() || owner != sender {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.AccessDenied",
                    "Not the wireless service.",
                );
                return;
            }
            match method.as_str() {
                "Cancel" | "Release" => {
                    state.cancel_prompt("Connection canceled.");
                    invocation.return_value(None);
                }
                "RequestPassphrase"
                | "RequestPrivateKeyPassphrase"
                | "RequestUserPassword"
                | "RequestUserNameAndPassword" => {
                    state.cancel_prompt("Connection canceled.");
                    let arg = |i: usize| {
                        params
                            .try_child_value(i)
                            .and_then(|v| v.str().map(str::to_owned))
                            .unwrap_or_default()
                    };
                    let user = (method == "RequestUserPassword").then(|| arg(1));
                    state.ask(invocation, &method, &arg(0), user);
                }
                _ => invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.UnknownMethod",
                    "Unsupported request.",
                ),
            }
        });
    }

    /// Shows the password dialog for a pending request.
    fn ask(
        self: &Rc<Self>,
        invocation: gio::DBusMethodInvocation,
        method: &str,
        network: &str,
        user: Option<String>,
    ) {
        let id = self.prompt_id.get() + 1;
        self.prompt_id.set(id);
        let name = self
            .objects
            .borrow()
            .get(network)
            .and_then(|interfaces| interfaces.get(NETWORK))
            .and_then(|props| dbus::prop_str(props, "Name"))
            .unwrap_or_else(|| "Wi-Fi network".into());
        let username = method == "RequestUserNameAndPassword";
        let private_key = method == "RequestPrivateKeyPassphrase";
        let wpa = method == "RequestPassphrase";
        let body = match (method, user) {
            ("RequestUserPassword", Some(user)) if !user.is_empty() => {
                format!("Enter the password for {user}.")
            }
            _ if username => "Enter your username and password for this network.".into(),
            _ if private_key => "Enter the passphrase of your private key.".into(),
            _ if wpa => "Enter the password for this network. It has 8 to 63 characters, none \
                         of them accented."
                .into(),
            _ => "Enter the password for this network.".into(),
        };
        let dialog = adw::AlertDialog::new(Some(&format!("Connect to {name}")), Some(&body));
        let fields = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        fields.add_css_class("boxed-list");
        let user_row = username.then(|| adw::EntryRow::builder().title("Username").build());
        if let Some(row) = &user_row {
            fields.append(row);
        }
        let password_row = adw::PasswordEntryRow::builder()
            .title(if private_key {
                "Passphrase"
            } else {
                "Password"
            })
            .activates_default(true)
            .build();
        fields.append(&password_row);
        dialog.set_extra_child(Some(&fields));
        dialog.add_responses(&[("cancel", "Cancel"), ("connect", "Connect")]);
        dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("connect"));
        dialog.set_close_response("cancel");
        dialog.set_response_enabled("connect", false);
        {
            let dialog = dialog.downgrade();
            password_row.connect_changed(move |row| {
                if let Some(dialog) = dialog.upgrade() {
                    let text = row.text();
                    let valid = if wpa {
                        is_passphrase(&text)
                    } else {
                        !text.is_empty()
                    };
                    dialog.set_response_enabled("connect", valid);
                }
            });
        }
        ui::keep_place_behind(&dialog, &self.page);
        {
            let weak = Rc::downgrade(self);
            let password_row = password_row.clone();
            let user_row = user_row.clone();
            dialog.connect_response(None, move |_, response| {
                let username = user_row
                    .as_ref()
                    .map(|row| row.text().to_string())
                    .unwrap_or_default();
                let password = password_row.text().to_string();
                password_row.set_text("");
                if let Some(state) = weak.upgrade() {
                    state.answer(id, response == "connect", username, password);
                }
            });
        }
        self.prompt.replace(Some(Prompt {
            id,
            invocation,
            username,
            dialog: dialog.clone(),
        }));
        dialog.present(self.stack.upgrade().as_ref());
        match &user_row {
            Some(row) => dialog.set_focus(Some(row)),
            None => dialog.set_focus(Some(&password_row)),
        }
    }

    /// Answers the request `id` unless it expired (iwd canceled it or a
    /// newer request replaced it).
    fn answer(&self, id: u64, accept: bool, username: String, password: String) {
        let prompt = {
            let mut slot = self.prompt.borrow_mut();
            if slot.as_ref().is_some_and(|p| p.id == id) {
                slot.take()
            } else {
                None
            }
        };
        let Some(prompt) = prompt else { return };
        if !accept {
            prompt
                .invocation
                .return_dbus_error(AGENT_CANCELED, "Connection canceled.");
            return;
        }
        let value = if prompt.username {
            (username, password).to_variant()
        } else {
            (password,).to_variant()
        };
        prompt.invocation.return_value(Some(&value));
    }

    fn cancel_prompt(&self, message: &str) {
        let prompt = self.prompt.borrow_mut().take();
        if let Some(prompt) = prompt {
            prompt.invocation.return_dbus_error(AGENT_CANCELED, message);
            prompt.dialog.force_close();
        }
    }

    // ---- actions --------------------------------------------------------

    /// Runs an iwd method: the object must still have the interface; the
    /// page refreshes afterwards.
    fn action(self: &Rc<Self>, op: Op, path: &str) {
        let present = self
            .objects
            .borrow()
            .get(path)
            .is_some_and(|interfaces| interfaces.contains_key(op.interface()));
        let conn = self.conn.borrow().clone();
        let Some(conn) = conn.filter(|_| present) else {
            self.ctx.error("Network or device is no longer available.");
            self.render(); // a flipped power switch shows the real value again
            self.changed();
            return;
        };
        let key = op.busy_key(path);
        if !self.busy.borrow_mut().insert(key.clone()) {
            return; // the running call decides
        }
        if op == Op::Scan {
            self.places.clear();
        }
        self.render(); // spinner / insensitive button
        let network = {
            let devices = self.devices.borrow();
            let mut networks = devices.iter().flat_map(|device| &device.networks);
            networks.find(|network| network.path == path).cloned()
        };
        let state = self.clone();
        let path = path.to_owned();
        glib::spawn_future_local(async move {
            let call = |interface: &'static str, method: &'static str, timeout: i32| {
                dbus::invoke(&conn, IWD, &path, interface, method, None, timeout)
            };
            let result = match op {
                Op::Power(on) => {
                    let value = on.to_variant();
                    dbus::set_property(
                        &conn,
                        IWD,
                        &path,
                        DEVICE,
                        "Powered",
                        value,
                        ACTION_TIMEOUT_MS,
                    )
                    .await
                }
                Op::Scan => call(STATION, "Scan", ACTION_TIMEOUT_MS).await,
                Op::Connect => call(NETWORK, "Connect", CONNECT_TIMEOUT_MS).await,
                Op::Disconnect => call(STATION, "Disconnect", ACTION_TIMEOUT_MS).await,
                Op::Forget => call(KNOWN_NETWORK, "Forget", ACTION_TIMEOUT_MS).await,
            };
            state.busy.borrow_mut().remove(&key);
            let failed = result.is_err();
            if op == Op::Forget && !failed {
                state.places.remove(|network| network.path == path);
            }
            if let Err(err) = result {
                match dbus::error_name(&err).as_deref() {
                    Some("net.connman.iwd.Aborted") if op == Op::Connect => {
                        state.ctx.toast("Connection canceled")
                    }
                    _ => state.ctx.error(&failure(op, network.as_ref(), &err)),
                }
            }
            if failed {
                state.render();
                state.changed();
            } else {
                // Redraw from iwd's new state: the old data would flip a
                // switch back first, or show a new connection as not there. So
                // would what is being read now.
                state.reads.start();
                state.refresh();
            }
        });
    }

    fn forget(self: &Rc<Self>, network: &Network) {
        let Some(known) = network.known.clone() else {
            return;
        };
        let weak = Rc::downgrade(self);
        ui::confirm(
            &self.page,
            &format!("Forget “{}”?", network.name),
            "The saved password is deleted. You will need it to connect again.",
            "Forget",
            move || {
                if let Some(state) = weak.upgrade() {
                    state.action(Op::Forget, &known);
                }
            },
        );
    }

    // ---- view -----------------------------------------------------------

    fn show_status(&self, icon: &str, title: &str, description: &str) {
        self.groups.clear();
        if let Some(stack) = self.stack.upgrade() {
            ui::show_status(&stack, &self.status, Some(icon), title, description);
        }
    }

    fn show_unavailable(&self, err: &glib::Error) {
        if dbus::service_missing(err) {
            self.show_status(
                "network-wireless-disabled-symbolic",
                "Wi-Fi service (iwd) is not running",
                "This page manages Wi-Fi through iwd. Start it with \
                 “systemctl enable --now iwd”; the page updates when it appears.",
            );
        } else {
            self.show_status(
                "network-wireless-disabled-symbolic",
                "Wi-Fi unavailable",
                &dbus::message(err),
            );
        }
    }

    fn render(self: &Rc<Self>) {
        if self.unavailable.get() {
            return; // a call that ended late; there is nothing to list
        }
        let devices = self.devices.borrow().clone();
        // A power switch already shows the new value and is insensitive (see
        // `power_row`): a redraw before iwd answers would flip it back.
        let switching = |device: &Device| {
            let key = Op::Power(true).busy_key(&device.path);
            self.busy.borrow().contains(&key)
        };
        if devices.iter().any(switching) {
            return;
        }
        if devices.is_empty() {
            self.show_status(
                "network-wireless-disabled-symbolic",
                "No Wi-Fi adapter",
                "iwd is running but reports no wireless device.",
            );
            return;
        }
        if self.groups.is_pressed() {
            return self.render_when_free();
        }
        let single = devices.len() == 1;
        // Each device has a group for its switch, and one for its networks
        // when it can find some. The saved networks come last.
        let mut names = Vec::new();
        let mut switches = Vec::new();
        let mut lists = Vec::new();
        let mut networks = Vec::new();
        for device in &devices {
            switches.push((names.len(), device));
            names.push(Name::Fixed(device.path.clone()));
            if device.powered && device.station {
                let mut found = device.networks.clone();
                found.sort_by_key(|n| !n.connected); // stable: iwd's order otherwise
                networks.extend(found.into_iter().map(|n| Placed::new(names.len(), n)));
                lists.push((names.len(), device));
                names.push(Name::List(device.path.clone()));
            }
        }
        let saved = names.len();
        if !lists.is_empty() {
            let known = self.out_of_range().into_iter();
            networks.extend(known.map(|n| Placed::new(saved, n)));
            names.push(Name::List("saved".into()));
        }
        let used = self.groups.used(&names);
        let limit = |group| {
            let device = lists.iter().find(|(index, _)| *index == group);
            match device.is_some_and(|(_, device)| !self.is_expanded(device)) {
                true => SHOWN_NETWORKS,
                false => usize::MAX,
            }
        };
        let (networks, sorted) = self.places.arrange(networks, used, limit, Network::is);

        let busy = self.busy.borrow().clone();
        ui::keep_place_in_list(&self.page, || {
            let groups = self.groups.named(&names);
            let mut rows: Vec<(adw::PreferencesGroup, gtk::Widget)> = Vec::new();
            for (index, device) in switches {
                self.describe_device(&groups[index], device, single, index == 0);
                let row = self.power_row(device);
                rows.push((groups[index].clone(), row.upcast()));
            }
            for (index, device) in &lists {
                self.describe_networks(&groups[*index], device, single, &busy);
            }
            if let Some(group) = groups.get(saved) {
                group.set_title("Saved Networks");
                group.set_description(Some("Not found in the last scan"));
                group.set_visible(networks.iter().any(|row| row.group == saved));
            }
            for Placed { group, item, gone } in &networks {
                let found = |device: &&Device| device.networks.iter().any(|n| n.path == item.path);
                let row = match devices.iter().find(found) {
                    _ if *gone => places::gone_row(&item.name),
                    Some(device) => self.network_row(device, item, &busy),
                    None => self.saved_row(item, *group == saved),
                };
                rows.push((groups[*group].clone(), row.upcast()));
            }
            for (index, device) in &lists {
                if device.networks.len() > SHOWN_NETWORKS {
                    let row = self.show_all_row(device);
                    rows.push((groups[*index].clone(), row.upcast()));
                }
            }
            self.groups.show(rows);
        });
        if !sorted {
            self.render_when_free();
        }
        if let Some(stack) = self.stack.upgrade() {
            stack.set_visible_child_name("content");
        }
    }

    /// Redraws once nobody is on the networks: the list is sorted then.
    fn render_when_free(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.groups.when_free(move || {
            if let Some(state) = weak.upgrade() {
                state.render();
            }
        });
    }

    fn is_expanded(&self, device: &Device) -> bool {
        self.expanded.borrow().contains(&device.path)
    }

    fn describe_device(
        &self,
        group: &adw::PreferencesGroup,
        device: &Device,
        single: bool,
        first: bool,
    ) {
        let title = if single {
            "Wi-Fi".to_owned()
        } else {
            format!("Wi-Fi ({})", device.name)
        };
        group.set_title(&glib::markup_escape_text(&title));
        if first {
            let links = self.links.borrow();
            let mut lines = vec![if links.is_empty() {
                "No active network link".to_owned()
            } else {
                format!("Active links: {}", links.join(", "))
            }];
            if let Some(err) = self.agent_error.borrow().as_ref() {
                lines.push(format!("Password prompts are unavailable: {err}"));
            }
            group.set_description(Some(&glib::markup_escape_text(&lines.join("\n"))));
        }
    }

    fn power_row(self: &Rc<Self>, device: &Device) -> adw::SwitchRow {
        let power = adw::SwitchRow::builder().active(device.powered).build();
        ui::set_plain_text(
            &power,
            "Wi-Fi",
            &format!("{} · {}", device.name, state_label(device)),
        );
        let weak = Rc::downgrade(self);
        let path = device.path.clone();
        power.connect_active_notify(move |row| {
            if let Some(state) = weak.upgrade() {
                // Insensitive until redrawn from iwd, so a flip while the
                // call runs is not lost.
                ui::lock(row);
                state.action(Op::Power(row.is_active()), &path);
            }
        });
        power
    }

    /// The title of a list of networks, the button that scans, and what it
    /// says when it is empty.
    fn describe_networks(
        self: &Rc<Self>,
        group: &adw::PreferencesGroup,
        device: &Device,
        single: bool,
        busy: &HashSet<String>,
    ) {
        let title = if single {
            "Networks".to_owned()
        } else {
            format!("Networks on {}", device.name)
        };
        group.set_title(&glib::markup_escape_text(&title));
        let scanning = device.scanning || busy.contains(&Op::Scan.busy_key(&device.path));
        let header = gtk::Box::builder()
            .spacing(6)
            .valign(gtk::Align::Center)
            .build();
        if scanning {
            header.append(&adw::Spinner::new());
        }
        let scan = gtk::Button::builder()
            .label(if scanning { "Scanning…" } else { "Scan" })
            .sensitive(!scanning)
            .build();
        scan.add_css_class("flat");
        let weak = Rc::downgrade(self);
        let path = device.path.clone();
        scan.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.action(Op::Scan, &path);
            }
        });
        header.append(&scan);
        group.set_header_suffix(Some(&header));
        group.set_description(match (device.networks.is_empty(), scanning) {
            (false, _) => None,
            (true, true) => Some("Looking for networks…"),
            (true, false) => Some("No networks found. Scan to look again."),
        });
    }

    fn show_all_row(self: &Rc<Self>, device: &Device) -> adw::ButtonRow {
        let toggle = adw::ButtonRow::builder()
            .title(if self.is_expanded(device) {
                "Show fewer networks".to_owned()
            } else {
                format!("Show all {} networks", device.networks.len())
            })
            .build();
        let weak = Rc::downgrade(self);
        let path = device.path.clone();
        toggle.connect_activated(move |toggle| {
            let Some(state) = weak.upgrade() else { return };
            let is_fewer = state.expanded.borrow_mut().remove(&path);
            if !is_fewer {
                state.expanded.borrow_mut().insert(path.clone());
            }
            let group = toggle.ancestor(adw::PreferencesGroup::static_type());
            state.render();
            // With more networks the focus goes to the first new one. With
            // fewer it stays on the button, which is in another place.
            let toggles = group.filter(|_| is_fewer);
            if let Some(toggle) = toggles.iter().flat_map(ui::find::<adw::ButtonRow>).next() {
                ui::focus_new(toggle.upcast_ref());
            }
        });
        toggle
    }

    fn network_row(
        self: &Rc<Self>,
        device: &Device,
        network: &Network,
        busy: &HashSet<String>,
    ) -> adw::ActionRow {
        let connecting = busy.contains(&Op::Connect.busy_key(&network.path));
        let disconnecting = busy.contains(&Op::Disconnect.busy_key(&device.path));
        let unusable = match network.security.as_str() {
            "wep" => Some("not supported by iwd"),
            // Enterprise networks need a provisioning file; iwd cannot ask
            // for everything they need.
            "8021x" if network.known.is_none() => Some("set it up with iwctl first"),
            _ => None,
        };

        let mut parts: Vec<String> = Vec::new();
        if network.connected {
            parts.push("Connected".into());
        } else if connecting {
            parts.push("Connecting…".into());
        } else if network.known.is_some() {
            parts.push("Saved".into());
        }
        parts.push(security_label(&network.security).into());
        parts.push(format!("{}%", network.strength));
        parts.extend(unusable.map(str::to_owned));
        let row = adw::ActionRow::builder()
            .title(&network.name)
            .subtitle(parts.join(" · "))
            .use_markup(false)
            .build();

        let signal = gtk::Image::from_icon_name(signal_icon(network.strength));
        signal.update_property(&[gtk::accessible::Property::Label(&format!(
            "Signal {}%",
            network.strength
        ))]);
        row.add_prefix(&signal);

        if network.security != "open" {
            let lock = gtk::Image::from_icon_name("network-wireless-encrypted-symbolic");
            lock.set_tooltip_text(Some(security_label(&network.security)));
            lock.add_css_class("dim-label");
            row.add_suffix(&lock);
        }
        if connecting || (network.connected && disconnecting) {
            row.add_suffix(&adw::Spinner::new());
        }
        if network.connected {
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            check.set_tooltip_text(Some("Connected"));
            row.add_suffix(&check);
            let disconnect = gtk::Button::builder()
                .label("Disconnect")
                .valign(gtk::Align::Center)
                .sensitive(!disconnecting)
                .build();
            let weak = Rc::downgrade(self);
            let path = device.path.clone();
            disconnect.connect_clicked(move |_| {
                if let Some(state) = weak.upgrade() {
                    state.action(Op::Disconnect, &path);
                }
            });
            row.add_suffix(&disconnect);
        }
        if network.known.is_some() {
            row.add_suffix(&self.forget_button(network));
        }

        row.set_sensitive(unusable.is_none());
        if !network.connected && !connecting && unusable.is_none() {
            row.set_activatable(true);
            let weak = Rc::downgrade(self);
            let path = network.path.clone();
            row.connect_activated(move |_| {
                if let Some(state) = weak.upgrade() {
                    state.action(Op::Connect, &path);
                }
            });
        }
        row
    }

    fn forget_button(self: &Rc<Self>, network: &Network) -> gtk::Button {
        let forget = ui::icon_button("user-trash-symbolic", "Forget network", "Forget network");
        let weak = Rc::downgrade(self);
        let target = network.clone();
        forget.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.forget(&target);
            }
        });
        forget
    }

    /// The saved networks that no adapter finds now.
    fn out_of_range(&self) -> Vec<Network> {
        let objects = self.objects.borrow();
        let found: HashSet<String> = objects
            .values()
            .filter_map(|interfaces| dbus::prop_str(interfaces.get(NETWORK)?, "KnownNetwork"))
            .collect();
        let mut networks: Vec<Network> = objects
            .iter()
            .filter(|(path, _)| !found.contains(*path))
            .filter_map(|(path, interfaces)| {
                let props = interfaces.get(KNOWN_NETWORK)?;
                Some(Network {
                    path: path.clone(),
                    name: dbus::prop_str(props, "Name")?,
                    security: dbus::prop_str(props, "Type").unwrap_or_default(),
                    strength: 0,
                    connected: false,
                    known: Some(path.clone()),
                })
            })
            .collect();
        networks.sort_by_key(|network| network.name.to_lowercase());
        networks
    }

    /// A saved network that is not in range can only be forgotten.
    fn saved_row(self: &Rc<Self>, network: &Network, in_saved_group: bool) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        let security = security_label(&network.security);
        let text = if in_saved_group {
            security.to_owned()
        } else {
            format!("Saved · {security} · Not in range")
        };
        ui::set_plain_text(&row, &network.name, &text);
        row.add_prefix(&gtk::Image::from_icon_name(signal_icon(network.strength)));
        row.add_suffix(&self.forget_button(network));
        row
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use super::super::testing::{self, Bus, find, wait};
    use super::*;

    /// The agent's answer to `method`, once there is one.
    type Answer = Rc<RefCell<Option<Result<glib::Variant, String>>>>;

    fn request(from: &gio::DBusConnection, agent: &str, method: &str, args: &str) -> Answer {
        let answer = Answer::default();
        let slot = answer.clone();
        from.call(
            Some(agent),
            AGENT_PATH,
            AGENT_INTERFACE,
            method,
            Some(&glib::Variant::parse(None, args).unwrap()),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
            move |result| {
                let result = result.map_err(|err| dbus::error_name(&err).unwrap_or_default());
                slot.replace(Some(result));
            },
        );
        answer
    }

    /// What the iwd of a test finds with its adapter `wlan0`, and the calls it
    /// got.
    #[derive(Default)]
    struct Air {
        no_adapter: bool,
        off: bool,
        /// Name, type, strength and whether it is connected, in iwd's order.
        networks: Vec<(String, &'static str, i16, bool)>,
        saved: Vec<String>,
        forgotten: Vec<String>,
        calls: Vec<String>,
        /// The error of the next call that changes something.
        error: Option<(&'static str, &'static str)>,
        /// How long a call that changes something, and a read, take.
        call_time: Duration,
        read_time: Duration,
    }

    /// An iwd, and what it finds.
    struct Iwd(gio::DBusConnection, Arc<Mutex<Air>>);

    impl Iwd {
        fn start(air: Air) -> Self {
            let air = Arc::new(Mutex::new(air));
            let state = air.clone();
            let conn = Bus::serve(IWD, move |message| Self::answer(&state, message));
            Self(conn, air)
        }

        fn answer(
            air: &Mutex<Air>,
            message: &gio::DBusMessage,
        ) -> Result<Option<glib::Variant>, (&'static str, &'static str)> {
            let path = message.path().unwrap_or_default().to_string();
            let member = message.member().unwrap_or_default();
            match member.as_str() {
                "GetManagedObjects" => {
                    let (text, time) = {
                        let air = air.lock().unwrap();
                        (air.objects(), air.read_time)
                    };
                    std::thread::sleep(time);
                    return Ok(Bus::objects(&text));
                }
                "GetOrderedNetworks" => {
                    let air = air.lock().unwrap();
                    let networks = air.networks.iter();
                    let networks: Vec<_> = networks
                        .map(|(name, _, strength, _)| {
                            format!("(objectpath '/w/{}', int16 {strength})", path_of(name))
                        })
                        .collect();
                    let networks = format!("(@a(on) [{}],)", networks.join(", "));
                    return Ok(Some(glib::Variant::parse(None, &networks).unwrap()));
                }
                "RegisterAgent" => return Ok(None),
                _ => {}
            }
            let time = {
                let mut air = air.lock().unwrap();
                air.calls.push(format!("{member} {path}"));
                air.call_time
            };
            std::thread::sleep(time);
            let mut air = air.lock().unwrap();
            if let Some(error) = air.error.take() {
                return Err(error);
            }
            let of = |name: &str| path.ends_with(&format!("/{}", path_of(name)));
            match member.as_str() {
                "Connect" => {
                    let new = air.networks.iter().find(|n| of(&n.0)).unwrap().0.clone();
                    air.networks.iter_mut().for_each(|n| n.3 = of(&n.0));
                    if !air.saved.contains(&new) {
                        air.saved.push(new);
                    }
                }
                "Disconnect" => air.networks.iter_mut().for_each(|n| n.3 = false),
                "Forget" => {
                    let (forgotten, saved) = air.saved.drain(..).partition(|name| of(name));
                    air.saved = saved;
                    air.forgotten = forgotten;
                }
                "Set" => {
                    let on = message.body().unwrap().child_value(2).as_variant();
                    air.off = on.and_then(|on| on.get::<bool>()) == Some(false);
                }
                _ => {}
            }
            Ok(None)
        }

        /// Changes what it finds, and says so.
        fn change(&self, change: impl FnOnce(&mut Air)) {
            change(&mut self.1.lock().unwrap());
            testing::signal(&self.0, "/w");
        }

        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.1.lock().unwrap().calls)
        }

        /// The calls that change something since the last time, and not one
        /// more; the page has followed then. `Connect Home` is for the path of
        /// that network.
        #[track_caller]
        fn got(&self, expected: &[&str]) {
            wait(|| self.1.lock().unwrap().calls.len() >= expected.len());
            let more = if expected.is_empty() { 400 } else { 150 };
            testing::settle(Duration::from_millis(more));
            let named = |call: String| {
                let air = self.1.lock().unwrap();
                let names = air.networks.iter().map(|network| &network.0);
                let mut names = names.chain(&air.saved).chain(&air.forgotten);
                let (member, path) = call.split_once(' ').unwrap();
                match names.find(|name| path.ends_with(&format!("/{}", path_of(name)))) {
                    Some(name) => format!("{member} {name}"),
                    None => format!("{member} {path}"),
                }
            };
            let calls: Vec<_> = self.calls().into_iter().map(named).collect();
            assert_eq!(calls, expected);
        }
    }

    impl Air {
        fn of(networks: &[&str]) -> Self {
            let network = |name: &&str| (name.to_string(), "psk", -4000, false);
            Self {
                networks: networks.iter().map(network).collect(),
                ..Self::default()
            }
        }

        fn objects(&self) -> String {
            if self.no_adapter {
                return "{'/iwd': {'net.connman.iwd.AgentManager': @a{sv} {}}}".into();
            }
            let mut objects = format!(
                "'/w': {{'net.connman.iwd.Device': {{'Name': <'wlan0'>, 'Powered': <{}>}}",
                !self.off
            );
            if !self.off {
                let connected = self.networks.iter().any(|network| network.3);
                let state = if connected {
                    "connected"
                } else {
                    "disconnected"
                };
                objects += &format!(", 'net.connman.iwd.Station': {{'State': <'{state}'>}}");
            }
            objects += "}";
            for (name, kind, _, connected) in self.networks.iter().filter(|_| !self.off) {
                let path = path_of(name);
                let known = match self.saved.contains(name) {
                    true => format!(", 'KnownNetwork': <objectpath '/k/{path}'>"),
                    false => String::new(),
                };
                objects += &format!(
                    ", '/w/{path}': {{'net.connman.iwd.Network':
                         {{'Name': <'{name}'>, 'Type': <'{kind}'>, 'Connected': <{connected}>{known}}}}}"
                );
            }
            for name in &self.saved {
                objects += &format!(
                    ", '/k/{}': {{'net.connman.iwd.KnownNetwork':
                         {{'Name': <'{name}'>, 'Type': <'psk'>}}}}",
                    path_of(name)
                );
            }
            format!("{{{objects}}}")
        }
    }

    /// An object path takes only some letters.
    fn path_of(name: &str) -> String {
        name.bytes().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The titles of the networks shown, in order.
    fn titles(stack: &gtk::Stack) -> Vec<String> {
        let rows = find::<adw::ActionRow>(stack).into_iter();
        let rows = rows.filter(|row| !row.is::<adw::SwitchRow>());
        rows.map(|row| row.title().into()).collect()
    }

    /// A scan finds other networks, in another order, while somebody is about
    /// to click one.
    #[test]
    fn networks_keep_their_places_under_the_pointer() {
        let dir = crate::system::scratch_dir("wifi-places");
        crate::system::gtk_child("pages::wifi::tests::child_places", &dir);
    }

    #[test]
    #[ignore = "run in a child process by networks_keep_their_places_under_the_pointer"]
    fn child_places() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        let iwd = Iwd::start(Air {
            saved: vec!["Cabin".into(), "Home".into()],
            ..Air::of(&["Alpha", "Beta", "Home"])
        });
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let window = testing::open(&stack);
        let row = |name: &str| testing::row::<adw::ActionRow>(&stack, name);
        let shows = |names: &[&str]| wait(|| titles(&stack) == names);
        assert!(shows(&["Alpha", "Beta", "Home", "Cabin"]));

        // Beta is gone, Cabin came in range, and there is a new one.
        testing::point(&row("Beta"), true);
        let height = |name: &str| row(name).measure(gtk::Orientation::Vertical, 500).1;
        let before = height("Alpha");
        iwd.change(|air| {
            air.networks = Air::of(&["Cabin", "New", "Home", "Alpha"]).networks;
        });
        let kept = ["Alpha", "Beta", "Home", "New", "Cabin"];
        assert!(shows(&kept), "{:?}", titles(&stack));
        assert_eq!(row("Beta").subtitle().as_deref(), Some("No longer found"));
        assert!(!row("Beta").is_activatable());
        assert_eq!(height("Beta"), before);
        // A click on Cabin, still under the saved ones, connects to it.
        let text = row("Cabin").subtitle();
        assert_eq!(text.as_deref(), Some("Saved · WPA Personal · 100%"));
        testing::enter(&row("Cabin"));
        iwd.got(&["Connect Cabin"]);
        assert_eq!(titles(&stack), kept);
        testing::settle(Duration::from_millis(600));
        assert_eq!(titles(&stack), kept);
        // The pointer goes, and the row takes the focus along.
        testing::point(&row("Alpha"), false);
        let sorted = ["Cabin", "New", "Home", "Alpha"];
        assert!(shows(&sorted), "{:?}", titles(&stack));
        assert_eq!(testing::focus(&stack), Some(row("Cabin").upcast()));

        // The same for the keyboard, as long as GTK shows its focus.
        gtk::prelude::GtkWindowExt::set_focus_visible(&window, true);
        iwd.change(|air| {
            air.networks.swap(1, 3);
            air.networks.remove(2);
        });
        let away = "Saved · WPA Personal · Not in range";
        assert!(wait(|| row("Home").subtitle().as_deref() == Some(away)));
        assert_eq!(titles(&stack), sorted);
        gtk::prelude::GtkWindowExt::set_focus_visible(&window, false);
        assert!(shows(&["Cabin", "Alpha", "New", "Home"]));

        // A scan that is asked for sorts at once, also with the pointer there.
        testing::point(&row("Alpha"), true);
        iwd.change(|air| air.networks.swap(1, 2));
        testing::settle(Duration::from_millis(600));
        assert_eq!(titles(&stack), ["Cabin", "Alpha", "New", "Home"]);
        testing::enter(&testing::button(&stack, "Scan"));
        assert!(shows(&["Cabin", "New", "Alpha", "Home"]));
        assert_eq!(iwd.calls(), ["Scan /w"]);
        // And so does the page when it opens.
        iwd.change(|air| air.networks.swap(1, 2));
        testing::settle(Duration::from_millis(600));
        assert_eq!(titles(&stack), ["Cabin", "New", "Alpha", "Home"]);
        stack.unmap();
        stack.map();
        assert!(shows(&["Cabin", "Alpha", "New", "Home"]));
    }

    /// Every control of the page, as a person uses it: iwd gets one call for
    /// it, the control shows what came out, and the focus stays there.
    #[test]
    fn controls_do_what_they_say() {
        let dir = crate::system::scratch_dir("wifi-controls");
        crate::system::gtk_child("pages::wifi::tests::child_controls", &dir);
    }

    #[test]
    #[ignore = "run in a child process by controls_do_what_they_say"]
    fn child_controls() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let _bus = Bus::start();
        let iwd = Iwd::start(Air {
            saved: vec!["Home".into(), "Cabin".into(), "Hotel".into()],
            ..Air::of(&["Home", "Cafe"])
        });
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let row = |name: &str| testing::row::<adw::ActionRow>(&stack, name);
        let power = || testing::row::<adw::SwitchRow>(&stack, "Wi-Fi");
        let has = |name: &str| titles(&stack).contains(&name.to_owned());
        let text = |name: &str| row(name).subtitle().unwrap_or_default();
        let press = |name: &str, label: &str| testing::enter(&testing::button(&row(name), label));
        let focused = |on: adw::ActionRow| {
            testing::focus(&stack).is_some_and(|f| f == on || f.is_ancestor(&on))
        };
        let fail = |text| {
            iwd.1.lock().unwrap().error = Some(("net.connman.iwd.Failed", text));
        };
        assert!(wait(|| has("Hotel")));

        fail("Operation failed");
        testing::enter(&power());
        iwd.got(&["Set /w"]);
        assert!(
            testing::take_toast(&toasts)
                .unwrap()
                .starts_with("Could not turn Wi-Fi off: ")
        );
        assert!(power().is_active() && power().is_sensitive() && focused(power().upcast()));
        testing::enter(&power());
        iwd.got(&["Set /w"]);
        assert!(!power().is_active() && focused(power().upcast()));
        assert_eq!(power().subtitle().as_deref(), Some("wlan0 · Off"));
        assert_eq!(titles(&stack), <[&str; 0]>::default());
        testing::enter(&power());
        iwd.got(&["Set /w"]);
        assert!(power().is_active() && has("Home") && focused(power().upcast()));

        fail("Operation failed");
        testing::enter(&testing::button(&stack, "Scan"));
        iwd.got(&["Scan /w"]);
        assert!(
            testing::take_toast(&toasts)
                .unwrap()
                .starts_with("Could not scan: ")
        );
        testing::enter(&testing::button(&stack, "Scan"));
        iwd.got(&["Scan /w"]);
        assert_eq!(
            testing::focus(&stack),
            Some(testing::button(&stack, "Scan").upcast())
        );

        // Enter on a network connects, once.
        iwd.1.lock().unwrap().call_time = Duration::from_millis(200);
        testing::enter(&row("Cafe"));
        assert!(wait(|| text("Cafe").starts_with("Connecting… ")));
        assert!(!row("Cafe").is_activatable() && focused(row("Cafe")));
        iwd.got(&["Connect Cafe"]);
        assert!(wait(|| text("Cafe") == "Connected · WPA Personal · 100%"));
        assert_eq!(
            power().subtitle().as_deref(),
            Some("wlan0 · Connected to Cafe")
        );
        assert!(!row("Cafe").is_activatable() && focused(row("Cafe")));
        iwd.1.lock().unwrap().call_time = Duration::ZERO;
        press("Cafe", "Disconnect");
        iwd.got(&["Disconnect /w"]);
        assert_eq!(text("Cafe"), "Saved · WPA Personal · 100%");
        assert!(focused(row("Cafe")));

        // Forgetting asks first, for one in range and for one that is not.
        for (name, next) in [("Cafe", "Cafe"), ("Cabin", "Hotel")] {
            for close in ["Cancel", "Escape", "Forget"] {
                press(name, "Forget network");
                let dialog = testing::dialog(&stack);
                assert_eq!(dialog.heading(), Some(format!("Forget “{name}”?").into()));
                match close {
                    "Escape" => assert!(dialog.close()),
                    label => testing::press(&dialog, label),
                }
                assert!(testing::no_dialog(&stack));
                match close {
                    "Forget" => {
                        iwd.got(&[&format!("Forget {name}")]);
                        assert!(focused(row(next)), "{name}");
                    }
                    _ => {
                        iwd.got(&[]);
                        assert!(focused(row(name)), "{name}, {close}");
                    }
                }
            }
        }
        assert_eq!(text("Cafe"), "WPA Personal · 100%");
        assert!(!has("Cabin"));
        assert_eq!(testing::toast(&toasts), None);
    }

    /// The page without iwd, without an adapter, with nothing found, and with a
    /// hundred networks whose names are hard to show.
    #[test]
    fn every_state_can_be_read() {
        let dir = crate::system::scratch_dir("wifi-states");
        let child = "pages::wifi::tests::child_states";
        if let Some(stderr) = crate::system::gtk_child(child, &dir) {
            assert!(!stderr.contains("markup"), "{stderr}");
        }
    }

    #[test]
    #[ignore = "run in a child process by every_state_can_be_read"]
    fn child_states() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let status = |title: &str| {
            wait(|| {
                let status = find::<adw::StatusPage>(&stack).remove(0);
                let is_shown = stack.visible_child_name().as_deref() == Some("status");
                is_shown && status.title() == title
            })
        };
        assert!(status("Wi-Fi service (iwd) is not running"));
        testing::fits_narrow(&stack);
        let iwd = Iwd::start(Air {
            no_adapter: true,
            ..Air::default()
        });
        assert!(status("No Wi-Fi adapter"));
        testing::fits_narrow(&stack);
        iwd.change(|air| air.no_adapter = false);
        let says = |text: &str| {
            let groups = find::<adw::PreferencesGroup>(&stack).into_iter();
            groups
                .filter_map(|group| group.description())
                .any(|d| d == text)
        };
        assert!(wait(|| says("No networks found. Scan to look again.")));

        // A hundred networks; the first are connected, saved, both or neither.
        iwd.change(|air| {
            let names = testing::NAMES.iter().map(|name| name.to_string());
            let names: Vec<_> = names.chain((5..100).map(|n| format!("Net {n}"))).collect();
            let kinds = ["psk", "8021x", "psk", "open", "wep"];
            air.saved = names[..3].to_vec();
            air.saved
                .extend(["Cabin".to_owned(), testing::NAMES[1].repeat(2)]);
            let network = |(n, name)| (name, kinds[n % 5], -5000 - 40 * n as i16, n == 0);
            air.networks = names.into_iter().enumerate().map(network).collect();
        });
        assert!(wait(|| titles(&stack).len() == 10));
        assert_eq!(titles(&stack)[..5], testing::NAMES);
        testing::fits_narrow(&stack);

        // All of them, from the first new one, and fewer again.
        let toggle = || find::<adw::ButtonRow>(&stack).remove(0);
        assert_eq!(toggle().title(), "Show all 100 networks");
        testing::enter(&toggle());
        assert!(wait(|| titles(&stack).len() == 102));
        assert_eq!(toggle().title(), "Show fewer networks");
        let ninth = testing::row::<adw::ActionRow>(&stack, "Net 8");
        assert_eq!(testing::focus(&stack), Some(ninth.upcast()));
        testing::fits_narrow(&stack);
        testing::enter(&toggle());
        assert!(wait(|| titles(&stack).len() == 10));
        assert_eq!(testing::focus(&stack), Some(toggle().upcast()));
        // One more is found while the button has the focus.
        iwd.change(|air| air.networks.push(("New".into(), "psk", -9000, false)));
        assert!(wait(|| toggle().title() == "Show all 101 networks"));
        assert_eq!(testing::focus(&stack), Some(toggle().upcast()));

        // iwd stops, and starts again.
        let air = std::mem::take(&mut *iwd.1.lock().unwrap());
        iwd.0.close_sync(gio::Cancellable::NONE).unwrap();
        assert!(status("Wi-Fi service (iwd) is not running"));
        let _iwd = Iwd::start(air);
        assert!(wait(
            || stack.visible_child_name().as_deref() == Some("content")
        ));
        assert_eq!(titles(&stack).len(), 10);
    }

    /// The same control five times fast, the page left and opened again while
    /// a call runs, and a read that is older than a change.
    #[test]
    fn fast_and_interrupted_use_ends_well() {
        let dir = crate::system::scratch_dir("wifi-fast");
        crate::system::gtk_child("pages::wifi::tests::child_fast", &dir);
    }

    #[test]
    #[ignore = "run in a child process by fast_and_interrupted_use_ends_well"]
    fn child_fast() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let _bus = Bus::start();
        let iwd = Iwd::start(Air {
            call_time: Duration::from_millis(50),
            saved: vec!["Home".into()],
            ..Air::of(&["Home", "Cafe"])
        });
        let stack = build(&ctx).downcast::<gtk::Stack>().unwrap();
        let _window = testing::open(&stack);
        let row = |name: &str| testing::row::<adw::ActionRow>(&stack, name);
        let power = || testing::row::<adw::SwitchRow>(&stack, "Wi-Fi");
        let text = |name: &str| row(name).subtitle().unwrap_or_default();
        assert!(wait(|| !titles(&stack).is_empty()));

        for _ in 0..5 {
            power().set_active(!power().is_active());
        }
        iwd.got(&["Set /w"]);
        assert!(!power().is_active() && power().is_sensitive());
        power().set_active(true);
        iwd.got(&["Set /w"]);
        for _ in 0..5 {
            testing::enter(&row("Cafe"));
        }
        iwd.got(&["Connect Cafe"]);
        for _ in 0..5 {
            testing::button(&row("Cafe"), "Disconnect").emit_clicked();
        }
        iwd.got(&["Disconnect /w"]);

        // Away while it connects.
        testing::enter(&row("Home"));
        stack.unmap();
        testing::settle(Duration::from_millis(200));
        stack.map();
        assert!(wait(|| text("Home").starts_with("Connected ")));
        iwd.got(&["Connect Home"]);

        // The page is just reading when the switch is flipped.
        iwd.change(|air| air.read_time = Duration::from_millis(300));
        testing::settle(REFRESH_DELAY + Duration::from_millis(100));
        power().set_active(false);
        assert!(wait(|| power().is_active() || power().is_sensitive()));
        assert!(!power().is_active(), "back on for a moment");
        // The call takes long, and the page is redrawn in the meantime.
        iwd.change(|air| {
            air.read_time = Duration::ZERO;
            air.call_time = Duration::from_millis(900);
        });
        testing::settle(REFRESH_DELAY + Duration::from_millis(100));
        power().set_active(true);
        iwd.change(|air| air.networks.swap(0, 1));
        testing::settle(REFRESH_DELAY + Duration::from_millis(100));
        assert!(power().is_active() && !power().is_sensitive());
        assert!(wait(|| power().is_sensitive()));
        assert!(power().is_active());
        assert_eq!(testing::toast(&toasts), None);
    }

    /// What is typed reaches iwd, and only iwd may ask.
    #[test]
    fn passwords_go_to_iwd_only() {
        let dir = crate::system::scratch_dir("wifi-agent");
        if let Some(stderr) = crate::system::gtk_child("pages::wifi::tests::child_passwords", &dir)
        {
            assert!(!stderr.contains("CRITICAL"), "{stderr}");
        }
    }

    #[test]
    #[ignore = "run in a child process by passwords_go_to_iwd_only"]
    fn child_passwords() {
        let ctx = testing::ctx();
        let _bus = Bus::start();

        // iwd with one network, and who registered an agent.
        let (sender, agents) = mpsc::channel();
        let iwd = Bus::serve(IWD, move |message| {
            match message.member().as_deref() {
                Some("GetManagedObjects") => {
                    return Ok(Bus::objects(
                        "{'/iwd': {'net.connman.iwd.AgentManager': {}},
                          '/iwd/n': {'net.connman.iwd.Network': {'Name': <'Home'>}}}",
                    ));
                }
                Some("RegisterAgent") => {
                    let _ = sender.send(message.sender().unwrap().to_string());
                }
                _ => {}
            }
            Ok(None)
        });

        let (state, stack) = build_state(&ctx);
        let window = testing::open(&stack); // holds the dialogs
        assert!(wait(|| state.agent_manager.borrow().is_some()));
        let agent = agents.try_recv().expect("an agent");
        let dialog = || {
            let dialog = window.visible_dialog();
            dialog.and_then(|d| d.downcast::<adw::AlertDialog>().ok())
        };
        let press = |label: &str| testing::press(&dialog().unwrap(), label);
        let canceled = Some(Err(AGENT_CANCELED.to_owned()));

        // A password. iwd takes 8 to 63 characters of ASCII.
        let answer = request(&iwd, &agent, "RequestPassphrase", "(@o '/iwd/n',)");
        assert!(wait(|| dialog().is_some()));
        let open = dialog().unwrap();
        assert_eq!(open.heading().as_deref(), Some("Connect to Home"));
        assert!(!open.is_response_enabled("connect"));
        let field = find::<adw::PasswordEntryRow>(&open).remove(0);
        for refused in ["passwor", "pässword 1", "password\t1", &"p".repeat(64)] {
            field.set_text(refused);
            assert!(!open.is_response_enabled("connect"), "{refused}");
        }
        for taken in ["p".repeat(63).as_str(), "password", "~pass word 1"] {
            field.set_text(taken);
            assert!(open.is_response_enabled("connect"), "{taken}");
        }
        press("Connect");
        assert!(wait(|| answer.borrow().is_some() && dialog().is_none()));
        assert_eq!(answer.take(), Some(Ok(("~pass word 1",).to_variant())));
        assert_eq!(field.text(), "", "the password stays in memory");

        // A user name too; then the user cancels.
        let method = "RequestUserNameAndPassword";
        let answer = request(&iwd, &agent, method, "(@o '/iwd/n',)");
        assert!(wait(|| dialog().is_some()));
        let open = dialog().unwrap();
        find::<adw::EntryRow>(&open)[0].set_text("me");
        find::<adw::PasswordEntryRow>(&open)[0].set_text("pw");
        press("Connect");
        assert!(wait(|| answer.borrow().is_some() && dialog().is_none()));
        assert_eq!(answer.take(), Some(Ok(("me", "pw").to_variant())));
        let answer = request(&iwd, &agent, method, "(@o '/iwd/n',)");
        assert!(wait(|| dialog().is_some()));
        press("Cancel");
        assert!(wait(|| answer.borrow().is_some() && dialog().is_none()));
        assert_eq!(answer.take(), canceled);

        // Enter in the password connects once it can be one; Escape cancels.
        let answer = request(&iwd, &agent, "RequestPassphrase", "(@o '/iwd/n',)");
        assert!(wait(|| dialog().is_some()));
        let open = dialog().unwrap();
        let field = find::<adw::PasswordEntryRow>(&open).remove(0);
        let focus = adw::prelude::AdwDialogExt::focus(&open);
        assert!(focus.is_some_and(|focus| focus.is_ancestor(&field) || focus == field));
        testing::button(&open, "Connect").realize(); // it takes Enter only then
        for (typed, connects) in [("passwor", false), ("password", true)] {
            field.set_text(typed);
            find::<gtk::Text>(&field)[0].emit_activate();
            testing::settle(Duration::from_millis(400));
            assert_eq!(answer.borrow().is_some(), connects, "{typed}");
        }
        assert_eq!(answer.take(), Some(Ok(("password",).to_variant())));
        assert!(wait(|| dialog().is_none()));
        let answer = request(&iwd, &agent, "RequestPassphrase", "(@o '/iwd/n',)");
        assert!(wait(|| dialog().is_some()));
        assert!(dialog().unwrap().close());
        assert!(wait(|| answer.borrow().is_some() && dialog().is_none()));
        assert_eq!(answer.take(), canceled);

        // A second request takes the place of the first; iwd ends it.
        let first = request(&iwd, &agent, "RequestPassphrase", "(@o '/iwd/n',)");
        assert!(wait(|| dialog().is_some()));
        let second = request(&iwd, &agent, "RequestPassphrase", "(@o '/iwd/n',)");
        assert!(wait(|| first.borrow().is_some()));
        assert_eq!(first.take(), canceled);
        assert!(wait(|| dialog().is_some()));
        assert!(second.borrow().is_none());
        request(&iwd, &agent, "Cancel", "('timed-out',)");
        assert!(wait(|| second.borrow().is_some() && dialog().is_none()));
        assert_eq!(second.take(), canceled);

        // Anyone else is refused.
        let stranger = Bus::connect().unwrap();
        let answer = request(&stranger, &agent, "RequestPassphrase", "(@o '/iwd/n',)");
        assert!(wait(|| answer.borrow().is_some()));
        let denied = "org.freedesktop.DBus.Error.AccessDenied";
        assert_eq!(answer.take(), Some(Err(denied.to_owned())));
        assert!(dialog().is_none());
    }

    /// iwd refuses a password that is too short, then a wrong one, and takes
    /// the third. The errors say what to do, and the row does not go back to
    /// what was before the last try.
    #[test]
    fn a_refused_password_is_explained_until_one_connects() {
        let dir = crate::system::scratch_dir("wifi-connect");
        crate::system::gtk_child("pages::wifi::tests::child_connect", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_refused_password_is_explained_until_one_connects"]
    fn child_connect() {
        let (ctx, toasts) = testing::ctx_with_toasts();
        let _bus = Bus::start();
        let tries = Mutex::new(0);
        let _iwd = Bus::serve(IWD, move |message| {
            let mut tries = tries.lock().unwrap();
            match message.member().as_deref() {
                Some("GetManagedObjects") => {
                    let connected = *tries == 3;
                    if connected {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Ok(Bus::objects(&format!(
                        "{{'/w': {{'net.connman.iwd.Device': {{'Name': <'wlan0'>, 'Powered': <true>}},
                                   'net.connman.iwd.Station': {{'State': <'disconnected'>}}}},
                           '/w/n': {{'net.connman.iwd.Network':
                               {{'Name': <'Home'>, 'Type': <'psk'>, 'Connected': <{connected}>}}}}}}"
                    )))
                }
                Some("GetOrderedNetworks") => Ok(Some(
                    glib::Variant::parse(None, "([(objectpath '/w/n', int16 -4000)],)").unwrap(),
                )),
                Some("Connect") => {
                    *tries += 1;
                    match *tries {
                        1 => Err((
                            "net.connman.iwd.InvalidFormat",
                            "Argument format is invalid",
                        )),
                        2 => Err(("net.connman.iwd.Failed", "Operation failed")),
                        _ => Ok(None),
                    }
                }
                _ => Ok(None),
            }
        });

        let (state, stack) = build_state(&ctx); // never shown
        state.refresh();
        assert!(wait(|| !state.devices.borrow().is_empty()));
        let shown = || testing::row::<adw::ActionRow>(&stack, "Home").subtitle();
        assert_eq!(shown().as_deref(), Some("WPA Personal · 100%"));
        for why in [
            "the password has 8 to 63 characters, none of them accented",
            "check the password, or move closer if the signal is weak",
        ] {
            let error = format!("Could not connect to Home: {why}");
            state.action(Op::Connect, "/w/n");
            wait(|| testing::toast(&toasts).as_ref() == Some(&error));
            assert_eq!(testing::toast(&toasts), Some(error));
            assert_eq!(shown().as_deref(), Some("WPA Personal · 100%"));
        }
        state.action(Op::Connect, "/w/n");
        let busy = shown();
        assert_eq!(busy.as_deref(), Some("Connecting… · WPA Personal · 100%"));
        assert!(wait(|| shown() != busy));
        let now = shown();
        assert_eq!(now.as_deref(), Some("Connected · WPA Personal · 100%"));
    }

    #[test]
    fn signal_strength_maps_to_percent_and_icon() {
        // max(0, min(100, 2 * (strength / 100 + 100)))
        assert_eq!(signal_percent(-4000), 100);
        assert_eq!(signal_percent(-5000), 100);
        assert_eq!(signal_percent(-6000), 80);
        assert_eq!(signal_percent(-7550), 49);
        assert_eq!(signal_percent(-10000), 0);
        assert_eq!(signal_percent(i16::MIN), 0);
        assert_eq!(
            signal_icon(80),
            "network-wireless-signal-excellent-symbolic"
        );
        assert_eq!(signal_icon(49), "network-wireless-signal-ok-symbolic");
        assert_eq!(signal_icon(0), "network-wireless-signal-none-symbolic");
    }

    #[test]
    fn a_device_without_a_station_says_what_it_does() {
        let mut device = Device {
            path: "/0/4".into(),
            name: "wlan0".into(),
            powered: true,
            station: false,
            state: "ap".into(),
            scanning: false,
            networks: Vec::new(),
        };
        assert_eq!(state_label(&device), "Access point");
        device.state = "station".into(); // the station is not there yet
        assert_eq!(state_label(&device), "Not connected");
    }

    /// GDBus checks the agent's method signatures against this; if it did
    /// not parse, password prompts would be off.
    #[test]
    fn agent_xml_parses() {
        let node = gio::DBusNodeInfo::for_xml(AGENT_XML).unwrap();
        assert!(node.lookup_interface(AGENT_INTERFACE).is_some());
    }

    /// Networks that cannot be connected to do not offer it, and saved ones
    /// that are not in range can be forgotten.
    #[test]
    fn every_network_offers_what_it_can_do() {
        let dir = crate::system::scratch_dir("wifi-networks");
        crate::system::gtk_child("pages::wifi::tests::child_networks", &dir);
    }

    #[test]
    #[ignore = "run in a child process by every_network_offers_what_it_can_do"]
    fn child_networks() {
        let ctx = testing::ctx();
        let _bus = Bus::start();
        let saved = Mutex::new(vec!["Home", "Hotel", "Cabin", "Airport"]);
        let _iwd = Bus::serve(IWD, move |message| {
            let mut saved = saved.lock().unwrap();
            match message.member().as_deref() {
                Some("GetManagedObjects") => {
                    let known = saved.iter().map(|name| {
                        format!(
                            ", '/k/{name}': {{'net.connman.iwd.KnownNetwork':
                                 {{'Name': <'{name}'>, 'Type': <'psk'>}}}}"
                        )
                    });
                    let network = |name: &str, kind: &str, more: &str| {
                        format!(
                            ", '/w/{name}': {{'net.connman.iwd.Network':
                                 {{'Name': <'{name}'>, 'Type': <'{kind}'>{more}}}}}"
                        )
                    };
                    return Ok(Bus::objects(&format!(
                        "{{'/w': {{'net.connman.iwd.Device': {{'Name': <'wlan0'>, 'Powered': <true>}},
                                   'net.connman.iwd.Station': {{'State': <'disconnected'>}}}}{}{}{}{}}}",
                        known.collect::<String>(),
                        network("Home", "psk", ", 'KnownNetwork': <objectpath '/k/Home'>"),
                        network("Office", "8021x", ""),
                        network("Attic", "wep", ""),
                    )));
                }
                Some("GetOrderedNetworks") => {
                    let networks = "([(objectpath '/w/Home', int16 -4000),
                                      (objectpath '/w/Office', int16 -6000),
                                      (objectpath '/w/Attic', int16 -7000)],)";
                    return Ok(Some(glib::Variant::parse(None, networks).unwrap()));
                }
                Some("Forget") => {
                    let path = message.path().unwrap();
                    saved.retain(|name| path != format!("/k/{name}"));
                }
                _ => {}
            }
            Ok(None)
        });

        let (state, stack) = build_state(&ctx);
        let window = adw::Window::builder().content(&stack).build(); // never shown
        let idle = || state.busy.borrow().is_empty() && !state.refreshing.get();
        state.refresh();
        assert!(wait(|| !state.devices.borrow().is_empty() && idle()));
        // Title, subtitle, and whether a click connects.
        let networks = || -> Vec<(String, String, bool)> {
            let rows = find::<adw::ActionRow>(&stack).into_iter();
            let rows = rows.filter(|row| !row.is::<adw::SwitchRow>());
            let network = |row: adw::ActionRow| {
                let subtitle = row.subtitle().unwrap_or_default();
                let connects = row.is_sensitive() && row.is_activatable();
                (row.title().into(), subtitle.into(), connects)
            };
            rows.map(network).collect()
        };
        let network = |name: &str, text: &str, connects| (name.into(), text.into(), connects);
        let enterprise = "Enterprise (802.1X) · 80% · set it up with iwctl first";
        assert_eq!(
            networks(),
            [
                network("Home", "Saved · WPA Personal · 100%", true),
                network("Office", enterprise, false),
                network("Attic", "WEP · 60% · not supported by iwd", false),
                network("Airport", "WPA Personal", false),
                network("Cabin", "WPA Personal", false),
                network("Hotel", "WPA Personal", false),
            ]
        );

        // The focus goes on to the next one, then to one before that can
        // have it.
        let row = |name: &str| testing::row::<adw::ActionRow>(&stack, name);
        for (name, next) in [
            ("Cabin", "Hotel"),
            ("Hotel", "Airport"),
            ("Airport", "Home"),
        ] {
            find::<gtk::Button>(&row(name))[0].grab_focus();
            state.action(Op::Forget, &format!("/k/{name}"));
            assert!(wait(idle));
            assert!(networks().iter().all(|network| network.0 != name));
            let focus = gtk::prelude::GtkWindowExt::focus(&window);
            assert_eq!(focus, Some(row(next).upcast()), "after {name}");
        }
        let mut groups = find::<adw::PreferencesGroup>(&stack).into_iter();
        let saved = groups.find(|group| group.title() == "Saved Networks");
        assert!(!saved.unwrap().get_visible());
    }
}
