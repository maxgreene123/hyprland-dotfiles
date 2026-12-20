//! Keybinds: a read-only list of Hyprland's described binds, read from
//! `hyprctl binds -j` and grouped by the "Section: action" descriptions in
//! hyprland.lua. `group_keybinds` is a port of `groupKeybinds()` from the
//! old Quickshell SettingsPage.qml.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use serde::Deserialize;

use super::{Ctx, Page};
use crate::hypr;

pub const PAGE: Page = Page {
    id: "keybinds",
    title: "Keybinds",
    icon: "preferences-desktop-keyboard-shortcuts-symbolic",
    keywords: &["shortcuts", "keys", "hotkeys"],
    build,
};

/// The fields of one `hyprctl binds -j` entry that the list uses.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Bind {
    #[serde(default)]
    pub modmask: u32,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub description: String,
}

/// One section of the list; each bind is `(keys, action)`, for example
/// `("SUPER + SHIFT + W/A/S/D", "Move window")`.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub section: String,
    pub binds: Vec<(String, String)>,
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
pub fn group_keybinds(binds: &[Bind]) -> Vec<Section> {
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

/// Shows "SUPER + SHIFT + X" as key caps, using the theme's shortcut
/// styling (`shortcut > .keycap`).
mod keycaps {
    use adw::prelude::*;
    use gtk::glib;
    use gtk::subclass::prelude::*;

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct KeyCaps;

        #[glib::object_subclass]
        impl ObjectSubclass for KeyCaps {
            const NAME: &'static str = "HyprlandSettingsKeyCaps";
            type Type = super::KeyCaps;
            type ParentType = gtk::Box;

            fn class_init(klass: &mut Self::Class) {
                klass.set_css_name("shortcut");
            }
        }

        impl ObjectImpl for KeyCaps {}
        impl WidgetImpl for KeyCaps {}
        impl BoxImpl for KeyCaps {}
    }

    glib::wrapper! {
        pub struct KeyCaps(ObjectSubclass<imp::KeyCaps>)
            @extends gtk::Box, gtk::Widget,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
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

    impl KeyCaps {
        pub fn new(keys: &str) -> Self {
            let caps: Self = glib::Object::builder()
                .property("spacing", 4)
                .property("valign", gtk::Align::Center)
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
            caps.set_tooltip_text(Some(keys));
            caps
        }
    }
}

/// A section's group and its rows, each with the text the search matches.
type SectionGroup = (adw::PreferencesGroup, Vec<(adw::ActionRow, String)>);

struct State {
    page: adw::PreferencesPage,
    search: gtk::SearchEntry,
    no_match: adw::PreferencesGroup,
    stack: gtk::Stack,
    status: adw::StatusPage,
    /// Section groups and their rows with the text the search matches.
    groups: RefCell<Vec<SectionGroup>>,
    shown: RefCell<Option<Vec<Section>>>,
}

fn build(_ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let intro = adw::PreferencesGroup::builder()
        .title("Keybinds")
        .description("Read from Hyprland. Change them in hyprland.lua.")
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search keybinds")
        .valign(gtk::Align::Center)
        .width_chars(22)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search keybinds")]);
    intro.set_header_suffix(Some(&search));
    page.add(&intro);
    let no_match = adw::PreferencesGroup::builder().visible(false).build();
    page.add(&no_match);

    let status = adw::StatusPage::builder()
        .icon_name(PAGE.icon)
        .title("Reading keybinds…")
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&page, Some("content"));
    stack.add_named(&status, Some("status"));
    stack.set_visible_child_name("status");

    let state = Rc::new(State {
        page,
        search: search.clone(),
        no_match,
        stack: stack.clone(),
        status,
        groups: RefCell::default(),
        shown: RefCell::default(),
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
    stack.connect_map(move |_| state.reload());
    stack.upcast()
}

impl State {
    fn reload(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(load)
                .await
                .unwrap_or_else(|_| Err("reading keybinds panicked".into()));
            let Some(state) = weak.upgrade() else { return };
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
        self.status.set_title(title);
        // The description is markup; errors may contain < or &.
        self.status
            .set_description(Some(&glib::markup_escape_text(description)));
        self.stack.set_visible_child_name("status");
    }

    fn show(&self, sections: Vec<Section>) {
        self.stack.set_visible_child_name("content");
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
                row.add_suffix(&keycaps::KeyCaps::new(keys));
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
        let words: Vec<&str> = query.split_whitespace().collect();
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
    use super::*;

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

    #[test]
    fn groups_like_the_quickshell_page() {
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

    #[test]
    fn parses_hyprctl_json() {
        let json = r#"[{"locked":false,"mouse":false,"modmask":65,"submap":"","key":"X",
            "keycode":0,"description":"Apps: Terminal","dispatcher":"exec","arg":"7"},
            {"modmask":64,"key":"Q"}]"#;
        let binds: Vec<Bind> = serde_json::from_str(json).unwrap();
        let sections = group_keybinds(&binds);
        assert_eq!(sections.len(), 1);
        assert_eq!(pairs(&sections[0]), [("SUPER + SHIFT + X", "Terminal")]);
    }
}
