//! Default apps by role for the keybinds: `--launch-role` replaces the
//! process with `uwsm app -- <desktop id>`.

use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

use gio::prelude::*;

/// A role's name and the type whose default app opens for it.
/// hyprland-settings gives a role's other types the same app.
pub type Role = (&'static str, &'static str);

pub const ROLES: [Role; 5] = [
    ("browser", "x-scheme-handler/http"),
    ("email", "x-scheme-handler/mailto"),
    ("files", "inode/directory"),
    ("pdf", "application/pdf"),
    ("editor", "text/plain"),
];

/// Opens the role's default app; the file manager opens home. Returns only
/// when the app could not be started.
pub fn launch((role, mime): Role) -> ExitCode {
    let Some(id) = gio::AppInfo::default_for_type(mime, false).and_then(|app| app.id()) else {
        eprintln!("desktop-bridge: no default application for {role}");
        return ExitCode::FAILURE;
    };
    let mut command = Command::new("uwsm");
    command.args(["app", "--", id.as_str()]);
    if role == "files" {
        command.arg(glib::home_dir());
    }
    eprintln!("desktop-bridge: uwsm: {}", command.exec());
    ExitCode::FAILURE
}
