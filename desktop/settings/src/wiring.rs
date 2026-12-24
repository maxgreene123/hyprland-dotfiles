//! What the app writes and runs, for a test that has the readers too:
//! `desktop/quickshell/tests/test_wiring.py` starts the test below in a
//! scratch home that has a settings.json, then gives the files to Hyprland's
//! API, hypridle, hyprlock and hyprpaper, and checks the commands that stub
//! programs noted.

use std::rc::Rc;

use crate::hyprpaper::{self, FitMode};
use crate::pages::testing::wait;
use crate::store::Store;
use crate::{autostart, gamma, hypr, hypridle, system};

/// Applies settings.json as the pages do, with a wallpaper on each of the
/// monitors `T-1`, `T-2`, …, one per fit. `$HOME/loaded.json` gets the
/// settings as read.
#[test]
#[ignore = "run in a scratch home by desktop/quickshell/tests/test_wiring.py"]
fn child_applies_settings() {
    assert!(system::is_gtk_child(), "only run as a child");
    let (store, _) = Store::load();
    let settings = store.snapshot();
    let home = system::home_dir();
    let loaded = serde_json::to_string(&settings).unwrap();
    std::fs::write(home.join("loaded.json"), loaded).unwrap();

    let generated = system::hypr_dir().join("generated.lua");
    let applier = hypr::Applier::new(&settings);
    applier.schedule(&store, Rc::new(|err| panic!("{err}")));
    assert!(wait(|| generated.is_file()));

    hypridle::write_and_restart(&settings.power).unwrap();
    let appearance = &settings.appearance;
    hypr::set_cursor(&appearance.cursor_theme, appearance.cursor_size).unwrap();
    let night_light = &settings.display.night_light;
    gamma::apply(night_light.temperature, night_light.brightness).unwrap();

    let image = home.join("image.png");
    std::fs::write(&image, "").unwrap();
    for (index, fit) in FitMode::ALL.into_iter().enumerate() {
        let pick = hyprpaper::pick(vec![format!("T-{}", index + 1)], fit, true);
        let applied = hyprpaper::apply(&pick, &image).unwrap();
        applied.lock_screen.unwrap().unwrap();
    }
}

/// Prints `{"file": whether the Startup Apps page says it starts, …}` for
/// the autostart entries of the home and the system.
#[test]
#[ignore = "run in a scratch home by desktop/quickshell/tests/test_wiring.py"]
fn child_lists_autostart() {
    let system = system::system_autostart_dirs();
    let desktops = autostart::current_desktops();
    let entries = autostart::scan(&system::autostart_dir(), &system, &desktops);
    let starts = entries
        .iter()
        .map(|e| (&e.id, e.enabled && e.skip.is_none()));
    let starts: std::collections::BTreeMap<_, _> = starts.collect();
    println!("{}", serde_json::to_string(&starts).unwrap());
}
