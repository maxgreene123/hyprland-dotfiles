//! Read-only iwd state plus device power for the Control Center. No agent,
//! and iwd is never started: hyprland-settings owns Wi-Fi connections.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gio::prelude::*;
use serde::Serialize;
use shell_bridge::dbus::{Objects, Service, prop, timed_out};
use shell_bridge::emit;

use crate::Event;

const DEVICE: &str = "net.connman.iwd.Device";
const STATION: &str = "net.connman.iwd.Station";
const NETWORK: &str = "net.connman.iwd.Network";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const READ_TIMEOUT_MS: i32 = 4_000;
const POWER_TIMEOUT_MS: i32 = 15_000;
/// Signals come in bursts; one re-read follows them.
const COALESCE: Duration = Duration::from_millis(350);
/// How long after a read iwd was too busy to answer it is asked again.
const RETRY: Duration = Duration::from_secs(5);

/// `available` is false when iwd or its Wi-Fi device is missing. `state`
/// is iwd's station state, or "off".
#[derive(Debug, PartialEq, Serialize)]
pub struct Record {
    available: bool,
    powered: bool,
    state: String,
    network: Option<String>,
}

impl Record {
    pub fn off() -> Self {
        Record {
            available: false,
            powered: false,
            state: "off".into(),
            network: None,
        }
    }
}

/// The first station-mode iwd device in GetManagedObjects, else the first
/// device: its path and record. No path, and `Record::off`, without one.
fn summary(objects: &Objects) -> (Option<String>, Record) {
    let devices: Vec<_> = objects
        .iter()
        .filter_map(|(path, interfaces)| Some((path, interfaces, interfaces.get(DEVICE)?)))
        .collect();
    let station_mode = devices.iter().find(|(.., device)| {
        // No Mode means station.
        prop::<String>(device, "Mode").is_none_or(|mode| mode == "station")
    });
    let Some((path, interfaces, device)) = station_mode.or(devices.first()) else {
        return (None, Record::off());
    };
    let powered = prop(device, "Powered").unwrap_or(false);
    // iwd drops the Station interface while the device is off.
    let station = interfaces.get(STATION).filter(|_| powered);
    let state = station.and_then(|station| prop(station, "State"));
    let network = station
        .and_then(|station| prop::<glib::variant::ObjectPath>(station, "ConnectedNetwork"))
        .and_then(|network| prop(objects.get(network.as_str())?.get(NETWORK)?, "Name"));
    let fallback = if powered { "disconnected" } else { "off" };
    let record = Record {
        available: true,
        powered,
        state: state.unwrap_or_else(|| fallback.into()),
        network,
    };
    (Some(path.to_string()), record)
}

pub struct Wifi {
    iwd: Service,
    /// The device to power, as of the last read.
    device: RefCell<Option<String>>,
    /// The record sent last.
    record: RefCell<Option<Record>>,
    /// A coalesced re-read is on its way.
    due: Cell<bool>,
    /// iwd was too busy to answer and is to be asked again.
    late: Cell<bool>,
    /// Reads started so far, and the newest whose answer was taken.
    reads: Cell<u32>,
    taken: Cell<u32>,
    _signals: [gio::SignalSubscription; 2],
}

impl Wifi {
    pub fn new(conn: gio::DBusConnection) -> Rc<Self> {
        let iwd = Service {
            conn,
            name: "net.connman.iwd",
        };
        let wifi = Rc::new_cyclic(|weak: &Weak<Self>| {
            let changed = || {
                let weak = weak.clone();
                move || {
                    if let Some(wifi) = weak.upgrade() {
                        wifi.changed();
                    }
                }
            };
            Wifi {
                _signals: [iwd.on_signal(changed()), iwd.on_owner_change(changed())],
                iwd,
                device: RefCell::default(),
                record: RefCell::default(),
                due: Cell::new(false),
                late: Cell::new(false),
                reads: Cell::new(0),
                taken: Cell::new(0),
            }
        });
        glib::spawn_future_local({
            let wifi = wifi.clone();
            async move { wifi.refresh().await }
        });
        wifi
    }

    /// Re-reads iwd 350 ms from now, unless a re-read is already due.
    fn changed(self: &Rc<Self>) {
        if self.due.replace(true) {
            return;
        }
        let wifi = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(COALESCE).await;
            wifi.due.set(false);
            wifi.refresh().await;
        });
    }

    /// Re-reads iwd and sends the record if it changed. When iwd is too busy
    /// to answer, what was sent stays, and it is asked again later. An
    /// answer that comes after a newer read's is dropped.
    async fn refresh(self: &Rc<Self>) {
        let read = self.reads.get() + 1;
        self.reads.set(read);
        let objects = match self.iwd.objects("/", READ_TIMEOUT_MS).await {
            Ok(objects) => objects,
            Err(error) if timed_out(&error) => {
                // Its last signal may have come before it answers again.
                if !self.late.replace(true) {
                    let wifi = self.clone();
                    glib::timeout_add_local_once(RETRY, move || {
                        wifi.late.set(false);
                        wifi.changed();
                    });
                }
                return;
            }
            // iwd is not running, or not installed.
            Err(_) => Objects::new(),
        };
        if read < self.taken.get() {
            return;
        }
        self.taken.set(read);
        let (device, record) = summary(&objects);
        self.device.replace(device);
        if self.record.borrow().as_ref() != Some(&record) {
            emit(&Event::Wifi(&record));
            self.record.replace(Some(record));
        }
    }

    /// Powers the device on or off. The new state has gone out when this
    /// returns, unless iwd is too busy to say: the reply that follows ends
    /// the shell's wait.
    pub async fn set_power(self: &Rc<Self>, enabled: bool) -> Result<(), String> {
        let device = self.device.borrow().clone().ok_or("No Wi-Fi device.")?;
        // A `Variant` inside a tuple is boxed, so this is `(ssv)`.
        let args = (DEVICE, "Powered", enabled.to_variant()).to_variant();
        let set = self
            .iwd
            .call(&device, PROPERTIES, "Set", Some(args), POWER_TIMEOUT_MS)
            .await;
        self.refresh().await;
        set.map(drop).map_err(|error| error.message().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use glib::Variant;
    use shell_bridge::dbus;

    use super::*;

    const HOME: &str = "/net/connman/iwd/0/4";

    /// GetManagedObjects' reply from its objects in GVariant text.
    fn objects(text: &str) -> Objects {
        let reply = Variant::parse(None, &format!("(@a{{oa{{sa{{sv}}}}}} {{{text}}},)"));
        dbus::objects(&reply.unwrap())
    }

    fn device(path: &str, powered: bool, mode: &str, station: &str) -> String {
        format!(
            "'{path}': {{'{DEVICE}': {{'Name': <'wlan0'>, 'Powered': <{powered}>, 'Mode': <'{mode}'>}}{station}}}"
        )
    }

    fn record(powered: bool, state: &str, network: Option<&str>) -> Record {
        Record {
            available: true,
            powered,
            state: state.into(),
            network: network.map(str::to_owned),
        }
    }

    #[test]
    fn connected_station_reports_its_network() {
        let station = format!(
            ", '{STATION}': {{'State': <'connected'>, 'Scanning': <false>, \
             'ConnectedNetwork': <objectpath '{HOME}/486f6d65_psk'>}}"
        );
        let (path, found) = summary(&objects(&format!(
            "{}, '{HOME}/486f6d65_psk': {{'{NETWORK}': {{'Name': <'Home'>, 'Connected': <true>}}}}",
            device(HOME, true, "station", &station)
        )));
        assert_eq!(path.as_deref(), Some(HOME));
        assert_eq!(found, record(true, "connected", Some("Home")));
    }

    #[test]
    fn powered_off_device_is_off() {
        // iwd may still list the station of a device it is powering off.
        let station = format!(", '{STATION}': {{'State': <'connected'>}}");
        for station in ["", &station] {
            let (path, found) = summary(&objects(&device(HOME, false, "station", station)));
            assert_eq!(path.as_deref(), Some(HOME));
            assert_eq!(found, record(false, "off", None));
        }
    }

    #[test]
    fn station_without_a_network_or_a_state() {
        let station = format!(", '{STATION}': {{'State': <'disconnected'>}}");
        let (_, found) = summary(&objects(&device(HOME, true, "station", &station)));
        assert_eq!(found, record(true, "disconnected", None));
        let (_, found) = summary(&objects(&device(HOME, true, "station", "")));
        assert_eq!(found, record(true, "disconnected", None));
        // A network that is not listed, and values of the wrong type.
        let station = format!(
            ", '{STATION}': {{'State': <'connecting'>, 'ConnectedNetwork': <objectpath '/gone'>}}"
        );
        let (_, found) = summary(&objects(&device(HOME, true, "station", &station)));
        assert_eq!(found, record(true, "connecting", None));
        let station = format!(", '{STATION}': {{'State': <7>, 'ConnectedNetwork': <'{HOME}'>}}");
        let (_, found) = summary(&objects(&device(HOME, true, "station", &station)));
        assert_eq!(found, record(true, "disconnected", None));
    }

    #[test]
    fn no_device_is_unavailable() {
        let daemon = "'/net/connman/iwd': {'net.connman.iwd.Daemon': {}}";
        assert_eq!(summary(&objects(daemon)), (None, Record::off()));
        assert_eq!(summary(&Objects::new()), (None, Record::off()));
    }

    #[test]
    fn station_mode_device_wins_else_the_first() {
        let ap = device("/net/connman/iwd/0/3", true, "ap", "");
        let both = format!("{ap}, {}", device(HOME, true, "station", ""));
        assert_eq!(summary(&objects(&both)).0.as_deref(), Some(HOME));
        let neither = format!("{ap}, {}", device(HOME, true, "ad-hoc", ""));
        assert_eq!(
            summary(&objects(&neither)).0.as_deref(),
            Some("/net/connman/iwd/0/3")
        );
        let no_mode = format!("{ap}, '{HOME}': {{'{DEVICE}': {{'Powered': <false>}}}}");
        assert_eq!(summary(&objects(&no_mode)).0.as_deref(), Some(HOME));
    }
}
