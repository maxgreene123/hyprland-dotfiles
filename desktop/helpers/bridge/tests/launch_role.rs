//! `--launch-role` with made-up default apps and a stub `uwsm`, which only
//! writes down what it is asked to start.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

/// A home with one app, the default for folders.
struct Home(PathBuf);

impl Home {
    fn new(name: &str, id: &str, entry: &str) -> Self {
        let home = std::env::temp_dir().join(format!("launch-role-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        for folder in ["data/applications", "config", "bin", "none"] {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
        let entry = format!("[Desktop Entry]\nType=Application\nName=Files\n{entry}\n");
        fs::write(home.join("data/applications").join(id), entry).unwrap();
        let defaults = format!("[Default Applications]\ninode/directory={id}\n");
        fs::write(home.join("config/mimeapps.list"), defaults).unwrap();
        let stub = home.join("uwsm");
        fs::write(&stub, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        // Copied by a program of its own: a child of another test's could
        // still hold one open that this process wrote, which then cannot run.
        let mut install = Command::new("install");
        install.arg("-m755").arg(&stub).arg(home.join("bin"));
        assert!(install.status().unwrap().success());
        Home(home)
    }

    fn launch(&self) -> Output {
        let folder = |name| self.0.join(name);
        Command::new(env!("CARGO_BIN_EXE_desktop-bridge"))
            .args(["--launch-role", "files"])
            .env("HOME", &self.0)
            .env("PATH", format!("{}:/usr/bin", folder("bin").display()))
            .env("XDG_DATA_HOME", folder("data"))
            .env("XDG_CONFIG_HOME", folder("config"))
            .env("XDG_DATA_DIRS", folder("none"))
            .env("XDG_CONFIG_DIRS", folder("none"))
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
            .output()
            .unwrap()
    }

    /// What uwsm was asked to start.
    fn started(&self) -> Vec<String> {
        let output = self.launch();
        assert!(output.status.success(), "{output:?}");
        let words = String::from_utf8(output.stdout).unwrap();
        let words: Vec<String> = words.lines().map(str::to_owned).collect();
        assert_eq!(words[..2], ["app", "--"]);
        words[2..].to_vec()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn apps_that_take_a_folder_get_home() {
    // uwsm reads the command itself: quotes, variables and fields.
    let commands = [
        "true %U",
        "\"true\" \"two words\" %f",
        "env SCALE=2 true --folder=%u",
        "true %F\nTerminal=true",
    ];
    for (number, command) in commands.into_iter().enumerate() {
        let name = format!("folder-{number}");
        let home = Home::new(&name, "files.desktop", &format!("Exec={command}"));
        let folder = home.0.to_str().unwrap().to_owned();
        assert_eq!(home.started(), ["files.desktop", &folder], "{command}");
    }
}

/// uwsm refuses to start an app with a folder it does not take.
#[test]
fn an_app_that_takes_no_folder_gets_none() {
    let home = Home::new("none", "ranger.desktop", "Exec=true\nTerminal=true");
    assert_eq!(home.started(), ["ranger.desktop"]);
}

/// uwsm refuses such an id, but not the entry's path.
#[test]
fn an_app_with_an_unusual_id_starts_by_its_path() {
    let home = Home::new("id", "My Files.desktop", "Exec=true");
    let entry = home.0.join("data/applications/My Files.desktop");
    assert_eq!(home.started(), [entry.to_str().unwrap()]);
}

#[test]
fn a_missing_program_or_uwsm_is_a_failure() {
    let home = Home::new("missing", "files.desktop", "Exec=/nonexistent/files %U");
    let output = home.launch();
    let said = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(said, "desktop-bridge: no default application for files\n");
}
