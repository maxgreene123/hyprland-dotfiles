//! The service against a systemd and a Nextcloud client that are slow to
//! answer, and beside a syncing OneDrive client.

#[path = "../../bridge/tests/common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{Bus, Helper, call, changed, parse, within};
use glib::Variant;
use glib::variant::ObjectPath;

const NAME: &str = "io.github.maxgreene123.CloudSidebar";
const PATH: &str = "/io/github/maxgreene123/CloudSidebar";
const UNIT: &str = "/org/freedesktop/systemd1/unit/onedrive_2eservice";
const CLIENT_ACCOUNT: &str = "/com/nextcloudgmbh/Nextcloud/Folder/0";

/// The service on a bus of its own with a fake systemd, whose
/// onedrive.service is active, and an idle OneDrive client's files.
struct Rig {
    /// First, so that it ends before its bus does.
    service: Option<Helper>,
    bus: Bus,
    folder: PathBuf,
    systemd: gio::DBusConnection,
    systemd_busy: Arc<AtomicBool>,
    load_fails: Arc<AtomicBool>,
    unit_reads: Arc<AtomicU32>,
}

impl Rig {
    fn new(name: &str) -> Self {
        let folder = format!("cloud-sidebar-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        fs::create_dir_all(folder.join("onedrive")).unwrap();
        let bus = Bus::new(name);
        let systemd_busy = Arc::new(AtomicBool::new(false));
        let load_fails = Arc::new(AtomicBool::new(false));
        let unit_reads = Arc::new(AtomicU32::new(0));
        let systemd = bus.serve_calls("org.freedesktop.systemd1", {
            let (busy, reads) = (systemd_busy.clone(), unit_reads.clone());
            let fails = load_fails.clone();
            let subscribed = AtomicBool::new(false);
            move |call| {
                let text = match call.method.as_str() {
                    "Subscribe" if subscribed.swap(true, SeqCst) => {
                        return call.refuse("org.freedesktop.systemd1.AlreadySubscribed");
                    }
                    "LoadUnit" if fails.load(SeqCst) => {
                        return call.refuse("org.freedesktop.DBus.Error.Failed");
                    }
                    "LoadUnit" => format!("(objectpath '{UNIT}',)"),
                    "Get" => {
                        reads.fetch_add(1, SeqCst);
                        "(<'active'>,)".into()
                    }
                    _ => "()".into(),
                };
                if !busy.load(SeqCst) {
                    call.reply(&parse(&text));
                }
            }
        });
        let rig = Rig {
            service: None,
            bus,
            folder,
            systemd,
            systemd_busy,
            load_fails,
            unit_reads,
        };
        rig.onedrive("monitor-status.json", r#"{"process": {"state": "idle"}}"#);
        rig
    }

    /// Replaces a file of the OneDrive client's as it does, by renaming.
    fn onedrive(&self, name: &str, content: &str) {
        let path = self.folder.join("onedrive").join(name);
        let new = path.with_extension("tmp");
        fs::write(&new, content).unwrap();
        fs::rename(&new, &path).unwrap();
    }

    fn start(&mut self) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cloud-sidebar"));
        command
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus.address)
            .env("XDG_CONFIG_HOME", &self.folder);
        self.service = Some(Helper::start(&mut command));
        assert!(within(5.0, || self.bus.has_owner(NAME)));
    }

    /// (Status, StatusDetails) of the entry whose ID starts with `id`.
    fn entry(&self, id: &str) -> Option<(i32, String)> {
        let (_, account) = self.account(id)?;
        let status = account["Status"].get()?;
        Some((status, account["StatusDetails"].get()?))
    }

    /// That entry's path and properties.
    fn account(&self, id: &str) -> Option<(ObjectPath, HashMap<String, Variant>)> {
        let manager = "org.freedesktop.DBus.ObjectManager";
        let conn = self.bus.connect();
        let reply = call(&conn, NAME, PATH, manager, "GetManagedObjects", None);
        type Interfaces = HashMap<String, HashMap<String, Variant>>;
        let (objects,): (HashMap<ObjectPath, Interfaces>,) = reply.get().unwrap();
        let prefix = format!("{PATH}/{id}");
        let (path, mut interfaces) = objects
            .into_iter()
            .find(|(path, _)| path.as_str().starts_with(&prefix))?;
        let account = interfaces.remove("org.freedesktop.CloudProviders.Account")?;
        Some((path, account))
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_busy_systemd_keeps_the_entry_and_blocks_only_briefly() {
    let mut rig = Rig::new("systemd-busy");
    rig.start();
    let idle = Some((1, "Up to date".to_owned()));
    assert_eq!(rig.entry("OneDrive"), idle);
    let reads = rig.unit_reads.load(SeqCst);
    rig.systemd_busy.store(true, SeqCst);
    changed(&rig.systemd, UNIT);
    assert!(within(5.0, || rig.unit_reads.load(SeqCst) > reads));
    let asked = Instant::now();
    assert_eq!(rig.entry("OneDrive"), idle);
    assert!(asked.elapsed() < Duration::from_secs(4), "{asked:?}");
}

#[test]
fn a_unit_that_does_not_load_is_tried_again() {
    let mut rig = Rig::new("unit-load");
    rig.load_fails.store(true, SeqCst);
    rig.start();
    assert_eq!(rig.entry("OneDrive"), Some((2, "Syncing…".to_owned())));
    rig.load_fails.store(false, SeqCst);
    rig.onedrive("config", "sync_dir = \"/data\"\n");
    let idle = Some((1, "Up to date".to_owned()));
    assert!(within(3.0, || rig.entry("OneDrive") == idle));
    // Followed from then on.
    let reads = rig.unit_reads.load(SeqCst);
    changed(&rig.systemd, UNIT);
    assert!(within(3.0, || rig.unit_reads.load(SeqCst) > reads));
}

#[test]
fn only_the_clients_status_and_config_refresh_the_entry() {
    let mut rig = Rig::new("database");
    rig.start();
    sleep(Duration::from_millis(500));
    let reads = rig.unit_reads.load(SeqCst);
    for number in 0..5 {
        rig.onedrive("items.sqlite3-wal", &number.to_string());
        sleep(Duration::from_millis(200));
    }
    sleep(Duration::from_millis(500));
    assert_eq!(rig.unit_reads.load(SeqCst), reads);
    rig.onedrive(
        "monitor-status.json",
        r#"{"process": {"state": "degraded"}}"#,
    );
    let degraded = Some((3, "The client needs attention.".to_owned()));
    assert!(within(3.0, || rig.entry("OneDrive") == degraded));
    let reads = rig.unit_reads.load(SeqCst);
    rig.onedrive("config", "sync_dir = \"/data\"\n");
    assert!(within(3.0, || rig.unit_reads.load(SeqCst) > reads));
}

/// The client drops its account and exports it again at the same path, as
/// libcloudproviders does, before the change is read. Its new menu knows
/// nothing of who had read the old one.
#[test]
fn an_account_that_comes_back_at_its_path_brings_its_new_menu() {
    let mut rig = Rig::new("client-readds");
    let label = Arc::new(Mutex::new("old"));
    let client = rig.bus.serve("com.nextcloudgmbh.Nextcloud", {
        let label = label.clone();
        move |method, _| {
            let label = label.lock().unwrap();
            let text = match method {
                "GetManagedObjects" => format!(
                    "({{objectpath '{CLIENT_ACCOUNT}': {{'org.freedesktop.CloudProviders.Account': \
                       {{'Path': <'/n'>, 'Status': <1>}}}}}},)"
                ),
                "Start" => format!("([(uint32 0, uint32 0, [{{'label': <'{label}'>}}])],)"),
                "DescribeAll" => "(@a{s(bgav)} {},)".into(),
                _ => "()".into(),
            };
            Some(parse(&text))
        }
    });
    rig.start();
    // Reads the entry's menu as Nautilus does, and keeps it open.
    let nautilus = rig.bus.connect();
    let shows = |label: &str| {
        let Some((path, _)) = rig.account("Mirror") else {
            return false;
        };
        let groups = Some(parse("([uint32 0],)"));
        let menus = "org.gtk.Menus";
        let reply = call(&nautilus, NAME, path.as_str(), menus, "Start", groups);
        reply.print(false).contains(&format!("'{label}'"))
    };
    assert!(within(5.0, || shows("old")));
    *label.lock().unwrap() = "new";
    let account = "org.freedesktop.CloudProviders.Account";
    let removed = format!("(objectpath '{CLIENT_ACCOUNT}', ['{account}'])");
    let added = format!("(objectpath '{CLIENT_ACCOUNT}', {{'{account}': @a{{sv}} {{}}}})");
    for (signal, body) in [("InterfacesRemoved", removed), ("InterfacesAdded", added)] {
        let manager = "org.freedesktop.DBus.ObjectManager";
        let path = "/com/nextcloudgmbh/Nextcloud";
        client
            .emit_signal(None, path, manager, signal, Some(&parse(&body)))
            .unwrap();
    }
    assert!(within(3.0, || shows("new")));
}

/// The client changes, is too busy when the change is read, and has no
/// signal left to send when it is free again.
#[test]
fn a_client_too_busy_to_answer_is_asked_again() {
    let mut rig = Rig::new("client-busy");
    let status = Arc::new(Mutex::new(Some(2)));
    let client = rig.bus.serve("com.nextcloudgmbh.Nextcloud", {
        let status = status.clone();
        move |_, _| {
            let status = (*status.lock().unwrap())?;
            Some(parse(&format!(
                "({{objectpath '{CLIENT_ACCOUNT}': {{'org.freedesktop.CloudProviders.Account': \
                   {{'Path': <'/n'>, 'Status': <{status}>}}}}}},)"
            )))
        }
    });
    rig.start();
    let shows = |status| rig.entry("Mirror").is_some_and(|entry| entry.0 == status);
    assert!(within(5.0, || shows(2)));
    *status.lock().unwrap() = None;
    changed(&client, CLIENT_ACCOUNT);
    sleep(Duration::from_secs(3));
    *status.lock().unwrap() = Some(1);
    assert!(shows(2), "a busy client keeps its entry");
    assert!(within(13.0, || shows(1)));
}

/// Another copy of the service has the name.
#[test]
fn a_name_that_is_taken_ends_the_service() {
    let mut rig = Rig::new("name-taken");
    rig.start();
    let mut second = Helper::start(
        Command::new(env!("CARGO_BIN_EXE_cloud-sidebar"))
            .env("DBUS_SESSION_BUS_ADDRESS", &rig.bus.address)
            .env("XDG_CONFIG_HOME", &rig.folder),
    );
    let status = second.exit(5.0).expect("still running");
    assert_eq!(status.code(), Some(1));
    assert_eq!(rig.entry("OneDrive"), Some((1, "Up to date".to_owned())));
}

/// The client's first start makes its folder, and one that is set up anew
/// loses it first.
#[test]
fn a_client_folder_that_comes_later_is_followed() {
    let mut rig = Rig::new("folder-later");
    let onedrive = rig.folder.join("onedrive");
    fs::remove_dir_all(&onedrive).unwrap();
    rig.start();
    let syncing = Some((2, "Syncing…".to_owned()));
    let idle = Some((1, "Up to date".to_owned()));
    for _ in 0..2 {
        assert!(within(8.0, || rig.entry("OneDrive") == syncing));
        fs::create_dir(&onedrive).unwrap();
        rig.onedrive("monitor-status.json", r#"{"process": {"state": "idle"}}"#);
        assert!(within(8.0, || rig.entry("OneDrive") == idle));
        fs::remove_dir_all(&onedrive).unwrap();
    }
}

/// A file manager reads the entry while the status file changes, also
/// through forms that the client does not write. Every answer is a whole
/// one.
#[test]
fn an_entry_read_while_the_status_changes_is_never_half() {
    let mut rig = Rig::new("read-while");
    rig.start();
    let states = [
        (r#"{"process": {"state": "idle"}}"#, 1, "Up to date"),
        (r#"{"process": {"state": "syncing"}}"#, 2, "Syncing…"),
        (r#"{"process": {"st"#, 2, "Syncing…"),
        ("", 2, "Syncing…"),
        (
            r#"{"process": {"state": "degraded"}, "sync": {"last_cycle": {"result": "partial_failure"}}}"#,
            3,
            "The last sync had failures.",
        ),
    ];
    let whole = |entry: Option<(i32, String)>| {
        let (status, details) = entry.unwrap();
        let known = states
            .iter()
            .any(|(_, s, d)| (*s, *d) == (status, &details));
        assert!(known, "{status} {details}");
    };
    for round in 0..60 {
        let (text, ..) = states[round % states.len()];
        fs::write(rig.folder.join("onedrive/monitor-status.json"), text).unwrap();
        for _ in 0..5 {
            whole(rig.entry("OneDrive"));
            sleep(Duration::from_millis(5));
        }
    }
    let last = Some((3, "The last sync had failures.".to_owned()));
    assert!(within(3.0, || rig.entry("OneDrive") == last));
}
