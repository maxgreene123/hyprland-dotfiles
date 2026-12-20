//! System D-Bus helpers over gio: async calls, dry-run for mutations,
//! ObjectManager parsing, signal subscriptions and a debounce timer.
//!
//! Everything here runs on the GTK main context without blocking it: calls
//! are gio futures awaited from `glib::spawn_future_local`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};

use crate::system;

pub type Props = BTreeMap<String, glib::Variant>;
pub type Interfaces = BTreeMap<String, Props>;
/// Object path → interface → property.
pub type Objects = BTreeMap<String, Interfaces>;

const BUS_NAME: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// Reads time out after this long.
pub const READ_TIMEOUT_MS: i32 = 4_000;

pub async fn system_bus() -> Result<gio::DBusConnection, glib::Error> {
    gio::bus_get_future(gio::BusType::System).await
}

/// A method call. `NO_AUTO_START` keeps a stopped service stopped: opening
/// the settings must never start iwd or bluetoothd behind the user's back.
#[allow(clippy::too_many_arguments)]
pub async fn call(
    conn: &gio::DBusConnection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<&glib::Variant>,
    reply: Option<&str>,
    timeout_ms: i32,
) -> Result<glib::Variant, glib::Error> {
    let reply = reply.map(|r| glib::VariantTy::new(r).expect("valid reply type"));
    conn.call_future(
        Some(service),
        path,
        interface,
        method,
        args,
        reply,
        gio::DBusCallFlags::NO_AUTO_START,
        timeout_ms,
    )
    .await
}

/// A call that changes the system (power, connect, pair, forget, ...).
/// `MAXSHELL_DRY_RUN=1` logs it to stderr instead and reports success.
pub async fn call_mutating(
    conn: &gio::DBusConnection,
    service: &str,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<glib::Variant>,
    timeout_ms: i32,
) -> Result<(), glib::Error> {
    if system::dry_run() {
        let args = args.map_or_else(|| "()".to_owned(), |a| a.print(true).to_string());
        eprintln!("[dry-run] dbus {service} {path} {interface}.{method} {args}");
        return Ok(());
    }
    call(
        conn,
        service,
        path,
        interface,
        method,
        args.as_ref(),
        None,
        timeout_ms,
    )
    .await
    .map(|_| ())
}

/// `org.freedesktop.DBus.Properties.Set`, through `call_mutating`.
pub async fn set_property(
    conn: &gio::DBusConnection,
    service: &str,
    path: &str,
    interface: &str,
    name: &str,
    value: glib::Variant,
    timeout_ms: i32,
) -> Result<(), glib::Error> {
    // A `Variant` inside a tuple is boxed, so this is `(ssv)`.
    let args = (interface, name, value).to_variant();
    call_mutating(
        conn,
        service,
        path,
        PROPERTIES,
        "Set",
        Some(args),
        timeout_ms,
    )
    .await
}

pub async fn managed_objects(
    conn: &gio::DBusConnection,
    service: &str,
) -> Result<Objects, glib::Error> {
    let reply = call(
        conn,
        service,
        "/",
        OBJECT_MANAGER,
        "GetManagedObjects",
        None,
        Some("(a{oa{sa{sv}}})"),
        READ_TIMEOUT_MS,
    )
    .await?;
    Ok(parse_objects(&reply.child_value(0)))
}

/// The unique name owning `name`, if it is on the bus.
pub async fn name_owner(conn: &gio::DBusConnection, name: &str) -> Option<String> {
    let reply = call(
        conn,
        BUS_NAME,
        BUS_PATH,
        BUS_NAME,
        "GetNameOwner",
        Some(&(name,).to_variant()),
        Some("(s)"),
        2_000,
    )
    .await
    .ok()?;
    reply.child_value(0).str().map(str::to_owned)
}

/// Parses an `a{oa{sa{sv}}}` value.
pub fn parse_objects(dict: &glib::Variant) -> Objects {
    let mut objects = Objects::new();
    for entry in dict.iter() {
        let Some(path) = entry.child_value(0).str().map(str::to_owned) else {
            continue;
        };
        let mut interfaces = Interfaces::new();
        for iface in entry.child_value(1).iter() {
            if let Some(name) = iface.child_value(0).str() {
                interfaces.insert(name.to_owned(), parse_props(&iface.child_value(1)));
            }
        }
        objects.insert(path, interfaces);
    }
    objects
}

/// Parses an `a{sv}` value, unboxing the variants.
pub fn parse_props(dict: &glib::Variant) -> Props {
    dict.iter()
        .filter_map(|entry| {
            let key = entry.child_value(0).str()?.to_owned();
            let value = entry.child_value(1).as_variant()?;
            Some((key, value))
        })
        .collect()
}

/// A string or object-path property.
pub fn prop_str(props: &Props, key: &str) -> Option<String> {
    props.get(key)?.str().map(str::to_owned)
}

pub fn prop_bool(props: &Props, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| v.get::<bool>())
        .unwrap_or(false)
}

/// True when the service is not on the bus (stopped or not installed).
pub fn service_missing(err: &glib::Error) -> bool {
    matches!(
        err.kind::<gio::DBusError>(),
        Some(gio::DBusError::ServiceUnknown | gio::DBusError::NameHasNoOwner)
    )
}

/// The remote error name, such as `net.connman.iwd.Aborted`.
pub fn error_name(err: &glib::Error) -> Option<String> {
    gio::DBusError::remote_error(err).map(|name| name.to_string())
}

/// A readable message: the remote text without the GDBus prefix, or the
/// error name when the service sent no text.
pub fn message(err: &glib::Error) -> String {
    let name = error_name(err);
    let mut stripped = err.clone();
    gio::DBusError::strip_remote_error(&mut stripped);
    let text = stripped.message().trim().to_owned();
    match name {
        Some(name) if text.is_empty() => name,
        _ => text,
    }
}

/// Calls `on_signal` for every signal `service` emits and `on_owner` when
/// it appears, disappears or restarts. Dropping the subscriptions ends
/// them. The callbacks run on the main context.
pub fn watch(
    conn: &gio::DBusConnection,
    service: &'static str,
    on_signal: impl Fn() + 'static,
    on_owner: impl Fn() + 'static,
) -> [gio::SignalSubscription; 2] {
    [
        conn.subscribe_to_signal(
            Some(service),
            None,
            None,
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |_| on_signal(),
        ),
        conn.subscribe_to_signal(
            Some(BUS_NAME),
            Some(BUS_NAME),
            Some("NameOwnerChanged"),
            Some(BUS_PATH),
            Some(service),
            gio::DBusSignalFlags::NONE,
            move |_| on_owner(),
        ),
    ]
}

/// Runs a callback once after a delay; requests made while one is pending
/// are absorbed (the first request sets the time, like the bridge's
/// `GLib.timeout_add(350, refresh)`).
#[derive(Default)]
pub struct Debounce {
    slot: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Debounce {
    pub fn schedule(&self, delay: Duration, f: impl FnOnce() + 'static) {
        if self.slot.borrow().is_some() {
            return;
        }
        let slot = self.slot.clone();
        let id = glib::timeout_add_local_once(delay, move || {
            slot.replace(None);
            f();
        });
        self.slot.replace(Some(id));
    }
}

impl Drop for Debounce {
    fn drop(&mut self) {
        if let Some(id) = self.slot.take() {
            id.remove();
        }
    }
}

/// Turns an object path string into a variant of type `o`.
pub fn object_path(path: &str) -> Option<glib::Variant> {
    glib::variant::ObjectPath::try_from(path)
        .ok()
        .map(|p| p.to_variant())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_managed_objects() {
        let text = "{'/net/connman/iwd/0/4': {'net.connman.iwd.Device': {'Name': <'wlan0'>, 'Powered': <true>}, \
                    'net.connman.iwd.Station': {'State': <'connected'>}}, \
                    '/net/connman/iwd/0/4/6e6574_psk': {'net.connman.iwd.Network': {'KnownNetwork': <objectpath '/net/connman/iwd/6e6574_psk'>}}}";
        let ty = glib::VariantTy::new("a{oa{sa{sv}}}").unwrap();
        let dict = glib::Variant::parse(Some(ty), text).unwrap();
        let objects = parse_objects(&dict);
        assert_eq!(objects.len(), 2);
        let device = &objects["/net/connman/iwd/0/4"]["net.connman.iwd.Device"];
        assert_eq!(prop_str(device, "Name").as_deref(), Some("wlan0"));
        assert!(prop_bool(device, "Powered"));
        assert!(!prop_bool(device, "Missing"));
        let network = &objects["/net/connman/iwd/0/4/6e6574_psk"]["net.connman.iwd.Network"];
        assert_eq!(
            prop_str(network, "KnownNetwork").as_deref(),
            Some("/net/connman/iwd/6e6574_psk")
        );
    }

    #[test]
    fn object_path_rejects_invalid_paths() {
        assert!(object_path("/org/bluez/hci0").is_some());
        assert!(object_path("not a path").is_none());
        assert_eq!(object_path("/a").unwrap().type_().as_str(), "o");
    }

    #[test]
    fn set_property_arguments_are_ssv() {
        let args = ("org.bluez.Adapter1", "Powered", true.to_variant()).to_variant();
        assert_eq!(args.type_().as_str(), "(ssv)");
    }

    #[test]
    fn messages_strip_the_gdbus_prefix() {
        let err = glib::Error::new(
            gio::IOErrorEnum::DbusError,
            "GDBus.Error:net.connman.iwd.Failed: Operation failed",
        );
        assert_eq!(error_name(&err).as_deref(), Some("net.connman.iwd.Failed"));
        assert_eq!(message(&err), "Operation failed");
        // GDBus always writes "name: text", with empty text when none came.
        let bare = glib::Error::new(
            gio::IOErrorEnum::DbusError,
            "GDBus.Error:org.bluez.Error.Busy: ",
        );
        assert_eq!(message(&bare), "org.bluez.Error.Busy");
    }

    /// Read-only: asks the real system bus for a name nobody owns, the way
    /// the pages see a stopped iwd or bluetoothd. Skipped without a bus.
    #[test]
    fn a_service_that_is_not_running_counts_as_missing() {
        let context = glib::MainContext::new();
        context.block_on(async {
            let Ok(conn) = system_bus().await else {
                return;
            };
            let err = managed_objects(&conn, "io.github.maxgreene123.NotRunning")
                .await
                .unwrap_err();
            assert!(service_missing(&err), "{err}");
        });
    }
}
