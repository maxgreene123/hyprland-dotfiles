//! Re-exports another client's accounts, named after their folder, with
//! the client's own menu and actions.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use crate::cloudproviders::{AccountExporter, ProviderExporter, Status};
use crate::{DEBOUNCE, TIMEOUT_MS, bind};

const ACCOUNT: &str = "org.freedesktop.CloudProviders.Account";
const BUS: &str = "org.freedesktop.DBus";
const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
/// How long after a call the client was too slow for it is asked again.
const RETRY: Duration = Duration::from_secs(10);

pub struct Mirror {
    this: Weak<Self>,
    bus: gio::DBusConnection,
    provider: ProviderExporter,
    name: &'static str,
    path: &'static str,
    /// The client's account path and its copy, in the order they came.
    accounts: RefCell<Vec<(String, AccountExporter)>>,
    /// Paths of objects the client has removed since the last reload. One
    /// that is back by then has a new menu and new actions there.
    removed: RefCell<Vec<String>>,
    /// Copies are numbered across client restarts.
    count: Cell<u32>,
    pending: Cell<bool>,
    /// The client was too slow and is to be asked again.
    late: Cell<bool>,
    _signals: [gio::SignalSubscription; 3],
}

impl Mirror {
    pub fn new(
        bus: &gio::DBusConnection,
        provider: &ProviderExporter,
        name: &'static str,
        path: &'static str,
    ) -> Rc<Self> {
        let mirror = Rc::new_cyclic(|this: &Weak<Self>| {
            let subscribe = |sender, member, arg0, on_signal: fn(&Self)| {
                let on_signal = bind(this, on_signal);
                let flags = gio::DBusSignalFlags::NONE;
                bus.subscribe_to_signal(Some(sender), None, member, None, arg0, flags, move |_| {
                    on_signal()
                })
            };
            // The client owns its name before it exports its accounts, so
            // reload on its signals too, not only when it comes or goes.
            let signals = [
                subscribe(name, None, None, Self::schedule),
                subscribe(BUS, Some("NameOwnerChanged"), Some(name), Self::clear),
                bus.subscribe_to_signal(
                    Some(name),
                    Some(MANAGER),
                    Some("InterfacesRemoved"),
                    None,
                    None,
                    gio::DBusSignalFlags::NONE,
                    {
                        let this = this.clone();
                        move |signal| {
                            let object = signal.parameters.try_child_value(0);
                            if let Some(this) = this.upgrade()
                                && let Some(path) = object.as_ref().and_then(|path| path.str())
                            {
                                this.removed.borrow_mut().push(path.to_owned());
                            }
                        }
                    },
                ),
            ];
            Self {
                this: this.clone(),
                bus: bus.clone(),
                provider: provider.clone(),
                name,
                path,
                accounts: RefCell::default(),
                removed: RefCell::default(),
                count: Cell::default(),
                pending: Cell::default(),
                late: Cell::default(),
                _signals: signals,
            }
        });
        mirror.schedule();
        mirror
    }

    /// The client came, went or restarted: one that restarted needs fresh
    /// menu and action proxies.
    fn clear(&self) {
        for (_, account) in self.accounts.take() {
            self.provider.remove_account(&account);
        }
        self.schedule();
    }

    /// Progress updates come in bursts; reload once after them.
    fn schedule(&self) {
        if !self.pending.replace(true) {
            glib::timeout_add_local_once(DEBOUNCE, bind(&self.this, Self::reload));
        }
    }

    fn retry(&self) {
        self.late.set(false);
        self.schedule();
    }

    fn reload(&self) {
        self.pending.set(false);
        let Some(found) = self.remote_accounts() else {
            // Its last signal may have come before it answers again. One
            // timer at a time, since each call can block for TIMEOUT_MS.
            if !self.late.replace(true) {
                glib::timeout_add_local_once(RETRY, bind(&self.this, Self::retry));
            }
            return;
        };
        let removed = self.removed.take();
        let listed = |path: &String| found.iter().any(|(p, _)| p == path);
        let mut accounts = self.accounts.borrow_mut();
        let gone = accounts.extract_if(.., |(path, _)| removed.contains(path) || !listed(path));
        let mut back = false;
        for (path, account) in gone {
            self.provider.remove_account(&account);
            back |= listed(&path);
        }
        if back {
            // Added by the next reload: until the main loop has let go of
            // the old menu proxy, gio gives the same one for the path.
            return self.schedule();
        }
        for (path, properties) in found {
            let index = match accounts.iter().position(|(known, _)| *known == path) {
                Some(index) => index,
                None => {
                    self.count.set(self.count.get() + 1);
                    let id = format!("Mirror{}", self.count.get());
                    let account = AccountExporter::new(&self.provider, &id);
                    let menu = gio::DBusMenuModel::get(&self.bus, Some(self.name), &path);
                    account.set_menu_model(&menu);
                    let actions = gio::DBusActionGroup::get(&self.bus, Some(self.name), &path);
                    account.set_action_group(&actions);
                    accounts.push((path, account));
                    accounts.len() - 1
                }
            };
            copy(&accounts[index].1, &properties);
        }
    }

    /// The client's account objects and their properties, in its order;
    /// none while it is not running. None when it is too busy to answer:
    /// its entries stay.
    fn remote_accounts(&self) -> Option<Vec<(String, glib::VariantDict)>> {
        let reply = self.bus.call_sync(
            Some(self.name),
            self.path,
            MANAGER,
            "GetManagedObjects",
            None,
            Some(glib::VariantTy::new("(a{oa{sa{sv}}})").expect("valid reply type")),
            gio::DBusCallFlags::NO_AUTO_START,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
        );
        let reply = match reply {
            Ok(reply) => reply,
            Err(err) if err.matches(gio::IOErrorEnum::TimedOut) => return None,
            Err(_) => return Some(Vec::new()),
        };
        let accounts = reply
            .child_value(0)
            .iter()
            .filter_map(|object| {
                let path = object.child_value(0).str()?.to_owned();
                let account = object
                    .child_value(1)
                    .iter()
                    .find(|interface| interface.child_value(0).str() == Some(ACCOUNT))?;
                Some((path, glib::VariantDict::new(Some(&account.child_value(1)))))
            })
            .collect();
        Some(accounts)
    }
}

/// Copies one account's properties, named after its folder.
fn copy(account: &AccountExporter, properties: &glib::VariantDict) {
    let text = |key| {
        properties
            .lookup_value(key, Some(glib::VariantTy::STRING))
            .and_then(|value| value.str().map(str::to_owned))
    };
    let folder = text("Path").unwrap_or_default();
    let base = folder
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let name = match base {
        "" => text("Name").unwrap_or_default(),
        base => base.to_owned(),
    };
    account.set_name(&name);
    account.set_path(&folder);
    let status = properties
        .lookup_value("Status", Some(glib::VariantTy::INT32))
        .and_then(|value| value.get::<i32>());
    account.set_status(status.unwrap_or(Status::Invalid as i32));
    account.set_status_details(&text("StatusDetails").unwrap_or_default());
    let icon = text("Icon").filter(|icon| !icon.is_empty());
    if let Ok(icon) = gio::Icon::for_string(icon.as_deref().unwrap_or("folder-remote")) {
        account.set_icon(&icon);
    }
}
