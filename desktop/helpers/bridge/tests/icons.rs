//! `icons.find` with made-up icon themes, after the icon theme specification.

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use common::Helper;
use serde_json::{Value, json};

const HICOLOR: &str = "[Icon Theme]
Name=Hicolor
Directories=32x32/apps,48x48/apps,24x24@2/apps,256x256/apps,scalable/apps,

[32x32/apps]
Size=32
[48x48/apps]
Size=48
Type=Threshold
[24x24@2/apps]
Size=26
Scale=2
Type=Fixed
[256x256/apps]
Size=256
Type=Fixed
[scalable/apps]
Size=128
MinSize=8
MaxSize=512
Type=Scalable
";
const DARK: &str = "[Icon Theme]
Name=Dark
Inherits=Light, hicolor
Directories=apps/48

[apps/48]
Size=48
";
const LIGHT: &str = "[Icon Theme]
Name=Light
Inherits=Dark,Gone
Directories=apps/48

[apps/48]
Size=48
";

/// A home with a data folder of its own, `data`, beside the system's, `system`.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("icons-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let home = Home(home);
        for (theme, index) in [("hicolor", HICOLOR), ("Dark", DARK), ("Light", LIGHT)] {
            home.put(&format!("system/icons/{theme}/index.theme"), index);
        }
        home
    }

    fn put(&self, file: &str, text: &str) {
        let file = self.0.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn bridge(&self, theme: &str) -> Helper {
        let bus = "unix:path=/nonexistent";
        Helper::start(
            Command::new(env!("CARGO_BIN_EXE_desktop-bridge"))
                .env("HOME", &self.0)
                .env("XDG_DATA_HOME", self.0.join("data"))
                .env("XDG_DATA_DIRS", self.0.join("system"))
                .env("QS_ICON_THEME", theme)
                .env("DBUS_SYSTEM_BUS_ADDRESS", bus)
                .env("DBUS_SESSION_BUS_ADDRESS", bus),
        )
    }

    /// The file found for `name`, below the home, without the time in its URL.
    fn find(&self, bridge: &mut Helper, name: &str) -> Option<String> {
        bridge.send(&json!({"id": name, "op": "icons.find", "names": [name]}).to_string());
        let reply = bridge.line(5.0, |line| line["id"] == name).unwrap();
        assert_eq!(
            (&reply["ok"], &reply["error"]),
            (&json!(true), &Value::Null)
        );
        let (url, changed) = reply["result"].get(name)?.as_str()?.rsplit_once('#')?;
        assert!(changed.parse::<i64>().unwrap() > 0);
        let home = format!("file://{}/", self.0.display());
        Some(url.strip_prefix(&home).unwrap().to_owned())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_first_theme_then_an_svg_then_the_nearest_size() {
    let home = Home::new("order");
    // Each icon's files, the one to find first.
    let icons = [
        ("one", &["data/icons/hicolor/256x256/apps/one.png"][..]),
        (
            "sizes",
            &[
                "system/icons/hicolor/48x48/apps/sizes.png",
                "system/icons/hicolor/32x32/apps/sizes.png",
                "system/icons/hicolor/256x256/apps/sizes.png",
            ],
        ),
        (
            "scale",
            &[
                "system/icons/hicolor/24x24@2/apps/scale.png",
                "system/icons/hicolor/48x48/apps/scale.png",
            ],
        ),
        (
            "svg",
            &[
                "system/icons/hicolor/scalable/apps/svg.svg",
                "system/icons/hicolor/24x24@2/apps/svg.png",
            ],
        ),
        (
            "mine",
            &[
                "data/icons/hicolor/48x48/apps/mine.png",
                "system/icons/hicolor/48x48/apps/mine.png",
            ],
        ),
        (
            "themed",
            &[
                "system/icons/Dark/apps/48/themed.png",
                "system/icons/Light/apps/48/themed.svg",
                "system/icons/hicolor/scalable/apps/themed.svg",
            ],
        ),
        (
            "inherited",
            &[
                "system/icons/Light/apps/48/inherited.png",
                "system/icons/hicolor/scalable/apps/inherited.svg",
            ],
        ),
        (
            "last",
            &[
                "system/icons/hicolor/32x32/apps/last.png",
                "system/pixmaps/last.svg",
            ],
        ),
        ("bare", &["data/icons/bare.png"]),
        ("old", &["system/pixmaps/old.xpm"]),
        ("dotted", &[".icons/hicolor/48x48/apps/dotted.png"]),
        (
            "org.App-1.2",
            &["data/icons/hicolor/48x48/apps/org.App-1.2.png"],
        ),
    ];
    for (_, files) in icons {
        files.iter().for_each(|file| home.put(file, ""));
    }
    let mut bridge = home.bridge("Dark");
    for (name, files) in icons {
        assert_eq!(home.find(&mut bridge, name).as_deref(), Some(files[0]));
    }
    // Without a theme: hicolor.
    let mut bridge = home.bridge("");
    let hicolor = "system/icons/hicolor/scalable/apps/themed.svg";
    assert_eq!(home.find(&mut bridge, "themed").as_deref(), Some(hicolor));
}

/// It keeps nothing: an icon installed while it runs is found, one removed is not.
#[test]
fn icons_come_and_go() {
    let home = Home::new("come-and-go");
    let mut bridge = home.bridge("Dark");
    assert_eq!(home.find(&mut bridge, "a b#1%"), None);
    // A folder that hicolor's index does not have.
    home.put("data/icons/hicolor/48x48/other/a b#1%.png", "");
    assert_eq!(home.find(&mut bridge, "a b#1%"), None);
    let file = "data/icons/hicolor/48x48/apps/a b#1%.png";
    home.put(file, "");
    let url = "data/icons/hicolor/48x48/apps/a%20b%231%25.png";
    assert_eq!(home.find(&mut bridge, "a b#1%").as_deref(), Some(url));
    fs::remove_file(home.0.join(file)).unwrap();
    assert_eq!(home.find(&mut bridge, "a b#1%"), None);
}

#[test]
fn a_path_is_no_name() {
    let home = Home::new("path");
    home.put("secret.png", "");
    home.put("data/icons/hicolor/48x48/apps/one.png", "");
    let mut bridge = home.bridge("");
    let path = home.0.join("secret");
    for name in [
        "../../secret",
        "hicolor/48x48/apps/one",
        path.to_str().unwrap(),
        "",
    ] {
        assert_eq!(home.find(&mut bridge, name), None, "{name}");
    }
}
