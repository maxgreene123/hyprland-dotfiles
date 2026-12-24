//! Keybinds: a read-only list of Hyprland's described binds, read from
//! `hyprctl binds -j` and grouped by the "Section: action" descriptions in
//! hyprland.lua.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use serde::Deserialize;

use super::{Ctx, Page};
use crate::{hypr, task, ui};

pub const PAGE: Page = Page {
    id: "keybinds",
    title: "Keybinds",
    icon: "preferences-desktop-keyboard-shortcuts-symbolic",
    keywords: &[
        "keyboard shortcuts",
        "keys",
        "hotkeys",
        "key bindings",
        "keybindings",
    ],
    build,
};

/// The fields of one `hyprctl binds -j` entry that the list uses.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Bind {
    modmask: u32,
    key: String,
    description: String,
}

/// One section of the list; each bind is `(keys, action)`, for example
/// `("SUPER + SHIFT + W/A/S/D", "Move window")`.
#[derive(Debug, Clone, PartialEq)]
struct Section {
    section: String,
    binds: Vec<(String, String)>,
}

/// Modifier bits in Hyprland's modmask, in display order.
const MODIFIERS: [(u32, &str); 4] = [(64, "SUPER"), (4, "CTRL"), (8, "ALT"), (1, "SHIFT")];

/// Splits "Section: action" like `/^([^:]+): (.+)$/`: the section runs to
/// the first colon, a space follows, and the action is one non-empty line.
fn split_description(description: &str) -> Option<(&str, &str)> {
    let colon = description.find(':')?;
    if colon == 0 {
        return None;
    }
    let action = description[colon + 1..].strip_prefix(' ')?;
    let one_line = !action.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
    (!action.is_empty() && one_line).then_some((&description[..colon], action))
}

fn key_name(key: &str) -> String {
    let key = key.to_lowercase();
    let named = match key.as_str() {
        "mouse:272" => "Left drag",
        "mouse:273" => "Right drag",
        "escape" => "Esc",
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "xf86audioraisevolume" => "Volume up",
        "xf86audiolowervolume" => "Volume down",
        "xf86audiomute" => "Mute",
        "xf86audiomicmute" => "Mic mute",
        "xf86audioplay" => "Play",
        "xf86audiopause" => "Pause",
        "xf86audionext" => "Next",
        "xf86audioprev" => "Previous",
        _ => {
            let mut chars = key.chars();
            return match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            };
        }
    };
    named.to_owned()
}

fn is_digit(key: &str) -> bool {
    key.len() == 1 && key.as_bytes()[0].is_ascii_digit()
}

/// Groups binds by section. Binds that share a section, modifiers and
/// action become one row: their keys are joined with `/` (W/A/S/D), or
/// shown as a range when there are more than two digits (1–0). Binds
/// without a "Section: action" description are left out. Sections and
/// rows keep the order in which they first appear.
fn group_keybinds(binds: &[Bind]) -> Vec<Section> {
    struct Row {
        mods: String,
        keys: Vec<String>,
        action: String,
    }
    let mut sections: Vec<(String, Vec<usize>)> = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut ids: HashMap<(String, String, String), usize> = HashMap::new();
    for bind in binds {
        let Some((section, action)) = split_description(&bind.description) else {
            continue;
        };
        let mods = MODIFIERS
            .iter()
            .filter(|(bit, _)| bind.modmask & bit != 0)
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
            .join(" + ");
        let id = (section.to_owned(), mods.clone(), action.to_owned());
        let index = *ids.entry(id).or_insert_with(|| {
            rows.push(Row {
                mods,
                keys: Vec::new(),
                action: action.to_owned(),
            });
            let index = rows.len() - 1;
            match sections.iter_mut().find(|(name, _)| name == section) {
                Some((_, list)) => list.push(index),
                None => sections.push((section.to_owned(), vec![index])),
            }
            index
        });
        rows[index].keys.push(key_name(&bind.key));
    }
    sections
        .into_iter()
        .map(|(section, indices)| Section {
            section,
            binds: indices
                .into_iter()
                .map(|i| {
                    let row = &rows[i];
                    let range = row.keys.len() > 2 && row.keys.iter().all(|k| is_digit(k));
                    let keys = match (range, row.keys.first(), row.keys.last()) {
                        (true, Some(first), Some(last)) => format!("{first}–{last}"),
                        _ => row.keys.join("/"),
                    };
                    let label = [row.mods.as_str(), keys.as_str()]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" + ");
                    (label, row.action.clone())
                })
                .collect(),
        })
        .collect()
}

/// Reads and groups the binds. Blocking.
fn load() -> Result<Vec<Section>, String> {
    let binds: Vec<Bind> = hypr::hyprctl_json(&["binds"])?;
    Ok(group_keybinds(&binds))
}

fn pretty(token: &str) -> &str {
    match token {
        "SUPER" => "Super",
        "CTRL" => "Ctrl",
        "ALT" => "Alt",
        "SHIFT" => "Shift",
        other => other,
    }
}

/// Shows "SUPER + SHIFT + X" as key caps, using the theme's shortcut
/// styling (`shortcut > .keycap`).
fn key_caps(keys: &str) -> gtk::Box {
    let caps = gtk::Box::builder()
        .css_name("shortcut")
        .spacing(4)
        .valign(gtk::Align::Center)
        .tooltip_text(keys)
        .build();
    for (i, token) in keys.split(" + ").enumerate() {
        if i > 0 {
            let plus = gtk::Label::new(Some("+"));
            plus.add_css_class("dim-label");
            caps.append(&plus);
        }
        let cap = gtk::Label::new(Some(pretty(token)));
        cap.add_css_class("keycap");
        caps.append(&cap);
    }
    caps
}

/// A section's group and its rows, each with the text the search matches.
type SectionGroup = (adw::PreferencesGroup, Vec<(adw::ActionRow, String)>);

struct State {
    page: adw::PreferencesPage,
    search: gtk::SearchEntry,
    no_match: adw::PreferencesGroup,
    /// Weak: the stack's map handler owns this state.
    stack: glib::WeakRef<gtk::Stack>,
    status: adw::StatusPage,
    groups: RefCell<Vec<SectionGroup>>,
    shown: RefCell<Option<Vec<Section>>>,
    reads: ui::Reads,
}

fn build(_ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let intro = adw::PreferencesGroup::builder()
        .title("Keybinds")
        .description("Read from Hyprland. Change them in hyprland.lua.")
        .build();
    let search = ui::search_entry("Search keybinds");
    search.set_valign(gtk::Align::Center);
    search.set_width_chars(22);
    ui::clear_on_escape(&search);
    intro.set_header_suffix(Some(&search));
    page.add(&intro);
    let no_match = adw::PreferencesGroup::builder().visible(false).build();
    page.add(&no_match);

    let (stack, status) = ui::status_stack(&page, PAGE.icon, "Reading keybinds…", None);

    let state = Rc::new(State {
        page,
        search: search.clone(),
        no_match,
        stack: stack.downgrade(),
        status,
        groups: RefCell::default(),
        shown: RefCell::default(),
        reads: ui::Reads::default(),
    });
    {
        let state = Rc::downgrade(&state);
        search.connect_search_changed(move |_| {
            if let Some(state) = state.upgrade() {
                state.filter();
            }
        });
    }
    // Binds change on config reloads; read them again each time the page
    // is shown. The handler owns the state for the page's lifetime.
    ui::on_visit(&stack, move || state.reload(), || {});
    stack.upcast()
}

impl State {
    fn reload(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let read = self.reads.start();
        task::read(load, move |result| {
            let Some(state) = weak.upgrade() else { return };
            if !state.reads.is_newest(read) {
                return;
            }
            match result {
                Ok(sections) if sections.is_empty() => state.show_status(
                    "No keybinds",
                    "No described binds found in hyprctl binds -j.",
                ),
                Ok(sections) => state.show(sections),
                Err(err) => {
                    state.shown.replace(None);
                    state.show_status("Could not read keybinds", &err);
                }
            }
        });
    }

    fn show_status(&self, title: &str, description: &str) {
        if let Some(stack) = self.stack.upgrade() {
            ui::show_status(&stack, &self.status, None, title, description);
        }
    }

    fn show(&self, sections: Vec<Section>) {
        if let Some(stack) = self.stack.upgrade() {
            stack.set_visible_child_name("content");
        }
        if self.shown.borrow().as_ref() == Some(&sections) {
            return; // unchanged: keep the rows and the search state
        }
        for (group, _) in self.groups.take() {
            self.page.remove(&group);
        }
        let mut groups = Vec::new();
        for section in &sections {
            let group = adw::PreferencesGroup::builder()
                .title(glib::markup_escape_text(&section.section))
                .build();
            let mut rows = Vec::new();
            for (keys, action) in &section.binds {
                let row = adw::ActionRow::builder()
                    .title(action)
                    .use_markup(false)
                    .build();
                row.add_suffix(&key_caps(keys));
                group.add(&row);
                let haystack = format!("{} {action} {keys}", section.section).to_lowercase();
                rows.push((row, haystack));
            }
            self.page.add(&group);
            groups.push((group, rows));
        }
        self.groups.replace(groups);
        self.shown.replace(Some(sections));
        self.filter();
    }

    /// Hides rows that do not contain every word of the search.
    fn filter(&self) {
        let query = self.search.text().to_lowercase();
        // As the keys are shown: "super+r" is "super r".
        let words = query.split(|c: char| c.is_whitespace() || c == '+');
        let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
        let mut any = false;
        for (group, rows) in self.groups.borrow().iter() {
            let mut group_any = false;
            for (row, haystack) in rows {
                let visible = words.iter().all(|w| haystack.contains(w));
                row.set_visible(visible);
                group_any |= visible;
            }
            group.set_visible(group_any);
            any |= group_any;
        }
        let none = !any && !self.groups.borrow().is_empty();
        self.no_match.set_visible(none);
        if none {
            self.no_match
                .set_description(Some(&glib::markup_escape_text(&format!(
                    "No keybinds match “{}”.",
                    query.trim()
                ))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{self, find, wait};
    use super::*;
    use crate::system;

    fn bind(modmask: u32, key: &str, description: &str) -> Bind {
        Bind {
            modmask,
            key: key.into(),
            description: description.into(),
        }
    }

    fn pairs(section: &Section) -> Vec<(&str, &str)> {
        section
            .binds
            .iter()
            .map(|(k, a)| (k.as_str(), a.as_str()))
            .collect()
    }

    /// Prints `[[section, [[keys, action], …]], …]` for the binds on stdin,
    /// in the form of `hyprctl binds -j`.
    #[test]
    #[ignore = "run by desktop/quickshell/tests/test_wiring.py"]
    fn child_groups_stdin() {
        let binds: Vec<Bind> = serde_json::from_reader(std::io::stdin()).unwrap();
        let sections = group_keybinds(&binds).into_iter();
        let sections: Vec<_> = sections.map(|s| (s.section, s.binds)).collect();
        println!("{}", serde_json::to_string(&sections).unwrap());
    }

    #[test]
    fn groups_by_section_modifiers_and_action() {
        let mut binds = vec![
            bind(65, "X", "Apps: Terminal"),
            bind(64, "R", "Panels: App launcher"),
            bind(72, "S", "Panels: Settings"),
            bind(64, "mouse:272", "Windows: Move window"),
            bind(64, "mouse:273", "Windows: Resize window"),
            bind(65, "w", "Windows: Move window"),
            bind(65, "a", "Windows: Move window"),
            bind(65, "s", "Windows: Move window"),
            bind(65, "d", "Windows: Move window"),
            bind(65, "left", "Windows: Resize window by 40 px"),
            bind(65, "right", "Windows: Resize window by 40 px"),
            bind(65, "up", "Windows: Resize window by 40 px"),
            bind(65, "down", "Windows: Resize window by 40 px"),
            bind(8, "TAB", "Windows: Switch window"),
            bind(9, "TAB", "Windows: Switch window backward"),
            bind(8, "ESCAPE", "Windows: Cancel window switch"),
        ];
        for key in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"] {
            binds.push(bind(64, key, "Workspaces: Focus workspace 1–10"));
            binds.push(bind(65, key, "Workspaces: Move window to 1–10"));
            binds.push(bind(72, key, "Workspaces: Focus workspace 11–20"));
            binds.push(bind(73, key, "Workspaces: Move window to 11–20"));
        }
        binds.push(bind(68, "Q", "Session: Lock screen"));
        binds.push(bind(64, "T", "")); // no description: left out

        let sections = group_keybinds(&binds);
        let names: Vec<_> = sections.iter().map(|s| s.section.as_str()).collect();
        assert_eq!(
            names,
            ["Apps", "Panels", "Windows", "Workspaces", "Session"]
        );
        assert_eq!(pairs(&sections[0]), [("SUPER + SHIFT + X", "Terminal")]);
        assert_eq!(
            pairs(&sections[1]),
            [
                ("SUPER + R", "App launcher"),
                ("SUPER + ALT + S", "Settings")
            ]
        );
        assert_eq!(
            pairs(&sections[2]),
            [
                ("SUPER + Left drag", "Move window"),
                ("SUPER + Right drag", "Resize window"),
                ("SUPER + SHIFT + W/A/S/D", "Move window"),
                ("SUPER + SHIFT + ←/→/↑/↓", "Resize window by 40 px"),
                ("ALT + Tab", "Switch window"),
                ("ALT + SHIFT + Tab", "Switch window backward"),
                ("ALT + Esc", "Cancel window switch"),
            ]
        );
        assert_eq!(
            pairs(&sections[3]),
            [
                ("SUPER + 1–0", "Focus workspace 1–10"),
                ("SUPER + SHIFT + 1–0", "Move window to 1–10"),
                ("SUPER + ALT + 1–0", "Focus workspace 11–20"),
                ("SUPER + ALT + SHIFT + 1–0", "Move window to 11–20"),
            ]
        );
        assert_eq!(pairs(&sections[4]), [("SUPER + CTRL + Q", "Lock screen")]);
    }

    #[test]
    fn two_digits_are_not_a_range_and_bare_keys_have_no_plus() {
        let binds = [
            bind(64, "1", "A: two"),
            bind(64, "2", "A: two"),
            bind(0, "F1", "A: help"),
            bind(0, "", "A: empty"),
        ];
        let sections = group_keybinds(&binds);
        assert_eq!(
            pairs(&sections[0]),
            [("SUPER + 1/2", "two"), ("F1", "help"), ("", "empty")]
        );
    }

    #[test]
    fn media_keys_have_readable_names() {
        let binds = [
            bind(0, "XF86AudioRaiseVolume", "Media: Volume up"),
            bind(0, "XF86AudioLowerVolume", "Media: Volume down"),
            bind(0, "XF86AudioMute", "Media: Mute"),
            bind(0, "XF86AudioMicMute", "Media: Mute microphone"),
            bind(0, "XF86AudioPlay", "Media: Play or pause"),
            bind(0, "XF86AudioPause", "Media: Play or pause"),
            bind(0, "XF86AudioNext", "Media: Next track"),
            bind(0, "XF86AudioPrev", "Media: Previous track"),
        ];
        let sections = group_keybinds(&binds);
        assert_eq!(
            pairs(&sections[0]),
            [
                ("Volume up", "Volume up"),
                ("Volume down", "Volume down"),
                ("Mute", "Mute"),
                ("Mic mute", "Mute microphone"),
                ("Play/Pause", "Play or pause"),
                ("Next", "Next track"),
                ("Previous", "Previous track"),
            ]
        );
    }

    #[test]
    fn descriptions_need_section_colon_space_action() {
        assert_eq!(
            split_description("Apps: Terminal"),
            Some(("Apps", "Terminal"))
        );
        assert_eq!(split_description("A: b: c"), Some(("A", "b: c")));
        assert_eq!(split_description("Apps:Terminal"), None);
        assert_eq!(split_description(": Terminal"), None);
        assert_eq!(split_description("Apps: "), None);
        assert_eq!(split_description("No colon"), None);
        assert_eq!(split_description("Apps: two\nlines"), None);
    }

    /// The page from the first visit on: what it says without Hyprland and
    /// without binds, the search, and binds that change.
    #[test]
    fn the_list_can_be_searched_and_follows_hyprland() {
        let dir = system::scratch_dir("keybinds");
        let answer = "cat \"$HOME/binds.json\" || exit 1";
        testing::stub_session(&dir, &[("hyprctl", answer)]);
        system::gtk_child("pages::keybinds::tests::child_page", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_list_can_be_searched_and_follows_hyprland"]
    fn child_page() {
        let stack = build(&testing::ctx()).downcast::<gtk::Stack>().unwrap();
        let has = |binds: &[(u32, &str, &str)]| {
            let binds = binds.iter().map(|(modmask, key, description)| {
                serde_json::json!({ "modmask": modmask, "key": key, "description": description })
            });
            let text = serde_json::Value::from_iter(binds).to_string();
            std::fs::write(system::home_dir().join("binds.json"), text).unwrap();
        };
        let visit = || {
            stack.unmap();
            stack.map();
        };
        let status = find::<adw::StatusPage>(&stack).remove(0);
        let says = |text: &str| {
            wait(|| {
                let shown = stack.visible_child_name();
                shown.as_deref() != Some("content") && status.title() == text
            })
        };
        // The actions in view.
        let list = || {
            let mut actions = Vec::new();
            for group in find::<adw::PreferencesGroup>(&stack) {
                let rows = find::<adw::ActionRow>(&group).into_iter();
                let rows = rows.filter(|row| group.get_visible() && row.get_visible());
                actions.extend(rows.map(|row| row.title().to_string()));
            }
            actions
        };
        let content = || stack.visible_child_name().as_deref() == Some("content");

        let _window = testing::open(&stack);
        assert!(says("Could not read keybinds"));
        let reason = status.description().unwrap_or_default();
        assert!(reason.contains("binds.json"), "{reason}");
        testing::fits_narrow(&stack);
        has(&[(64, "T", "")]);
        visit();
        assert!(says("No keybinds"));

        let mut binds = vec![
            (65, "X", "Apps: Terminal"),
            (64, "R", "Panels: App launcher"),
            (65, "left", "Windows: Resize window by 40 px"),
            (65, "right", "Windows: Resize window by 40 px"),
            (65, "up", "Windows: Resize window by 40 px"),
            (65, "down", "Windows: Resize window by 40 px"),
            (68, "Q", "Session: Lock <b>&</b> 🔒"),
            (76, "escape", "Session: Three modifiers in one bind"),
        ];
        binds.extend(["1", "2", "3"].map(|key| (73, key, "Workspaces: Move window to 11–20")));
        has(&binds);
        visit();
        assert!(wait(content));
        let all = [
            "Terminal",
            "App launcher",
            "Resize window by 40 px",
            "Lock <b>&</b> 🔒",
            "Three modifiers in one bind",
            "Move window to 11–20",
        ];
        assert_eq!(list(), all);
        testing::fits_narrow(&stack);

        // Every word is looked for, in the section, the action and the keys.
        let search = find::<gtk::SearchEntry>(&stack).remove(0);
        search.grab_focus();
        for (typed, found) in [
            ("WINDOW", &[all[2], all[5]][..]),
            ("window resize", &[all[2]]),
            ("session", &[all[3], all[4]]),
            ("shift x", &[all[0], all[2]]), // "px"
            ("Super+Shift+X", &[all[0], all[2]]),
            ("super + left", &[]),
            ("super + app", &[all[0], all[1]]),
            ("<b>", &[all[3]]),
            ("  ", &all),
        ] {
            search.set_text(typed);
            assert!(wait(|| list() == found), "{typed:?}: {:?}", list());
        }
        search.set_text("no <such> bind");
        assert!(wait(|| list().is_empty()));
        let labels = find::<gtk::Label>(&stack).into_iter();
        let mut labels = labels
            .filter(|label| label.is_mapped())
            .map(|label| label.text());
        assert!(labels.any(|text| text == "No keybinds match “no <such> bind”."));
        testing::fits_narrow(&stack);
        // Escape.
        let has_focus = || testing::focus(&stack).is_some_and(|f| f.is_ancestor(&search));
        assert!(has_focus());
        search.emit_by_name::<()>("stop-search", &[]);
        assert!(wait(|| list() == all) && search.text().is_empty() && has_focus());

        // Nothing changed: the rows stay. A new bind goes through the search.
        let first = find::<adw::ActionRow>(&stack).remove(0);
        for _ in 0..5 {
            visit();
        }
        testing::settle(std::time::Duration::from_millis(300));
        assert_eq!(find::<adw::ActionRow>(&stack).remove(0), first);
        search.set_text("panels");
        assert!(wait(|| list() == ["App launcher"]));
        binds.push((64, "N", "Panels: Notifications"));
        has(&binds);
        visit();
        assert!(wait(|| list() == ["App launcher", "Notifications"]));
        assert_eq!(search.text(), "panels");
        // Hyprland is gone, and is back.
        std::fs::remove_file(system::home_dir().join("binds.json")).unwrap();
        visit();
        assert!(says("Could not read keybinds"));
        has(&binds);
        visit();
        assert!(wait(content));
        assert_eq!(list(), ["App launcher", "Notifications"]);
    }
}
