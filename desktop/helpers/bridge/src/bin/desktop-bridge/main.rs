//! desktop-bridge: system metrics and Wi-Fi state for Quickshell as JSON
//! lines, and the default-app launcher.
//!
//! Events go out as `{"event": name, "data": …}` lines. Requests come in on
//! stdin, one JSON object per line with an `id`; the reply carries it back.
//! The only request is `wifi.power`. End of input exits. Hyprland keybinds
//! call `--launch-role`.

mod launch;
mod stats;
mod wifi;

use std::process::ExitCode;
use std::rc::Rc;

use glib::ControlFlow;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use shell_bridge::{emit, input};

use crate::launch::{ROLES, Role};
use crate::stats::{Sampler, Stats};
use crate::wifi::{Record, Wifi};

// Keep bar telemetry lightweight; iwd signals give immediate Wi-Fi updates.
const STATS_INTERVAL_SECONDS: u32 = 5;
/// Catches anything a missed signal left stale.
const WIFI_RECONCILE_SECONDS: u32 = 60;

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
    let wifi = match gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) {
        Ok(conn) => Some(Wifi::new(conn)),
        Err(_) => {
            emit(&Event::Wifi(&Record::off()));
            None
        }
    };
    input::read_lines(&main_loop, {
        let wifi = wifi.clone();
        move |line| request(wifi.clone(), line)
    });
    let mut sampler = Sampler::default();
    let mut stats = move || {
        if let Some(stats) = sampler.sample() {
            emit(&Event::Stats(&stats));
        }
    };
    stats();
    glib::timeout_add_seconds_local(STATS_INTERVAL_SECONDS, move || {
        stats();
        ControlFlow::Continue
    });
    if let Some(wifi) = wifi {
        glib::timeout_add_seconds_local(WIFI_RECONCILE_SECONDS, move || {
            wifi.changed();
            ControlFlow::Continue
        });
    }
    emit(&Event::Ready {});
    main_loop.run();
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
    #[serde(rename = "wifi.power")]
    WifiPower { enabled: bool },
}

/// The reply to the request `id`. No request returns a result, so it is
/// always null.
#[derive(Serialize)]
struct Reply {
    id: Value,
    ok: bool,
    result: (),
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

/// Answers a request line, once the request has run.
fn request(wifi: Option<Rc<Wifi>>, line: &[u8]) {
    let (id, op) = parse(line);
    glib::spawn_future_local(async move {
        let outcome = match (op, wifi) {
            (Ok(Op::WifiPower { enabled }), Some(wifi)) => wifi.set_power(enabled).await,
            (Ok(_), None) => Err("The system bus is unavailable.".into()),
            (Err(error), _) => Err(error),
        };
        emit(&Reply {
            id,
            ok: outcome.is_ok(),
            result: (),
            error: outcome.err(),
        });
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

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
    fn power_requests_parse() {
        let (id, op) = parse(br#"{"id":7,"op":"wifi.power","enabled":false}"#);
        assert_eq!((id, op), (json!(7), Ok(Op::WifiPower { enabled: false })));
        let (id, op) = parse(b" {\"op\":\"wifi.power\",\"enabled\":true} \r");
        assert_eq!((id, op), (Value::Null, Ok(Op::WifiPower { enabled: true })));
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
            result: (),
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
