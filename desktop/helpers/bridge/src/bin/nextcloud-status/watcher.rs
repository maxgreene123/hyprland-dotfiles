//! Follows the client: reloads after its signals and when it comes or
//! goes, one reload at a time, and holds its recent-files menu open while
//! a panel watches.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gio::prelude::*;
use glib::Variant;
use glib::variant::Signature;
use serde::Serialize;
use shell_bridge::dbus::{Objects, Props, Service, prop, typed};

use crate::recent::{Row, recent_files};

const NAME: &str = "com.nextcloudgmbh.Nextcloud";
const ROOT: &str = "/com/nextcloudgmbh/Nextcloud";
const ACCOUNT: &str = "org.freedesktop.CloudProviders.Account";
const ACTIONS: &str = "org.gtk.Actions";
const MENUS: &str = "org.gtk.Menus";
/// A call the client has not answered by then is given up as slow.
const TIMEOUT_MS: i32 = 2_000;
/// Progress updates come in bursts; reload once after them.
const SETTLE: Duration = Duration::from_millis(300);

/// A line of output: the first synced folder's account and its
/// properties, or the defaults without one.
#[derive(Clone, Default, PartialEq, Serialize)]
struct State {
    running: bool,
    account: String,
    path: String,
    status: i32,
    details: String,
    paused: bool,
    recent: Vec<Row>,
}

/// A Start reply, `(a(uuaa{sv}))`: the items of each (group, menu).
type Menus = Vec<(u32, u32, Vec<Props>)>;

/// The first submenu link: the client's recent files.
fn link(menus: &Menus) -> Option<(u32, u32)> {
    let mut items = menus.iter().flat_map(|(_, _, items)| items);
    items.find_map(|item| prop(item, ":submenu"))
}

fn items(menus: &Menus, link: (u32, u32)) -> &[Props] {
    let menu = menus
        .iter()
        .find(|(group, menu, _)| (*group, *menu) == link);
    menu.map_or(&[], |(_, _, items)| items)
}

/// Describe's reply for the pause action, `((bgav))`: paused when its
/// state is true.
fn paused(reply: &Variant) -> bool {
    typed::<((bool, Signature, Vec<Variant>),)>(reply)
        .and_then(|((_, _, state),)| typed(state.first()?))
        .unwrap_or(false)
}

/// No answer in time says nothing about the client's state, unlike a
/// refusal.
fn slow(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::TimedOut)
}

pub struct Watcher {
    client: Service,
    running: Cell<bool>,
    watching: Cell<bool>,
    pending: RefCell<Option<glib::SourceId>>,
    // One reload waits on the client at a time; one asked for meanwhile runs after it.
    busy: Cell<bool>,
    again: Cell<bool>,
    recent: RefCell<Vec<Row>>,
    paused: Cell<bool>,
    /// (account, menu groups) subscribed while watching: the client signals
    /// menu changes only to subscribers.
    held: RefCell<Option<(String, Vec<u32>)>>,
    last: RefCell<Option<State>>,
    _signals: gio::SignalSubscription,
}

impl Watcher {
    pub fn new(conn: gio::DBusConnection) -> Rc<Self> {
        let client = Service { conn, name: NAME };
        let watcher = Rc::new_cyclic(|weak: &Weak<Self>| {
            // The client owns its name before it exports its accounts, so reload on
            // any of its signals, not only when the name appears.
            let weak = weak.clone();
            let signals = client.on_signal(move || {
                if let Some(watcher) = weak.upgrade() {
                    watcher.schedule(SETTLE);
                }
            });
            Watcher {
                client,
                running: Cell::new(false),
                watching: Cell::new(false),
                pending: RefCell::default(),
                busy: Cell::new(false),
                again: Cell::new(false),
                recent: RefCell::default(),
                paused: Cell::new(false),
                held: RefCell::default(),
                last: RefCell::default(),
                _signals: signals,
            }
        });
        let (appeared, vanished) = (watcher.clone(), watcher.clone());
        gio::bus_watch_name_on_connection(
            &watcher.client.conn,
            NAME,
            gio::BusNameWatcherFlags::NONE,
            move |_, _, _| {
                appeared.running.set(true);
                appeared.schedule(SETTLE);
            },
            move |_, _| {
                // Its subscriptions went with it.
                vanished.running.set(false);
                vanished.held.take();
                vanished.recent.take();
                vanished.schedule(SETTLE);
            },
        );
        watcher
    }

    /// A line from the shell: "watch on" or "watch off"; others are ignored.
    pub fn command(self: &Rc<Self>, line: &[u8]) {
        let on = match line.trim_ascii() {
            b"watch on" => true,
            b"watch off" => false,
            _ => return,
        };
        if self.watching.replace(on) == on {
            return;
        }
        if on {
            self.schedule(Duration::ZERO);
        } else {
            self.release();
        }
    }

    /// Reloads after `delay`. A pending reload absorbs a delayed request;
    /// an immediate one replaces it.
    fn schedule(self: &Rc<Self>, delay: Duration) {
        let mut pending = self.pending.borrow_mut();
        if pending.is_some() && !delay.is_zero() {
            return;
        }
        if let Some(source) = pending.take() {
            source.remove();
        }
        let watcher = self.clone();
        *pending = Some(glib::timeout_add_local_once(delay, move || {
            // This timer has fired; it must not be removed again.
            watcher.pending.take();
            glib::spawn_future_local(watcher.reload());
        }));
    }

    async fn reload(self: Rc<Self>) {
        if self.busy.replace(true) {
            self.again.set(true);
            return;
        }
        if let Some(state) = self.read().await
            && self.last.borrow().as_ref() != Some(&state)
        {
            shell_bridge::emit(&state);
            self.last.replace(Some(state));
        }
        self.busy.set(false);
        if self.again.replace(false) {
            self.schedule(Duration::ZERO);
        }
    }

    /// The client's state now. None when it is too busy to say: what was
    /// shown stays, and its next signal reloads.
    async fn read(&self) -> Option<State> {
        let mut state = State {
            running: self.running.get(),
            ..State::default()
        };
        if !state.running {
            return Some(state);
        }
        let objects = match self.client.objects(ROOT, TIMEOUT_MS).await {
            Ok(objects) => objects,
            Err(error) if slow(&error) => return None,
            Err(_) => Objects::new(),
        };
        let account = objects
            .iter()
            .find_map(|(path, interfaces)| Some((path, interfaces.get(ACCOUNT)?)));
        let Some((account, properties)) = account else {
            // Signed out, or not exported yet.
            self.release();
            self.recent.take();
            return Some(state);
        };
        state.account = account.clone();
        state.path = prop(properties, "Path").unwrap_or_default();
        state.status = prop(properties, "Status").unwrap_or_default();
        state.details = prop(properties, "StatusDetails").unwrap_or_default();
        let pause = Some(("pause",).to_variant());
        let describe = self
            .client
            .call(account, ACTIONS, "Describe", pause, TIMEOUT_MS);
        match describe.await {
            Ok(reply) => self.paused.set(paused(&reply)),
            Err(error) if slow(&error) => {}
            Err(_) => self.paused.set(false),
        }
        state.paused = self.paused.get();
        if self.watching.get() {
            self.read_recent(account, &state.path).await;
        }
        state.recent = self.recent.borrow().clone();
        Some(state)
    }

    /// Start returns a menu group's contents and subscribes to it; End drops
    /// the subscription. None when the client did not answer.
    async fn start(&self, account: &str, group: u32) -> Option<Menus> {
        let groups = Some((vec![group],).to_variant());
        let start = self
            .client
            .call(account, MENUS, "Start", groups, TIMEOUT_MS);
        match start.await {
            Ok(reply) => Some(typed::<(Menus,)>(&reply).unwrap_or_default().0),
            Err(error) => {
                if slow(&error) {
                    // The client still subscribes us when it gets to the call; an End queued after it undoes that.
                    self.end(account, &[group]);
                }
                None
            }
        }
    }

    /// Sent at once, so it follows the Start it undoes; nothing waits for
    /// its reply.
    fn end(&self, account: &str, groups: &[u32]) {
        self.client.conn.call(
            Some(NAME),
            account,
            MENUS,
            "End",
            Some(&(groups.to_vec(),).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            TIMEOUT_MS,
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    /// Reads the root menu, then the recent-files submenu it links to, and
    /// holds what it started. A menu that does not read leaves the rows.
    async fn read_recent(&self, account: &str, root: &str) {
        let Some(menus) = self.start(account, 0).await else {
            return;
        };
        let mut groups = vec![0];
        let rows = match link(&menus) {
            Some(link) if link.0 != 0 => {
                let more = self.start(account, link.0).await;
                groups.extend(more.is_some().then_some(link.0));
                more.map(|more| recent_files(items(&more, link), root))
            }
            Some(link) => Some(recent_files(items(&menus, link), root)),
            None => Some(Vec::new()),
        };
        // Keeps the groups just started while watching, then ends the ones held before.
        let previous = self.held.take();
        if self.watching.get() {
            self.held.replace(Some((account.to_owned(), groups)));
        } else {
            self.end(account, &groups);
        }
        if let Some((account, groups)) = previous {
            self.end(&account, &groups);
        }
        if let Some(rows) = rows {
            self.recent.replace(rows);
        }
    }

    fn release(&self) {
        if let Some((account, groups)) = self.held.take() {
            self.end(&account, &groups);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn stopped_client_line() {
        assert_eq!(
            serde_json::to_value(State::default()).unwrap(),
            json!({
                "running": false, "account": "", "path": "", "status": 0,
                "details": "", "paused": false, "recent": []
            })
        );
    }

    #[test]
    fn menus_find_the_recent_files_link() {
        let reply = Variant::parse(
            None,
            "([(uint32 0, uint32 0, [{':section': <(uint32 0, uint32 1)>}, {':section': <(uint32 0, uint32 2)>}]), \
               (0, 1, [{'label': <'Open Nextcloud Desktop'>, 'action': <'cloudprovider.openmaindialog'>}]), \
               (0, 2, [{'label': <'Wrong type'>, ':submenu': <(2, 0)>}, \
                       {'label': <'Recently changed'>, ':submenu': <(uint32 1, uint32 0)>}])],)",
        );
        let (menus,) = typed::<(Menus,)>(&reply.unwrap()).unwrap();
        assert_eq!(link(&menus), Some((1, 0)));
        let open: Option<String> = prop(&items(&menus, (0, 1))[0], "label");
        assert_eq!(open.as_deref(), Some("Open Nextcloud Desktop"));
        assert!(items(&menus, (1, 0)).is_empty());
        assert_eq!(link(&Menus::new()), None);
    }

    #[test]
    fn describe_reply_gives_pause() {
        let describe = |text: &str| paused(&Variant::parse(None, text).unwrap());
        assert!(describe("((true, signature '', [<true>]),)"));
        assert!(!describe("((true, signature '', [<false>]),)"));
        assert!(!describe("((true, signature '', @av []),)"));
        assert!(!describe("((true, signature '', [<'yes'>]),)"));
        assert!(!describe("('unexpected',)"));
        assert!(!describe("({'a': 1},)"));
    }
}
