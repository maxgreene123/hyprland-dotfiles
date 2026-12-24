//! A D-Bus daemon of the test's own, never the desktop's, fake services on
//! it, and a running helper. cloud-sidebar's tests use this file too.
#![allow(dead_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use glib::Variant;
use glib::prelude::*;
use serde_json::Value;

/// No service folders: nothing can be started through it.
const CONFIG: &str = r#"<busconfig>
  <type>session</type>
  <listen>@LISTEN@</listen>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>"#;

pub struct Bus {
    daemon: Child,
    pub address: String,
}

impl Bus {
    /// `name` is the test's.
    pub fn new(name: &str) -> Self {
        Bus::listening(name, "unix:tmpdir=/tmp")
    }

    pub fn listening(name: &str, address: &str) -> Self {
        let file = format!("helpers-{name}-{}.conf", std::process::id());
        let config = std::env::temp_dir().join(file);
        fs::write(&config, CONFIG.replace("@LISTEN@", address)).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("the tests need dbus-daemon");
        let mut address = String::new();
        let stdout = daemon.stdout.take().unwrap();
        BufReader::new(stdout).read_line(&mut address).unwrap();
        fs::remove_file(&config).unwrap();
        let address = address.trim().to_owned();
        Bus { daemon, address }
    }

    pub fn kill(&mut self) {
        self.daemon.kill().unwrap();
        self.daemon.wait().unwrap();
    }

    pub fn connect(&self) -> gio::DBusConnection {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let none = gio::Cancellable::NONE;
        gio::DBusConnection::for_address_sync(&self.address, flags, None, none).unwrap()
    }

    /// A service named `name`. `answer` gets each call's method and
    /// arguments, on GDBus's thread; a call it returns None for is never
    /// answered.
    pub fn serve(
        &self,
        name: &str,
        answer: impl Fn(&str, Option<Variant>) -> Option<Variant> + Send + 'static,
    ) -> gio::DBusConnection {
        self.serve_calls(name, move |call| {
            if let Some(body) = answer(&call.method, call.args.clone()) {
                call.reply(&body);
            }
        })
    }

    /// A service named `name` that answers each call when it wants to.
    /// `on_call` runs on GDBus's thread.
    pub fn serve_calls(
        &self,
        name: &str,
        on_call: impl Fn(Call) + Send + 'static,
    ) -> gio::DBusConnection {
        let conn = self.connect();
        conn.add_filter(move |conn, message, incoming| {
            if !incoming || message.message_type() != gio::DBusMessageType::MethodCall {
                return Some(message.clone());
            }
            on_call(Call {
                method: message.member().unwrap_or_default().into(),
                args: message.body(),
                conn: conn.clone(),
                sender: message.sender().unwrap().into(),
                serial: message.serial(),
            });
            None
        });
        let request = Some((name, 0u32).to_variant());
        bus_call(&conn, "RequestName", request);
        conn
    }

    pub fn has_owner(&self, name: &str) -> bool {
        let reply = bus_call(&self.connect(), "NameHasOwner", Some((name,).to_variant()));
        reply.get::<(bool,)>().unwrap().0
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        // Killed, it leaves its socket.
        let socket = self.address.trim_start_matches("unix:path=");
        let _ = fs::remove_file(socket.split(',').next().unwrap());
    }
}

/// A method call a fake service got.
pub struct Call {
    pub method: String,
    pub args: Option<Variant>,
    pub conn: gio::DBusConnection,
    sender: String,
    serial: u32,
}

impl Call {
    pub fn reply(&self, body: &Variant) {
        self.send(gio::DBusMessageType::MethodReturn, |reply| {
            reply.set_body(body)
        });
    }

    pub fn refuse(&self, error: &str) {
        self.send(gio::DBusMessageType::Error, |reply| {
            reply.set_error_name(Some(error))
        });
    }

    fn send(&self, kind: gio::DBusMessageType, fill: impl Fn(&gio::DBusMessage)) {
        let reply = gio::DBusMessage::new();
        reply.set_message_type(kind);
        reply.set_destination(Some(&self.sender));
        reply.set_reply_serial(self.serial);
        fill(&reply);
        let flags = gio::DBusSendMessageFlags::NONE;
        self.conn.send_message(&reply, flags).unwrap();
    }
}

pub fn bus_call(conn: &gio::DBusConnection, method: &str, args: Option<Variant>) -> Variant {
    let bus = "org.freedesktop.DBus";
    call(conn, bus, "/org/freedesktop/DBus", bus, method, args)
}

pub fn call(
    conn: &gio::DBusConnection,
    name: &str,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<Variant>,
) -> Variant {
    let flags = gio::DBusCallFlags::NO_AUTO_START;
    let none = gio::Cancellable::NONE;
    let args = args.as_ref();
    conn.call_sync(
        Some(name),
        path,
        interface,
        method,
        args,
        None,
        flags,
        30_000,
        none,
    )
    .unwrap()
}

/// PropertiesChanged, naming no property.
pub fn changed(conn: &gio::DBusConnection, path: &str) {
    let body = parse("('', @a{sv} {}, @as [])");
    let interface = "org.freedesktop.DBus.Properties";
    conn.emit_signal(None, path, interface, "PropertiesChanged", Some(&body))
        .unwrap();
}

/// A value in GVariant's text form.
pub fn parse(text: &str) -> Variant {
    Variant::parse(None, text).unwrap()
}

/// Polls `check` for up to `seconds`; whether it came to hold.
pub fn within(seconds: f32, mut check: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f32(seconds);
    while Instant::now() < end {
        if check() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

/// How often the threads of the process `id` have gone to sleep, once for
/// each time they were woken.
pub fn sleeps(id: u32) -> u64 {
    let tasks = fs::read_dir(format!("/proc/{id}/task")).unwrap();
    tasks
        .map(|task| {
            let status = fs::read_to_string(task.unwrap().path().join("status")).unwrap();
            let mut lines = status.lines();
            let count = lines.find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
            count.unwrap().trim().parse::<u64>().unwrap()
        })
        .sum()
}

/// A helper with its stdin held open, and the JSON lines it prints.
pub struct Helper {
    child: Child,
    lines: Receiver<Value>,
}

impl Helper {
    pub fn start(command: &mut Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = sender.send(serde_json::from_str(&line).unwrap());
            }
        });
        Helper { child, lines }
    }

    pub fn send(&mut self, line: &str) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    /// The first line `wanted` takes within `seconds`.
    pub fn line(&self, seconds: f32, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
        let end = Instant::now() + Duration::from_secs_f32(seconds);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).ok()?;
            if wanted(&line) {
                return Some(line);
            }
        }
    }

    pub fn sleeps(&self) -> u64 {
        sleeps(self.child.id())
    }

    /// How it ended, when it does within `seconds`.
    pub fn exit(&mut self, seconds: f32) -> Option<ExitStatus> {
        let mut status = None;
        within(seconds, || {
            status = self.child.try_wait().unwrap();
            status.is_some()
        });
        status
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
