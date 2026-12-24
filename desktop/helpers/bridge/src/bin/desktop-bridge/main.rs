//! desktop-bridge: system metrics, Wi-Fi state and app icons for Quickshell as
//! JSON lines, and the default-app launcher.
//!
//! Events go out as `{"event": name, "data": …}` lines. Requests come in on
//! stdin, one JSON object per line with an `id`; the reply carries it back.
//! Requests: `wifi.power`; `icons.find`, for the files of the icons it names;
//! and `stats.watch`, which turns the stats events on and off; they start off.
//! End of input exits. Hyprland keybinds call `--launch-role`.

mod icons;
mod launch;
mod stats;
mod wifi;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use shell_bridge::{emit, input};

use crate::launch::{ROLES, Role};
use crate::stats::{Feed, Stats};
use crate::wifi::{Record, Wifi};

/// How long after a failed try the system bus is tried again.
const BUS_RETRY_SECONDS: u32 = 5;

#[derive(Debug, PartialEq)]
enum Mode {
    Bridge,
    Launch(Role),
}

/// `args` without the program name; None when they are not a command line.
fn mode(args: &[String]) -> Option<Mode> {
    match args {
        [] => Some(Mode::Bridge),
        [option, role] if option == "--launch-role" => ROLES
            .into_iter()
            .find(|(name, _)| name == role)
            .map(Mode::Launch),
        _ => None,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    match mode(&args) {
        Some(Mode::Bridge) => {
            run();
            ExitCode::SUCCESS
        }
        Some(Mode::Launch(role)) => launch::launch(role),
        None => {
            let roles = ROLES.map(|(name, _)| name).join("|");
            eprintln!("usage: desktop-bridge [--launch-role {roles}]");
            ExitCode::from(2)
        }
    }
}

fn run() {
    let main_loop = glib::MainLoop::new(None, false);
    let bridge = Rc::new(Bridge::default());
    match gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        Ok(conn) => bridge.follow_wifi(conn),
        Err(_) => {
            emit(&Event::Wifi(&Record::off()));
            glib::spawn_future_local(bridge.clone().await_bus());
        }
    }
    input::read_lines(&main_loop, move |line| bridge.request(line));
    emit(&Event::Ready {});
    main_loop.run();
}

/// What the requests act on.
#[derive(Default)]
struct Bridge {
    stats: Rc<Feed>,
    /// None while there is no system bus.
    wifi: RefCell<Option<Rc<Wifi>>>,
}

#[derive(Serialize)]
#[serde(tag = "event", content = "data", rename_all = "lowercase")]
pub enum Event<'a> {
    Stats(&'a Stats),
    Ready {},
    Wifi(&'a Record),
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "op")]
enum Op {
    #[serde(rename = "stats.watch")]
    StatsWatch { enabled: bool },
    #[serde(rename = "wifi.power")]
    WifiPower { enabled: bool },
    #[serde(rename = "icons.find")]
    IconsFind { names: Vec<String> },
}

/// The reply to the request `id`. The result is null but for `icons.find`.
#[derive(Serialize)]
struct Reply {
    id: Value,
    ok: bool,
    result: Value,
    error: Option<String>,
}

/// A request line: the id to answer, null when the line has none, and the
/// operation or why there is none to run.
fn parse(line: &[u8]) -> (Value, Result<Op, String>) {
    let mut request: Map<String, Value> = match serde_json::from_slice(line) {
        Ok(request) => request,
        Err(error) => return (Value::Null, Err(format!("Invalid request: {error}"))),
    };
    let id = request.remove("id").unwrap_or_default();
    let op = Op::deserialize(Value::Object(request));
    (id, op.map_err(|error| format!("Invalid request: {error}")))
}

impl Bridge {
    fn follow_wifi(&self, conn: gio::DBusConnection) {
        self.wifi.replace(Some(Wifi::new(conn)));
    }

    /// Follows Wi-Fi once there is a system bus.
    async fn await_bus(self: Rc<Self>) {
        loop {
            glib::timeout_future_seconds(BUS_RETRY_SECONDS).await;
            if let Ok(conn) = gio::bus_get_future(gio::BusType::System).await {
                return self.follow_wifi(conn);
            }
        }
    }

    /// Answers a request line, once the request has run.
    fn request(&self, line: &[u8]) {
        let (id, op) = parse(line);
        let (stats, wifi) = (self.stats.clone(), self.wifi.borrow().clone());
        glib::spawn_future_local(async move {
            let outcome = match (op, wifi) {
                (Ok(Op::StatsWatch { enabled }), _) => {
                    stats.watch(enabled);
                    Ok(Value::Null)
                }
                (Ok(Op::IconsFind { names }), _) => Ok(json!(icons::find(names))),
                (Ok(Op::WifiPower { enabled }), Some(wifi)) => {
                    wifi.set_power(enabled).await.map(Value::from)
                }
                (Ok(Op::WifiPower { .. }), None) => Err("The system bus is unavailable.".into()),
                (Err(error), _) => Err(error),
            };
            emit(&Reply {
                id,
                ok: outcome.is_ok(),
                error: outcome.as_ref().err().cloned(),
                result: outcome.unwrap_or_default(),
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn command_lines() {
        assert_eq!(mode(&[]), Some(Mode::Bridge));
        assert_eq!(
            mode(&args("--launch-role files")),
            Some(Mode::Launch(("files", "inode/directory")))
        );
        for role in ["browser", "email", "files", "pdf", "editor"] {
            assert!(mode(&args(&format!("--launch-role {role}"))).is_some());
        }
        for line in [
            "--launch-role",
            "--launch-role terminal",
            "--launch-role=files",
            "--launch-role files extra",
            "files",
            "--help",
        ] {
            assert_eq!(mode(&args(line)), None, "{line}");
        }
    }

    #[test]
    fn requests_parse() {
        let (id, op) = parse(br#"{"id":7,"op":"wifi.power","enabled":false}"#);
        assert_eq!((id, op), (json!(7), Ok(Op::WifiPower { enabled: false })));
        let (id, op) = parse(b" {\"op\":\"wifi.power\",\"enabled\":true} \r");
        assert_eq!((id, op), (Value::Null, Ok(Op::WifiPower { enabled: true })));
        let (id, op) = parse(br#"{"id":8,"op":"stats.watch","enabled":true}"#);
        assert_eq!((id, op), (json!(8), Ok(Op::StatsWatch { enabled: true })));
        let (id, op) = parse(br#"{"id":9,"op":"icons.find","names":["a b.c"]}"#);
        let names = vec!["a b.c".to_owned()];
        assert_eq!((id, op), (json!(9), Ok(Op::IconsFind { names })));
    }

    #[test]
    fn bad_requests_keep_their_id() {
        for (line, id) in [
            (r#"{"id":1,"op":"network.scan"}"#, json!(1)),
            (r#"{"id":2}"#, json!(2)),
            (r#"{"id":"x","op":7}"#, json!("x")),
            (r#"{"id":3,"op":"wifi.power"}"#, json!(3)),
            (r#"{"id":4,"op":"wifi.power","enabled":"yes"}"#, json!(4)),
            (r#"{"id":5,"op":"wifi.power","enabled":1}"#, json!(5)),
            (r#"{"id":6,"op":"wifi.power","enabled":null}"#, json!(6)),
            (r#"{"id":7,"op":"stats.watch"}"#, json!(7)),
            (r#"{"id":9,"op":"icons.find","names":"one"}"#, json!(9)),
            ("[]", Value::Null),
            (r#"["wifi.power", true]"#, Value::Null),
            ("7", Value::Null),
            ("not json", Value::Null),
            ("", Value::Null),
            ("{\"id\": 8", Value::Null),
        ] {
            let (found, op) = parse(line.as_bytes());
            assert_eq!(found, id, "{line}");
            assert!(op.is_err_and(|error| !error.is_empty()), "{line}");
        }
        assert!(parse(b"\xff{}").1.is_err(), "not UTF-8");
        let (_, op) = parse(br#"{"id":1,"op":"network.scan"}"#);
        assert!(op.unwrap_err().contains("network.scan"));
    }

    #[test]
    fn replies_and_events_have_the_shape_the_shell_reads() {
        let reply = Reply {
            id: json!(7),
            ok: false,
            result: Value::Null,
            error: Some("Failed".into()),
        };
        assert_eq!(
            serde_json::to_value(reply).unwrap(),
            json!({"id": 7, "ok": false, "result": null, "error": "Failed"})
        );
        assert_eq!(
            serde_json::to_value(Event::Ready {}).unwrap(),
            json!({"event": "ready", "data": {}})
        );
        assert_eq!(
            serde_json::to_value(Event::Wifi(&Record::off())).unwrap(),
            json!({"event": "wifi", "data": {
                "available": false, "powered": false, "state": "off", "network": null
            }})
        );
    }
}
