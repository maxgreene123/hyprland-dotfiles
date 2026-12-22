//! D-Bus calls and replies both helpers use, over gio. Calls are futures
//! awaited from `glib::spawn_future_local`, so nothing blocks the main loop.

use std::collections::BTreeMap;

use glib::Variant;
use glib::variant::{FromVariant, ObjectPath, StaticVariantType};

const BUS: &str = "org.freedesktop.DBus";

/// Property name → value, unboxed from its variant.
pub type Props = BTreeMap<String, Variant>;
type Interfaces = BTreeMap<String, Props>;
/// Object path → interface → property, sorted by path.
pub type Objects = BTreeMap<String, Interfaces>;

/// A bus name on a connection.
pub struct Service {
    pub conn: gio::DBusConnection,
    pub name: &'static str,
}

impl Service {
    /// A method call. `NO_AUTO_START` keeps a stopped service stopped: the
    /// shell must never start iwd or the Nextcloud client by looking at it.
    pub async fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<Variant>,
        timeout_ms: i32,
    ) -> Result<Variant, glib::Error> {
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        self.conn
            .call_future(
                Some(self.name),
                path,
                interface,
                method,
                args.as_ref(),
                None,
                flags,
                timeout_ms,
            )
            .await
    }

    /// GetManagedObjects of the object manager at `path`.
    pub async fn objects(&self, path: &str, timeout_ms: i32) -> Result<Objects, glib::Error> {
        let manager = "org.freedesktop.DBus.ObjectManager";
        let reply = self
            .call(path, manager, "GetManagedObjects", None, timeout_ms)
            .await?;
        Ok(objects(&reply))
    }

    /// Calls `on_signal` for every signal the service emits, until the
    /// subscription is dropped.
    pub fn on_signal(&self, on_signal: impl Fn() + 'static) -> gio::SignalSubscription {
        let flags = gio::DBusSignalFlags::NONE;
        self.conn
            .subscribe_to_signal(Some(self.name), None, None, None, None, flags, move |_| {
                on_signal()
            })
    }

    /// Calls `on_removed` with the path of each object that loses interfaces
    /// in the service's object manager.
    pub fn on_removed(&self, on_removed: impl Fn(&str) + 'static) -> gio::SignalSubscription {
        self.conn.subscribe_to_signal(
            Some(self.name),
            Some("org.freedesktop.DBus.ObjectManager"),
            Some("InterfacesRemoved"),
            None,
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let object = signal.parameters.try_child_value(0);
                if let Some(path) = object.as_ref().and_then(|path| path.str()) {
                    on_removed(path);
                }
            },
        )
    }

    /// Calls `on_change` when the service appears, disappears or restarts.
    pub fn on_owner_change(&self, on_change: impl Fn() + 'static) -> gio::SignalSubscription {
        self.conn.subscribe_to_signal(
            Some(BUS),
            Some(BUS),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(self.name),
            gio::DBusSignalFlags::NONE,
            move |_| on_change(),
        )
    }
}

/// The service was too busy to answer in time, which says nothing about its
/// state, unlike a refusal.
pub fn timed_out(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::TimedOut)
}

/// The service is not running: nobody owns its name.
pub fn not_running(error: &glib::Error) -> bool {
    error.matches(gio::DBusError::NameHasNoOwner)
}

/// `value` as a `T`, when that is its type. glib's own conversions of
/// maps take the type for granted and panic on another.
pub fn typed<T: FromVariant + StaticVariantType>(value: &Variant) -> Option<T> {
    let matches = value.is_type(&T::static_variant_type());
    if matches { value.get() } else { None }
}

/// Reads a GetManagedObjects reply, `(a{oa{sa{sv}}})`; anything else is
/// no objects.
pub fn objects(reply: &Variant) -> Objects {
    let (objects,) = typed::<(BTreeMap<ObjectPath, Interfaces>,)>(reply).unwrap_or_default();
    objects
        .into_iter()
        .map(|(path, interfaces)| (path.into(), interfaces))
        .collect()
}

/// The property `name`, when it is there and a `T`.
pub fn prop<T: FromVariant + StaticVariantType>(props: &Props, name: &str) -> Option<T> {
    typed(props.get(name)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_managed_objects() {
        let text = "(@a{oa{sa{sv}}} {'/b': {'net.connman.iwd.Device': {'Name': <'wlan0'>, 'Powered': <true>}}, \
                    '/a': {'net.connman.iwd.Daemon': {}}},)";
        let objects = objects(&Variant::parse(None, text).unwrap());
        assert_eq!(objects.keys().collect::<Vec<_>>(), ["/a", "/b"]);
        let device = &objects["/b"]["net.connman.iwd.Device"];
        assert_eq!(prop::<String>(device, "Name").as_deref(), Some("wlan0"));
        assert_eq!(prop::<bool>(device, "Powered"), Some(true));
        // A value of another type, or none, reads as missing.
        assert_eq!(prop::<bool>(device, "Name"), None);
        assert_eq!(prop::<bool>(device, "Mode"), None);
        assert!(objects["/a"]["net.connman.iwd.Daemon"].is_empty());
    }

    #[test]
    fn other_replies_hold_no_objects() {
        for text in ["(<'text'>,)", "([1, 2],)", "({'not a path': 1},)", "()"] {
            assert!(objects(&Variant::parse(None, text).unwrap()).is_empty());
        }
    }
}
