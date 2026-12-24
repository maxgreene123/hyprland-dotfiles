//! The helpers against services that are slow to answer, and without a bus.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::{self, sleep};
use std::time::Duration;

use common::{Bus, Call, Helper, bus_call, changed, parse, sleeps, within};
use glib::Variant;
use glib::prelude::*;
use glib::variant::ObjectPath;
use serde_json::{Value, json};

const IWD_DEVICE: &str = "/net/connman/iwd/0/4";
const NEXTCLOUD: &str = "com.nextcloudgmbh.Nextcloud";
const ACCOUNT: &str = "/com/nextcloudgmbh/Nextcloud/Folder/0";

type Interfaces = HashMap<String, HashMap<String, Variant>>;

/// What a fake service answers with; None keeps it from answering.
type Shared<T> = Arc<Mutex<Option<T>>>;

fn set<T>(shared: &Shared<T>, value: Option<T>) {
    *shared.lock().unwrap() = value;
}

/// GetManagedObjects' reply for a station in `state`.
fn iwd_objects(state: &str) -> Variant {
    parse(&format!(
        "({{objectpath '{IWD_DEVICE}': {{\
           'net.connman.iwd.Device': {{'Powered': <true>, 'Mode': <'station'>}}, \
           'net.connman.iwd.Station': {{'State': <'{state}'>}}}}}},)"
    ))
}

/// desktop-bridge with its buses at `address`.
fn bridge(address: &str) -> Helper {
    Helper::start(
        Command::new(env!("CARGO_BIN_EXE_desktop-bridge"))
            .env("DBUS_SYSTEM_BUS_ADDRESS", address)
            .env("DBUS_SESSION_BUS_ADDRESS", address),
    )
}

#[test]
fn iwd_too_busy_to_answer_is_not_gone() {
    let bus = Bus::new("iwd-busy");
    let state = Shared::default();
    set(&state, Some("connected"));
    let iwd = bus.serve("net.connman.iwd", {
        let state = state.clone();
        move |_, _| state.lock().unwrap().map(iwd_objects)
    });
    let bridge = bridge(&bus.address);
    let wifi = |seconds| {
        let line = bridge.line(seconds, |line| line["event"] == "wifi")?;
        Some((
            line["data"]["available"].clone(),
            line["data"]["state"].clone(),
        ))
    };
    assert_eq!(wifi(5.0), Some((json!(true), json!("connected"))));
    // Reads are given up after 4 s.
    set(&state, None);
    changed(&iwd, IWD_DEVICE);
    assert_eq!(wifi(5.0), None);
    set(&state, Some("disconnected"));
    changed(&iwd, IWD_DEVICE);
    assert_eq!(wifi(5.0), Some((json!(true), json!("disconnected"))));
}

/// It changes, is too busy when the change is read, and has no signal left to
/// send when it is free again.
#[test]
fn an_iwd_too_busy_to_answer_is_asked_again() {
    let bus = Bus::new("iwd-asked-again");
    let state = Shared::default();
    set(&state, Some("connected"));
    let iwd = bus.serve("net.connman.iwd", {
        let state = state.clone();
        move |_, _| state.lock().unwrap().map(iwd_objects)
    });
    let bridge = bridge(&bus.address);
    let shown = |state: &'static str| move |line: &Value| line["data"]["state"] == state;
    assert!(bridge.line(5.0, shown("connected")).is_some());
    set(&state, None);
    changed(&iwd, IWD_DEVICE);
    sleep(Duration::from_secs(1));
    set(&state, Some("disconnected"));
    assert!(bridge.line(10.0, shown("disconnected")).is_some());
}

/// A re-read is on its way when the shell turns Wi-Fi off, and iwd answers
/// it last, with the state from before.
#[test]
fn an_older_iwd_answer_does_not_undo_a_newer_one() {
    let bus = Bus::new("iwd-order");
    let (sender, calls) = channel();
    let iwd = bus.serve_calls("net.connman.iwd", move |call| sender.send(call).unwrap());
    let mut bridge = bridge(&bus.address);
    let next = |method: &str| -> Call {
        let call = calls.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(call.method, method);
        call
    };
    let wifi = |state: &'static str| {
        move |line: &Value| line["event"] == "wifi" && line["data"]["state"] == state
    };
    next("GetManagedObjects").reply(&iwd_objects("connected"));
    assert!(bridge.line(5.0, wifi("connected")).is_some());
    changed(&iwd, IWD_DEVICE);
    let older = next("GetManagedObjects");
    bridge.send(r#"{"id":1,"op":"wifi.power","enabled":false}"#);
    next("Set").reply(&parse("()"));
    next("GetManagedObjects").reply(&iwd_objects("disconnected"));
    assert!(bridge.line(5.0, wifi("disconnected")).is_some());
    older.reply(&iwd_objects("connected"));
    assert_eq!(bridge.line(1.0, wifi("connected")), None);
}

/// A dongle is pulled out and put in again, which gives it another path; iwd
/// stops and starts. All among 200 networks, one with a name at its longest,
/// of what a line of JSON or a shell could trip over.
#[test]
fn iwd_and_its_device_come_and_go() {
    const NAME: &str = "\"a\\b\"\n\t\u{1}\u{2028}<b>é\u{301}\u{fffd}👩\u{200d}👧 $(x)";
    let objects = |device: &str| {
        let mut objects: Vec<(ObjectPath, Interfaces)> = Vec::new();
        let mut add = |path: String, name: &str, props: Vec<(&str, Variant)>| {
            let props = props.into_iter().map(|(key, value)| (key.into(), value));
            let interface = format!("net.connman.iwd.{name}");
            let path = ObjectPath::try_from(path).unwrap();
            match objects.iter_mut().find(|(known, _)| *known == path) {
                Some((_, interfaces)) => interfaces.insert(interface, props.collect()),
                None => {
                    objects.push((path, HashMap::from([(interface, props.collect())])));
                    None
                }
            };
        };
        let network = |number| format!("{device}/network{number}_psk");
        let connected = ObjectPath::try_from(network(7)).unwrap().to_variant();
        let state = [
            ("State", "connected".to_variant()),
            ("ConnectedNetwork", connected),
        ];
        add(
            device.into(),
            "Device",
            vec![("Powered", true.to_variant())],
        );
        add(device.into(), "Station", state.into());
        for number in 0..200 {
            let name = if number == 7 { NAME } else { "another network" };
            add(
                network(number),
                "Network",
                vec![("Name", name.to_variant())],
            );
        }
        (objects.into_iter().collect::<HashMap<_, _>>(),).to_variant()
    };
    assert!(NAME.len() >= 32);
    let bus = Bus::new("iwd-comes-and-goes");
    let reply = Arc::new(Mutex::new(objects("/net/connman/iwd/0/4")));
    let serve = || {
        let reply = reply.clone();
        bus.serve("net.connman.iwd", move |method, args| match method {
            "GetManagedObjects" => Some(reply.lock().unwrap().clone()),
            _ => args,
        })
    };
    let mut iwd = serve();
    let mut bridge = bridge(&bus.address);
    let shows = |bridge: &Helper, available: bool, network: Value| {
        let line = bridge.line(5.0, |line| line["event"] == "wifi").unwrap();
        assert_eq!(line["data"]["available"], available, "{line}");
        assert_eq!(line["data"]["network"], network, "{line}");
    };
    shows(&bridge, true, json!(NAME));
    let none = parse("(@a{oa{sa{sv}}} {},)");
    for device in ["/net/connman/iwd/0/9", "/net/connman/iwd/1/3"] {
        *reply.lock().unwrap() = none.clone();
        changed(&iwd, "/");
        shows(&bridge, false, Value::Null);
        bridge.send(r#"{"id":1,"op":"wifi.power","enabled":true}"#);
        let refused = bridge.line(5.0, |line| line["id"] == 1).unwrap();
        assert_eq!(refused["error"], "No Wi-Fi device.");
        *reply.lock().unwrap() = objects(device);
        changed(&iwd, "/");
        shows(&bridge, true, json!(NAME));
        iwd.close_sync(gio::Cancellable::NONE).unwrap();
        shows(&bridge, false, Value::Null);
        iwd = serve();
        shows(&bridge, true, json!(NAME));
    }
}

/// The shell hangs, then goes. The helper sleeps while nobody reads, still
/// ends with the last state, and exits once its output is closed.
#[test]
fn a_shell_that_does_not_read_is_waited_for() {
    let bus = Bus::new("unread");
    let state = Shared::default();
    set(&state, Some("connected"));
    let iwd = bus.serve("net.connman.iwd", {
        let state = state.clone();
        move |_, _| state.lock().unwrap().map(iwd_objects)
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_desktop-bridge"))
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // More replies than a pipe holds.
    let mut stdin = child.stdin.take().unwrap();
    let requests = thread::spawn(move || {
        for _ in 0..2000 {
            stdin.write_all(b"{\"id\":1,\"op\":\"none\"}\n").unwrap();
        }
        stdin
    });
    sleep(Duration::from_millis(500));
    set(&state, Some("roaming"));
    changed(&iwd, IWD_DEVICE);
    let before = sleeps(child.id());
    sleep(Duration::from_secs(1));
    // Told of the change; the main thread is still waiting to write.
    assert!(sleeps(child.id()) - before < 5);
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let last = stdout
        .by_ref()
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
        .find(|line| line["data"]["state"] == "roaming");
    assert!(last.is_some());
    let _stdin = requests.join().unwrap();
    drop(stdout);
    set(&state, Some("connected"));
    changed(&iwd, IWD_DEVICE);
    let mut status = None;
    within(5.0, || {
        status = child.try_wait().unwrap();
        status.is_some()
    });
    let _ = child.kill();
    assert_eq!(status.unwrap().code(), Some(1));
}

#[test]
fn stats_come_only_while_they_are_watched() {
    let bus = Bus::new("stats");
    let mut bridge = bridge(&bus.address);
    let stats = |line: &Value| line["event"] == "stats";
    let watch = |bridge: &mut Helper, enabled: bool| {
        bridge.send(&format!(r#"{{"op":"stats.watch","enabled":{enabled}}}"#));
    };
    // They start off.
    assert_eq!(bridge.line(1.0, stats), None);
    for enabled in [true, false, true, true, false, true] {
        watch(&mut bridge, enabled);
    }
    // One soon, and only one until the next interval's.
    let first = bridge.line(1.0, stats).unwrap();
    assert!(first["data"]["cpu"].as_u64().unwrap() <= 100, "{first}");
    assert_eq!(bridge.line(4.0, stats), None);
    assert!(bridge.line(2.0, stats).is_some());
    watch(&mut bridge, false);
    // The reply.
    assert!(bridge.line(1.0, |line| line["ok"] == true).is_some());
    sleep(Duration::from_millis(200));
    let sleeps = bridge.sleeps();
    assert_eq!(bridge.line(6.0, |_| true), None);
    assert_eq!(bridge.sleeps(), sleeps, "woken while off");
    watch(&mut bridge, true);
    assert!(bridge.line(1.0, stats).is_some());
}

/// As when the bus restarts, which ends the bridge, and is not back when
/// the shell starts it again.
#[test]
fn a_system_bus_that_comes_late_is_found() {
    let socket = std::env::temp_dir().join(format!("helpers-late-{}", std::process::id()));
    let address = format!("unix:path={}", socket.display());
    let mut bridge = bridge(&address);
    let wifi = |line: &Value| line["event"] == "wifi";
    let off = bridge.line(5.0, wifi).unwrap();
    assert_eq!(off["data"]["available"], false);
    let bus = Bus::listening("late", &address);
    let _iwd = bus.serve("net.connman.iwd", |method, _| match method {
        "GetManagedObjects" => Some(iwd_objects("connected")),
        _ => Some(parse("()")),
    });
    let found = bridge.line(10.0, |line| wifi(line) && line["data"]["available"] == true);
    bridge.send(r#"{"id":1,"op":"wifi.power","enabled":true}"#);
    let answer = bridge.line(5.0, |line| line["id"] == 1);
    assert!(found.is_some());
    assert_eq!(answer.unwrap()["ok"], true);
}

/// The Nextcloud client with one folder in the shared state: its status,
/// whether it is paused and its recent file. It does not answer the method
/// `busy` names.
#[derive(Clone, Copy)]
struct Client {
    status: i32,
    paused: bool,
    file: &'static str,
    busy: &'static str,
}

fn answer(client: Client, method: &str, args: Option<Variant>) -> Option<Variant> {
    let Client {
        status,
        paused,
        file,
        busy,
    } = client;
    if method == busy {
        return None;
    }
    let text = match method {
        "GetManagedObjects" => format!(
            "({{objectpath '{ACCOUNT}': {{'org.freedesktop.CloudProviders.Account': \
               {{'Path': <'/n'>, 'Status': <{status}>}}}}}},)"
        ),
        "Describe" => format!("((true, signature '', [<{paused}>]),)"),
        "Start" if args? == parse("([uint32 0],)") => {
            "([(uint32 0, uint32 0, [{':submenu': <(uint32 1, uint32 0)>}])],)".into()
        }
        "Start" => {
            format!("([(uint32 1, uint32 0, [{{'label': <'{file} (Uploaded, 1:00)'>}}])],)")
        }
        _ => "()".into(),
    };
    Some(parse(&text))
}

fn nextcloud(bus: &Bus, client: &Arc<Mutex<Client>>) -> (gio::DBusConnection, Helper) {
    let client = client.clone();
    let conn = bus.serve(NEXTCLOUD, move |method, args| {
        answer(*client.lock().unwrap(), method, args)
    });
    (conn, nextcloud_status(bus))
}

fn nextcloud_status(bus: &Bus) -> Helper {
    Helper::start(
        Command::new(env!("CARGO_BIN_EXE_nextcloud-status"))
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.address),
    )
}

/// The menu of an account object, as GMenuExporter has it: it counts the
/// subscriptions to each group, and they go with the object.
struct Menu {
    file: &'static str,
    held: [u32; 2],
    starts: u32,
}

impl Menu {
    fn new(file: &'static str) -> Self {
        Menu {
            file,
            held: [0; 2],
            starts: 0,
        }
    }

    fn answer(&mut self, method: &str, args: Option<Variant>) -> Variant {
        let groups = args.as_ref().and_then(|args| args.get::<(Vec<u32>,)>());
        for group in groups.unwrap_or_default().0 {
            let held = &mut self.held[group as usize];
            if method == "Start" {
                *held += 1;
                self.starts += 1;
            } else {
                *held = held.saturating_sub(1);
            }
        }
        let client = Client {
            status: 1,
            paused: false,
            file: self.file,
            busy: "",
        };
        answer(client, method, args).unwrap()
    }

    /// Its account object goes, and one with `file` comes at the same path.
    fn replace(&mut self, conn: &gio::DBusConnection, file: &'static str) {
        let account = "org.freedesktop.CloudProviders.Account";
        let removed = format!("(objectpath '{ACCOUNT}', ['{account}'])");
        let added = format!("(objectpath '{ACCOUNT}', {{'{account}': @a{{sv}} {{}}}})");
        for (signal, body) in [("InterfacesRemoved", removed), ("InterfacesAdded", added)] {
            let root = "/com/nextcloudgmbh/Nextcloud";
            let manager = "org.freedesktop.DBus.ObjectManager";
            conn.emit_signal(None, root, manager, signal, Some(&parse(&body)))
                .unwrap();
        }
        *self = Menu::new(file);
    }

    /// The recent files change, which only a subscriber is told.
    fn change(&mut self, conn: &gio::DBusConnection, file: &'static str) {
        self.file = file;
        if self.held[1] > 0 {
            let body = parse("([(uint32 1, uint32 0, uint32 0, uint32 1, @aa{sv} [])],)");
            conn.emit_signal(None, ACCOUNT, "org.gtk.Menus", "Changed", Some(&body))
                .unwrap();
        }
    }
}

/// The client changes, is too busy for one of the calls that read the
/// change, and has no signal left to send when it is free again.
#[test]
fn a_client_too_busy_to_answer_is_asked_again() {
    let shown = |line: &Value| {
        let file = line["recent"][0]["name"].clone();
        json!([line["status"], line["paused"], file])
    };
    let cases = ["GetManagedObjects", "Describe", "Start"].map(|busy| {
        std::thread::spawn(move || {
            let bus = Bus::new(&format!("client-busy-{busy}"));
            let before = Client {
                status: 2,
                paused: true,
                file: "a",
                busy: "",
            };
            let client = Arc::new(Mutex::new(before));
            let (conn, mut helper) = nextcloud(&bus, &client);
            helper.send("watch on");
            let first = helper.line(5.0, |line| shown(line) == json!([2, true, "a"]));
            assert!(first.is_some(), "{busy}");
            let after = Client {
                status: 1,
                paused: false,
                file: "b",
                busy,
            };
            *client.lock().unwrap() = after;
            changed(&conn, ACCOUNT);
            sleep(Duration::from_secs(3));
            client.lock().unwrap().busy = "";
            let caught_up = helper.line(8.0, |line| shown(line) == json!([1, false, "b"]));
            assert!(caught_up.is_some(), "{busy}");
        })
    });
    for case in cases {
        case.join().unwrap();
    }
}

/// A client that restarts while the menu of recent files is read: the old
/// one gives up its name, then answers. Ending what it started does not undo
/// what is started on the new one.
#[test]
fn a_restarted_client_is_followed() {
    let bus = Bus::new("client-restarts");
    let (sender, calls) = channel::<Call>();
    let old = bus.serve_calls(NEXTCLOUD, move |call| sender.send(call).unwrap());
    let mut helper = nextcloud_status(&bus);
    helper.send("watch on");
    let mut menu = Menu::new("old");
    let mut respond = |call: &Call| call.reply(&menu.answer(&call.method, call.args.clone()));
    let submenu = loop {
        let call = calls.recv_timeout(Duration::from_secs(5)).unwrap();
        if call.method == "Start" && call.args == Some(parse("([uint32 1],)")) {
            break call;
        }
        respond(&call);
    };
    bus_call(&old, "ReleaseName", Some((NEXTCLOUD,).to_variant()));
    let menu = Arc::new(Mutex::new(Menu::new("new")));
    let _new = bus.serve(NEXTCLOUD, {
        let menu = menu.clone();
        move |method, args| Some(menu.lock().unwrap().answer(method, args))
    });
    respond(&submenu);
    let read = helper.line(5.0, |line| line["recent"][0]["name"] == "new");
    assert!(read.is_some());
    sleep(Duration::from_millis(500));
    assert_eq!(menu.lock().unwrap().held, [1, 1]);
}

/// The account object goes and comes back at the same path while its recent
/// files are followed: at rest, or before or after the client gets to the
/// call that reads them. The new object is subscribed to, once.
#[test]
fn an_account_added_again_is_followed() {
    let cases = ["at-rest", "before-the-call", "after-the-call"].map(|when| {
        std::thread::spawn(move || {
            let bus = Bus::new(&format!("account-again-{when}"));
            let menu = Arc::new(Mutex::new(Menu::new("a")));
            let conn = bus.serve_calls(NEXTCLOUD, {
                let menu = menu.clone();
                move |call| {
                    let mut menu = menu.lock().unwrap();
                    let submenu = Some(parse("([uint32 1],)"));
                    let read = menu.file == "a" && call.method == "Start" && call.args == submenu;
                    if read && when == "before-the-call" {
                        menu.replace(&call.conn, "b");
                    }
                    call.reply(&menu.answer(&call.method, call.args.clone()));
                    if read && when == "after-the-call" {
                        menu.replace(&call.conn, "b");
                    }
                }
            });
            let mut helper = nextcloud_status(&bus);
            let shows = |helper: &Helper, file| {
                let line = helper.line(5.0, |line| line["recent"][0]["name"] == file);
                assert!(line.is_some(), "{when}: {file}");
                // Anything still to be ended is ended after the line.
                sleep(Duration::from_millis(500));
            };
            helper.send("watch on");
            if when == "at-rest" {
                shows(&helper, "a");
                menu.lock().unwrap().replace(&conn, "b");
            }
            shows(&helper, "b");
            if when == "at-rest" {
                assert_eq!(menu.lock().unwrap().starts, 2, "read once");
            }
            menu.lock().unwrap().change(&conn, "c");
            shows(&helper, "c");
            assert_eq!(menu.lock().unwrap().held, [1, 1], "{when}");
            helper.send("watch off");
            let released = within(2.0, || menu.lock().unwrap().held == [0, 0]);
            assert!(released, "{when}");
        })
    });
    for case in cases {
        case.join().unwrap();
    }
}

/// The client quits while its accounts are read, which does not show as
/// one that is running and signed out.
#[test]
fn a_client_that_quit_while_read_is_not_signed_out() {
    let bus = Bus::new("client-quits-accounts");
    let client = Client {
        status: 1,
        paused: false,
        file: "a",
        busy: "",
    };
    let client = Arc::new(Mutex::new(client));
    let (conn, helper) = nextcloud(&bus, &client);
    assert!(
        helper
            .line(5.0, |line| line["account"] == ACCOUNT)
            .is_some()
    );
    client.lock().unwrap().busy = "GetManagedObjects";
    changed(&conn, ACCOUNT);
    // Read 0.3 s after the signal.
    sleep(Duration::from_millis(800));
    conn.close_sync(gio::Cancellable::NONE).unwrap();
    let next = helper.line(5.0, |_| true).unwrap();
    assert_eq!(next["running"], false, "{next}");
}

#[test]
fn a_closing_bus_ends_nextcloud_status_without_an_abort() {
    let mut bus = Bus::new("bus-closes");
    let client = Client {
        status: 1,
        paused: false,
        file: "a",
        busy: "",
    };
    let (_conn, mut helper) = nextcloud(&bus, &Arc::new(Mutex::new(client)));
    assert!(helper.line(5.0, |line| line["running"] == true).is_some());
    bus.kill();
    // GDBus's exit-on-close ends it with a SIGTERM.
    let status = helper.exit(5.0).expect("still running");
    assert_eq!(status.signal(), Some(15), "{status}");
}
