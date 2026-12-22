//! obsidian-todos: reads and updates the checkboxes of an Obsidian `TODO.md`
//! for `ObsidianTodos.qml`.
//!
//! `obsidian-todos --file PATH <status|add|toggle|undo|open> [--text=T]
//! [--line N] [--expect-text=T] [--checked true|false]` prints one JSON
//! line: the file's checkboxes, or `{"state":"error","error":...}` with exit
//! status 1. Edits keep a one-step undo backup and a lock in
//! `$XDG_STATE_HOME/dotfiles/todos`.

mod args;
mod edit;
mod files;
mod tasks;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use serde_json::{Value, json};

use args::{Action, Args};

fn main() -> ExitCode {
    // A path that is not UTF-8 cannot come from the panel; read lossily, it
    // names no file.
    let words = env::args_os().skip(1);
    let args = words.map(|word| word.to_string_lossy().into_owned());
    let args = match args::parse(args) {
        Ok(args) => args,
        Err(problem) => {
            eprintln!("obsidian-todos: {problem}; {}", args::USAGE);
            return ExitCode::from(2);
        }
    };
    let (reply, status) = match run(&args) {
        Ok(content) => (snapshot(&content), ExitCode::SUCCESS),
        Err(error) => (json!({"state": "error", "error": error}), ExitCode::FAILURE),
    };
    println!("{reply}");
    status
}

/// Does what was asked and returns the file's text afterwards.
fn run(args: &Args) -> Result<String, String> {
    let path = resolve(&args.file)?;
    match args.action {
        Action::Status => files::read(&path),
        Action::Open => {
            open_in_obsidian(&path)?;
            files::read(&path)
        }
        Action::Add | Action::Toggle | Action::Undo => {
            let home = env::home_dir().unwrap_or_else(|| "/".into());
            let state = state_dir(env::var_os("XDG_STATE_HOME"), &home);
            edit::update(&path, args, &state)
        }
    }
}

/// The note behind any symlinks, which must be an existing regular file.
fn resolve(file: &Path) -> Result<PathBuf, String> {
    let path = fs::canonicalize(file).map_err(files::failed(file))?;
    if !path.is_file() {
        return Err("Choose an existing TODO.md file.".into());
    }
    Ok(path)
}

fn snapshot(content: &str) -> Value {
    let todos = tasks::parse(content);
    let done = todos.iter().filter(|task| task.checked).count();
    json!({"state": "ok", "todos": todos, "doneCount": done, "openCount": todos.len() - done})
}

/// `$XDG_STATE_HOME/dotfiles/todos`; the XDG spec treats unset, empty and
/// relative values as unset.
fn state_dir(xdg_state_home: Option<OsString>, home: &Path) -> PathBuf {
    let base = match xdg_state_home.map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        _ => home.join(".local/state"),
    };
    base.join("dotfiles/todos")
}

/// Opens the note through `uwsm app`, detached in its own session: xdg-open
/// waits for an Obsidian it starts, which would keep this helper busy and
/// put Obsidian in quickshell.service's cgroup.
fn open_in_obsidian(path: &Path) -> Result<(), String> {
    let mut command = Command::new("uwsm");
    command
        .args(["app", "--", "xdg-open", &obsidian_url(path)])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no memory.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let started = command.spawn().map(drop);
    started.map_err(|err| format!("Could not start uwsm: {err}"))
}

/// The path with everything but unreserved URL characters percent-encoded.
fn obsidian_url(path: &Path) -> String {
    let encode = |&byte: &u8| match byte {
        b'_' | b'.' | b'-' | b'~' => char::from(byte).to_string(),
        _ if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
        _ => format!("%{byte:02X}"),
    };
    let path: String = path.as_os_str().as_bytes().iter().map(encode).collect();
    format!("obsidian://open?path={path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_is_one_line_of_json() {
        let snapshot = snapshot("- [x] a\r\n\t- [ ] \"b\"\n");
        let expected = json!({"state": "ok", "doneCount": 1, "openCount": 1, "todos": [
            {"line": 1, "checked": true, "text": "a", "depth": 0},
            {"line": 2, "checked": false, "text": "\"b\"", "depth": 1},
        ]});
        assert_eq!(snapshot, expected);
        assert!(!snapshot.to_string().contains('\n'));
    }

    #[test]
    fn state_dir_follows_the_xdg_rule() {
        let home = Path::new("/home/u");
        let dir = |value: Option<&str>| state_dir(value.map(OsString::from), home);
        assert_eq!(dir(Some("/s")), Path::new("/s/dotfiles/todos"));
        for unset in [None, Some(""), Some("relative/state")] {
            assert_eq!(dir(unset), Path::new("/home/u/.local/state/dotfiles/todos"));
        }
    }

    #[test]
    fn the_file_must_be_an_existing_regular_file() {
        let dir = files::scratch_dir("file");
        let note = dir.canonicalize().unwrap().join("TODO.md");
        fs::write(&note, "").unwrap();
        std::os::unix::fs::symlink("TODO.md", dir.join("link.md")).unwrap();
        assert_eq!(resolve(&dir.join("link.md")), Ok(note));
        let folder = resolve(&dir).unwrap_err();
        assert_eq!(folder, "Choose an existing TODO.md file.");
        let prefix = format!("{}: ", dir.join("none.md").display());
        assert!(
            resolve(&dir.join("none.md"))
                .unwrap_err()
                .starts_with(&prefix)
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn obsidian_url_encodes_the_path() {
        let url = obsidian_url(Path::new("/v/My Vault/TÖDO-1_a.b~#?&.md"));
        let encoded = "%2Fv%2FMy%20Vault%2FT%C3%96DO-1_a.b~%23%3F%26.md";
        assert_eq!(url, format!("obsidian://open?path={encoded}"));
    }
}
