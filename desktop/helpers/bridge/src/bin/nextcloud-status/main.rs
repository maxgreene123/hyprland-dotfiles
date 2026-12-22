//! nextcloud-status: the Nextcloud client's sync state as JSON lines, read
//! from its CloudProviders D-Bus export. Follows the first synced folder.
//!
//! D-Bus calls never block. Recent files are read only between "watch on"
//! and "watch off" lines on stdin, sent while a panel lists them. End of
//! input exits.

mod recent;
mod watcher;

use std::process::ExitCode;

use shell_bridge::input;

use crate::watcher::Watcher;

fn main() -> ExitCode {
    let conn = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(conn) => conn,
        Err(error) => {
            eprintln!("nextcloud-status: no session bus: {}", error.message());
            return ExitCode::FAILURE;
        }
    };
    let main_loop = glib::MainLoop::new(None, false);
    let watcher = Watcher::new(conn);
    input::read_lines(&main_loop, move |line| watcher.command(line));
    main_loop.run();
    ExitCode::SUCCESS
}
