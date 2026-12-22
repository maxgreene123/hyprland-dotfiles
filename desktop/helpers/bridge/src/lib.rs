//! Shared pieces of the Quickshell helpers `desktop-bridge` and
//! `nextcloud-status`: JSON lines out, lines in, and D-Bus reads.

pub mod dbus;
pub mod input;

use std::io::{self, Write};

use serde::Serialize;

/// Writes `message` to stdout as one JSON line. The shell is the only
/// reader: when the write fails it is gone, and the helper goes with it.
pub fn emit(message: &impl Serialize) {
    let mut stdout = io::stdout().lock();
    let written = serde_json::to_writer(&mut stdout, message)
        .map_err(io::Error::from)
        .and_then(|()| stdout.write_all(b"\n"))
        .and_then(|()| stdout.flush());
    if written.is_err() {
        std::process::exit(1);
    }
}
