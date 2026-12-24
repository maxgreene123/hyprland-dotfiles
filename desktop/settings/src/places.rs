//! Lists that change while somebody looks at them: the networks and devices
//! that a scan finds. A row must not move from under the pointer just before
//! a click, so the rows keep their places while somebody is on them.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;

use crate::task::Debounce;
use crate::ui;

/// How often to look whether somebody is still on the rows.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// An item of a list and where its row is.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<T> {
    /// The group with the row, counted from the top.
    pub group: usize,
    pub item: T,
    /// It is not there any more. Its row only keeps the ones below in place.
    pub gone: bool,
}

impl<T> Placed<T> {
    pub fn new(group: usize, item: T) -> Self {
        Self {
            group,
            item,
            gone: false,
        }
    }
}

/// The places of the rows on screen.
pub struct Places<T>(RefCell<Vec<Placed<T>>>);

impl<T> Default for Places<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<T: Clone + PartialEq> Places<T> {
    /// The rows to show for `sorted`, of each group the first `limit(group)`,
    /// and whether they are as sorted. While somebody is on the group `used`
    /// every row stays where it is, also one that is gone, and new ones come
    /// after them. Those of the groups above it wait: they would move it.
    pub fn arrange(
        &self,
        sorted: Vec<Placed<T>>,
        used: Option<usize>,
        limit: impl Fn(usize) -> usize,
        same: impl Fn(&T, &T) -> bool,
    ) -> (Vec<Placed<T>>, bool) {
        let cut = |rows: Vec<Placed<T>>| -> Vec<Placed<T>> {
            let first = |(at, row): &(usize, Placed<T>)| {
                let above = rows[..*at].iter().filter(|r| r.group == row.group);
                above.count() < limit(row.group)
            };
            let rows = rows.iter().cloned().enumerate().filter(first);
            rows.map(|(_, row)| row).collect()
        };
        let shown = self.0.take();
        let placed = match used.filter(|_| !shown.is_empty()) {
            Some(used) => cut(keep(shown, sorted.clone(), used, same)),
            None => cut(sorted.clone()),
        };
        self.0.replace(placed.clone());
        let is_sorted = placed == cut(sorted);
        (placed, is_sorted)
    }

    /// Sorts the next time in any case: the page opens, or somebody asked for
    /// a scan.
    pub fn clear(&self) {
        self.0.take();
    }

    /// Keeps no place for the item that `is_it`: somebody removed it here.
    pub fn remove(&self, is_it: impl Fn(&T) -> bool) {
        self.0.borrow_mut().retain(|row| !is_it(&row.item));
    }
}

/// `sorted` in the places of the rows `shown`.
fn keep<T>(
    shown: Vec<Placed<T>>,
    mut sorted: Vec<Placed<T>>,
    used: usize,
    same: impl Fn(&T, &T) -> bool,
) -> Vec<Placed<T>> {
    let mut placed = Vec::new();
    for old in shown {
        let now = sorted.iter().position(|new| same(&new.item, &old.item));
        placed.push(match now {
            Some(index) => Placed::new(old.group, sorted.remove(index).item),
            None => Placed { gone: true, ..old },
        });
    }
    placed.extend(sorted.into_iter().filter(|new| new.group >= used));
    placed.sort_by_key(|row| row.group); // stable
    placed
}

/// The name of a group on a page: one whose rows can move, or another.
#[derive(Clone, PartialEq)]
pub enum Name {
    List(String),
    Fixed(String),
}

/// The groups of a page that is redrawn while somebody looks at it. They stay
/// when their rows are replaced: a new group does not know for a moment that
/// the pointer is on it.
pub struct Groups {
    page: adw::PreferencesPage,
    groups: RefCell<Vec<(Name, adw::PreferencesGroup)>>,
    rows: RefCell<Vec<(adw::PreferencesGroup, gtk::Widget)>>,
    waiting: Debounce,
}

impl Groups {
    pub fn new(page: &adw::PreferencesPage) -> Self {
        Self {
            page: page.clone(),
            groups: RefCell::default(),
            rows: RefCell::default(),
            waiting: Debounce::default(),
        }
    }

    /// The groups with these names, from the top.
    pub fn named(&self, names: &[Name]) -> Vec<adw::PreferencesGroup> {
        if !self.groups.borrow().iter().map(|(name, _)| name).eq(names) {
            let new = names.iter().map(|name| {
                let group = adw::PreferencesGroup::new();
                self.page.add(&group);
                (name.clone(), group)
            });
            let new = new.collect();
            self.remove(self.groups.replace(new));
        }
        let groups = self.groups.borrow();
        groups.iter().map(|(_, group)| group.clone()).collect()
    }

    /// Puts `rows` in the place of the ones before, in all groups.
    pub fn show(&self, rows: Vec<(adw::PreferencesGroup, gtk::Widget)>) {
        for (group, row) in &rows {
            group.add(row);
        }
        // Only now: a list without rows is hidden, and nobody is on it then.
        for (group, row) in self.rows.replace(rows) {
            group.remove(&row);
        }
    }

    pub fn clear(&self) {
        self.remove(self.groups.take());
    }

    fn remove(&self, groups: Vec<(Name, adw::PreferencesGroup)>) {
        self.rows.take();
        for (_, group) in groups {
            self.page.remove(&group);
        }
    }

    /// The last list with somebody on its rows; its title and the button
    /// beside that do not count. `None` if `named` has to make new groups.
    pub fn used(&self, names: &[Name]) -> Option<usize> {
        let groups = self.groups.borrow();
        let is_same = groups.iter().map(|(name, _)| name).eq(names);
        self.used_list().filter(|_| is_same)
    }

    fn used_list(&self) -> Option<usize> {
        let used = |(name, group): &(Name, adw::PreferencesGroup)| {
            matches!(name, Name::List(_)) && ui::find::<gtk::ListBox>(group).iter().any(is_used)
        };
        self.groups.borrow().iter().rposition(used)
    }

    /// Whether a mouse button is held down on the page, or Enter just pressed
    /// a button there: GTK clicks a moment later. A redraw before that takes
    /// the button away, and nothing happens.
    pub fn is_pressed(&self) -> bool {
        let window = self.page.root().and_downcast::<gtk::Window>();
        let focus = window.and_then(|window| gtk::prelude::GtkWindowExt::focus(&window));
        self.page.state_flags().contains(gtk::StateFlags::ACTIVE)
            || focus.is_some_and(|focus| {
                focus.has_css_class("keyboard-activating") && focus.is_ancestor(&self.page)
            })
    }

    /// Runs `redraw` once nobody is on the rows, or presses a button. GTK has
    /// no signal for all of it.
    pub fn when_free(self: &Rc<Self>, redraw: impl FnOnce() + 'static) {
        let weak = Rc::downgrade(self);
        self.waiting.schedule(LOOK_AGAIN, move || {
            let Some(groups) = weak.upgrade() else { return };
            if groups.is_pressed() || groups.used_list().is_some() {
                groups.when_free(redraw);
            } else {
                redraw();
            }
        });
    }
}

/// Keeps the place of an item that is gone. It can have the focus.
pub fn gone_row(name: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    ui::set_plain_text(&row, name, "No longer found");
    row.add_css_class("dim-label");
    row
}

/// Whether the pointer or the keyboard is on `list`. The keyboard is for as
/// long as GTK shows the focus, some seconds after the last key: a click
/// leaves the focus there too. When rows move, the focus goes along.
fn is_used(list: &gtk::ListBox) -> bool {
    let flags = list.state_flags();
    let window = list.root().and_downcast::<gtk::Window>();
    flags.contains(gtk::StateFlags::PRELIGHT)
        || (flags.contains(gtk::StateFlags::FOCUS_WITHIN)
            && window.is_some_and(|window| window.gets_focus_visible()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Placed<char>> {
        let groups = text.split('|').enumerate();
        let row = |group| move |item| Placed::new(group, item);
        groups
            .flat_map(|(group, items)| items.chars().map(row(group)))
            .collect()
    }

    /// `a` and `b` in the first group, and in the second `c`, which is gone:
    /// `ab|C`.
    fn text(rows: &[Placed<char>]) -> String {
        let mut text = String::new();
        for row in rows {
            while text.matches('|').count() < row.group {
                text.push('|');
            }
            let gone = row.item.to_ascii_uppercase();
            text.push(if row.gone { gone } else { row.item });
        }
        text
    }

    #[test]
    fn rows_stay_while_somebody_is_on_them() {
        for (shown, now, used, expected) in [
            ("abc", "cab", None, "cab"),
            ("abc", "cab", Some(0), "abc"),
            // New ones come last, in their order.
            ("bd", "abcd", Some(0), "bdac"),
            // One that is gone keeps its place.
            ("abc", "ac", Some(0), "aBc"),
            // One that belongs into the other group now stays for so long.
            ("ab|cd", "adb|c", Some(1), "ab|cd"),
            ("ab|cd", "adb|c", None, "adb|c"),
            // A new one above would move the group that is used.
            ("ab|cd", "aeb|fcd", Some(1), "ab|cdf"),
            ("ab|cd", "aeb|fcd", Some(0), "abe|cdf"),
            // Four a group: one that is no longer among the first stays.
            ("abcd|e", "fabcd|eghij", None, "fabc|eghi"),
            ("abcd|e", "fabcd|eghij", Some(0), "abcd|eghi"),
        ] {
            let places = Places::default();
            let arrange = |now, used| places.arrange(rows(now), used, |_| 4, |a, b| a == b);
            assert_eq!(text(&arrange(shown, None).0), shown);
            let (placed, is_sorted) = arrange(now, used);
            assert_eq!(text(&placed), expected, "{shown} to {now}, on {used:?}");
            assert_eq!(is_sorted, used.is_none());
            assert!(arrange(now, None).1);
        }
    }

    #[test]
    fn a_scan_by_hand_sorts_once() {
        let places = Places::default();
        let arrange = |now| {
            let (placed, _) = places.arrange(rows(now), Some(0), |_| 4, |a, b| a == b);
            text(&placed)
        };
        assert_eq!(arrange("ab"), "ab");
        assert_eq!(arrange("ba"), "ab");
        places.clear();
        assert_eq!(arrange("ba"), "ba");
        assert_eq!(arrange("ab"), "ba");
        // One that was removed here leaves no gap.
        places.remove(|item| *item == 'b');
        assert_eq!(arrange("a"), "a");
    }
}
