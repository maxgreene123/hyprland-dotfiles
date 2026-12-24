//! Default apps by role for the keybinds: `--launch-role` replaces the
//! process with `uwsm app -- <desktop id>`.

use std::ffi::OsString;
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

/// Opens the role's default app; a file manager that takes a folder opens
/// home. Returns only when the app could not be started.
pub fn launch((role, mime): Role) -> ExitCode {
    let app = gio::AppInfo::default_for_type(mime, false);
    let Some((id, app)) = app.and_then(|app| Some((app.id()?, app))) else {
        eprintln!("desktop-bridge: no default application for {role}");
        return ExitCode::FAILURE;
    };
    let mut command = Command::new("uwsm");
    command.args(["app", "--"]).arg(entry(&id));
    // uwsm does not start an app with an argument that its entry has no
    // field for, as ranger's.
    if role == "files" && (app.supports_uris() || app.supports_files()) {
        command.arg(glib::home_dir());
    }
    eprintln!("desktop-bridge: uwsm: {}", command.exec());
    ExitCode::FAILURE
}

/// What uwsm starts the app `id` by: the id, or the entry's path when the id
/// has characters that uwsm refuses in one, such as a space.
fn entry(id: &str) -> OsString {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte);
    if id.bytes().all(plain) && !id.starts_with(['.', '-']) {
        return id.into();
    }
    let folders = [vec![glib::user_data_dir()], glib::system_data_dirs()].concat();
    let mut paths = folders.iter().map(|dir| dir.join("applications").join(id));
    paths
        .find(|path| path.exists())
        .map_or(id.into(), |path| path.into())
}
