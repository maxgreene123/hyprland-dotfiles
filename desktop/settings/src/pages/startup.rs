//! Startup Apps: turn XDG autostart entries on or off, remove your own,
//! and add installed apps. The file work is in `autostart.rs`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, pango};

use super::{Ctx, Page};
use crate::autostart::{self, App, Entry};
use crate::{system, task, ui};

pub const PAGE: Page = Page {
    id: "startup",
    title: "Startup Apps",
    icon: "system-run-symbolic",
    keywords: &[
        "add app",
        "autostart",
        "auto start",
        "start at login",
        "launch at login",
        "open at login",
        "run at startup",
        "login items",
        "programs",
        "background apps",
        "boot",
    ],
    build,
};

fn icon_image(icon: &str) -> gtk::Image {
    let image = gtk::Image::new();
    ui::set_app_icon(&image, icon);
    image.set_pixel_size(32);
    image
}

struct State {
    ctx: Rc<Ctx>,
    /// Weak: the page's map handler owns this state.
    page: glib::WeakRef<adw::PreferencesPage>,
    user_group: adw::PreferencesGroup,
    system_group: adw::PreferencesGroup,
    rows: RefCell<Vec<(adw::PreferencesGroup, adw::ActionRow)>>,
    /// Entries with a change in flight: their rows stay insensitive until
    /// the list is read again, so a second toggle never acts on old state.
    pending: RefCell<HashSet<String>>,
    /// The control that lost the focus when its row became insensitive, and
    /// where that row was among the user's own.
    place: RefCell<Option<(ui::Place, Option<usize>)>>,
    reads: ui::Reads,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let (page, state) = new_page(ctx);
    // Re-read whenever the page is shown; the handler owns the state.
    ui::on_visit(&page, move || state.refresh(), || {});
    page.upcast()
}

fn new_page(ctx: &Rc<Ctx>) -> (adw::PreferencesPage, Rc<State>) {
    let page = adw::PreferencesPage::new();
    let user_group = adw::PreferencesGroup::builder()
        .title("Your Startup Apps")
        .description(glib::markup_escape_text(&format!(
            "Start when you log in; changes apply at the next login. Saved in {}",
            system::display_path(&system::autostart_dir())
        )))
        .build();
    let add = ui::icon_button("list-add-symbolic", "Add App…", "Add app");
    user_group.set_header_suffix(Some(&add));
    let system_group = adw::PreferencesGroup::builder()
        .title("Installed by the System")
        .description("Turning one off saves an override with Hidden=true in your folder")
        .build();
    page.add(&user_group);
    page.add(&system_group);

    let state = Rc::new(State {
        ctx: ctx.clone(),
        page: page.downgrade(),
        user_group,
        system_group,
        rows: RefCell::default(),
        pending: RefCell::default(),
        place: RefCell::default(),
        reads: ui::Reads::default(),
    });
    {
        // Weak: the state holds the group this button is in.
        let state = Rc::downgrade(&state);
        add.connect_clicked(move |button| {
            if let Some(state) = state.upgrade() {
                state.add_dialog(button);
            }
        });
    }
    (page, state)
}

impl State {
    fn refresh(self: &Rc<Self>) {
        let read = self.reads.start();
        let weak = Rc::downgrade(self);
        task::read(
            || {
                Ok(autostart::scan(
                    &system::autostart_dir(),
                    &system::system_autostart_dirs(),
                    &autostart::current_desktops(),
                ))
            },
            move |result: Result<Vec<Entry>, String>| {
                let Some(state) = weak.upgrade() else { return };
                match result {
                    Ok(entries) if state.reads.is_newest(read) => state.show(entries),
                    Ok(_) => {}
                    Err(err) => state.ctx.error(&format!("Startup apps: {err}")),
                }
            },
        );
    }

    /// Lists the entries in new rows; the focus stays where it is.
    fn show(self: &Rc<Self>, entries: Vec<Entry>) {
        let Some(page) = self.page.upgrade() else {
            return;
        };
        ui::keep_place(&page, || self.render(entries));
        // The row can wait for another read, after a change of its own.
        if let Some((place, index)) = self.place.take()
            && !place.restore()
        {
            if !self.pending.borrow().is_empty() {
                self.place.replace(Some((place, index)));
            } else if let Some(index) = index {
                self.focus_user_row(index); // it was removed
            }
        }
    }

    /// The rows of "Your Startup Apps".
    fn user_rows(&self) -> Vec<adw::ActionRow> {
        let rows = self.rows.borrow();
        let users = rows.iter().filter(|(group, _)| *group == self.user_group);
        users.map(|(_, row)| row.clone()).collect()
    }

    /// Focuses the user's row that is at `index` now, or the last one.
    fn focus_user_row(&self, index: usize) {
        let rows = self.user_rows();
        if let Some(row) = rows.get(index).or(rows.last()) {
            ui::focus_new(row.upcast_ref());
        }
    }

    fn render(self: &Rc<Self>, entries: Vec<Entry>) {
        for (group, row) in self.rows.take() {
            group.remove(&row);
        }
        let mut rows = Vec::new();
        let mut users = 0;
        for entry in entries {
            let group = if entry.system.is_some() {
                &self.system_group
            } else {
                users += 1;
                &self.user_group
            };
            let row = self.row(entry);
            group.add(&row);
            rows.push((group.clone(), row));
        }
        if users == 0 {
            let empty = adw::ActionRow::builder()
                .title("No startup apps of your own yet")
                .build();
            self.user_group.add(&empty);
            rows.push((self.user_group.clone(), empty));
        }
        self.system_group
            .set_visible(rows.iter().any(|(group, _)| *group == self.system_group));
        self.rows.replace(rows);
    }

    fn row(self: &Rc<Self>, entry: Entry) -> adw::ActionRow {
        let subtitle = match (&entry.skip, entry.comment.is_empty()) {
            (Some(reason), _) => reason.clone(),
            (None, false) => entry.comment.clone(),
            (None, true) => entry.id.clone(),
        };
        // Why it does not start is not cut short.
        let lines = if entry.skip.is_some() { 0 } else { 2 };
        let row = adw::ActionRow::builder()
            .name(&entry.id)
            .subtitle_lines(lines)
            .build();
        ui::set_plain_text(&row, &entry.name, &subtitle);
        let path = entry.user.as_ref().or(entry.system.as_ref());
        if let Some(path) = path {
            row.set_tooltip_text(Some(&system::display_path(path)));
        }
        row.set_sensitive(!self.pending.borrow().contains(&entry.id));
        row.add_prefix(&icon_image(&entry.icon));
        if entry.system.is_none() {
            let label = format!("Remove {}", entry.name);
            let remove = ui::icon_button("user-trash-symbolic", "Remove", &label);
            let state = Rc::downgrade(self);
            let entry = entry.clone();
            remove.connect_clicked(move |button| {
                let Some(state) = state.upgrade() else { return };
                let body = format!(
                    "{} no longer starts at login. Its file in your autostart folder is deleted.",
                    entry.name
                );
                let entry = entry.clone();
                let state = Rc::downgrade(&state);
                ui::confirm(button, "Remove startup app?", &body, "Remove", move || {
                    if let Some(state) = state.upgrade() {
                        // The row of now: the list may have been read again
                        // behind the question.
                        let mut rows = state.user_rows().into_iter();
                        let row = rows.find(|row| row.widget_name() == entry.id);
                        state.change(&entry, row, autostart::remove);
                    }
                });
            });
            row.add_suffix(&remove);
        }
        if entry.skip.is_some() {
            // On or off, it does not start here, though a unit of its own may
            // run it. So no switch: the subtitle says why.
            return row;
        }
        let switch = gtk::Switch::builder()
            .active(entry.enabled)
            .valign(gtk::Align::Center)
            .build();
        switch.update_property(&[gtk::accessible::Property::Label(&format!(
            "Start {} at login",
            entry.name
        ))]);
        row.add_suffix(&switch);
        row.set_activatable_widget(Some(&switch));
        let state = Rc::downgrade(self);
        let weak_row = row.downgrade();
        switch.connect_active_notify(move |switch| {
            let Some(state) = state.upgrade() else { return };
            let on = switch.is_active();
            if on != entry.enabled {
                state.change(&entry, weak_row.upgrade(), move |entry, dir| {
                    autostart::set_enabled(entry, dir, on)
                });
            }
        });
        row
    }

    /// Runs a file change off the main thread, then re-reads the list.
    /// The entry's row stays insensitive until then.
    fn change(
        self: &Rc<Self>,
        entry: &Entry,
        row: Option<adw::ActionRow>,
        apply: impl FnOnce(&Entry, &Path) -> Result<(), String> + Send + 'static,
    ) {
        if !self.pending.borrow_mut().insert(entry.id.clone()) {
            return;
        }
        if let Some(row) = row {
            let place = self.page.upgrade().and_then(|page| ui::Place::of(&page));
            let index = self.user_rows().iter().position(|r| *r == row);
            row.set_sensitive(false);
            if let Some(place) = place.filter(ui::Place::is_lost) {
                self.place.replace(Some((place, index)));
            }
        }
        let entry = entry.clone();
        let id = entry.id.clone();
        let weak = Rc::downgrade(self);
        task::run(
            move || apply(&entry, &system::autostart_dir()),
            move |result| {
                let Some(state) = weak.upgrade() else { return };
                state.pending.borrow_mut().remove(&id);
                if let Err(err) = result {
                    state.ctx.error(&err);
                }
                state.refresh();
            },
        );
    }

    fn add_dialog(self: &Rc<Self>, parent: &gtk::Button) {
        let dialog = adw::Dialog::builder()
            .title("Add Startup App")
            .content_width(440)
            .content_height(560)
            .build();
        let search = ui::search_entry("Search apps");
        search.set_hexpand(true);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .valign(gtk::Align::Start)
            .build();
        list.add_css_class("boxed-list");
        let loading = gtk::Label::builder()
            .label("Loading apps…")
            .margin_top(24)
            .build();
        loading.add_css_class("dim-label");
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(6)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        content.append(&search);
        content.append(&loading);
        content.append(&list);
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&content)
            .build();
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&scrolled));
        dialog.set_child(Some(&view));
        {
            // Weak: the search entry's handler holds the list.
            let search = search.downgrade();
            list.set_filter_func(move |row| {
                let query = search
                    .upgrade()
                    .map(|s| s.text().trim().to_lowercase())
                    .unwrap_or_default();
                query.is_empty() || row.widget_name().to_lowercase().contains(&query)
            });
        }
        {
            let list = list.clone();
            search.connect_search_changed(move |_| list.invalidate_filter());
        }
        {
            // The search box takes Escape, which else closes a dialog.
            let dialog = dialog.downgrade();
            search.connect_stop_search(move |_| {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.close();
                }
            });
        }
        let apps: Rc<RefCell<Vec<App>>> = Rc::default();
        {
            let apps = apps.clone();
            let state = Rc::downgrade(self);
            let dialog = dialog.downgrade();
            list.connect_row_activated(move |_, row| {
                let (Some(state), Some(dialog)) = (state.upgrade(), dialog.upgrade()) else {
                    return;
                };
                let Some(app) = apps.borrow().get(row.index() as usize).cloned() else {
                    return;
                };
                dialog.close();
                let weak = Rc::downgrade(&state);
                task::run(
                    move || {
                        autostart::add(
                            &app.path,
                            &system::autostart_dir(),
                            &system::system_autostart_dirs(),
                            &autostart::current_desktops(),
                        )
                        .map(|skip| (app.name, skip))
                    },
                    move |result| {
                        let Some(state) = weak.upgrade() else { return };
                        match result {
                            Ok((name, None)) => {
                                state.ctx.toast(&format!("{name} starts at the next login"))
                            }
                            Ok((name, Some(reason))) => state
                                .ctx
                                .error(&format!("{name} is on, but does not start here: {reason}")),
                            Err(err) => state.ctx.error(&err),
                        }
                        state.refresh();
                    },
                );
            });
        }
        let weak_list = list.downgrade();
        task::read(
            || Ok(autostart::installed_apps()),
            move |result: Result<Vec<App>, String>| {
                let Some(list) = weak_list.upgrade() else {
                    return;
                };
                loading.set_visible(false);
                let found = result.unwrap_or_default();
                for app in &found {
                    let row = adw::ActionRow::builder()
                        .title(&app.name)
                        .use_markup(false)
                        .activatable(true)
                        .name(&app.name)
                        .build();
                    row.add_prefix(&icon_image(&app.icon));
                    list.append(&row);
                }
                // Shown while no row is visible: none installed, or the
                // search hides them all.
                let label = gtk::Label::builder()
                    .label(if found.is_empty() {
                        "No apps found"
                    } else {
                        "No matching apps"
                    })
                    .ellipsize(pango::EllipsizeMode::End)
                    .margin_top(12)
                    .margin_bottom(12)
                    .margin_start(12)
                    .margin_end(12)
                    .build();
                label.add_css_class("dim-label");
                list.set_placeholder(Some(&label));
                apps.replace(found);
            },
        );
        dialog.present(Some(parent));
        search.grab_focus();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gtk::gdk;
    use gtk::prelude::GtkWindowExt;

    use super::super::screen::{self, Screen, Shown};
    use super::super::testing::{self, find, row, settle, wait};
    use super::*;

    /// A scratch folder with three startup apps.
    fn three_apps(name: &str) -> std::path::PathBuf {
        let dir = system::scratch_dir(name);
        let folder = dir.join("config/autostart");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["A one", "A two", "A three"] {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=sh\n");
            std::fs::write(folder.join(format!("{name}.desktop")), text).unwrap();
        }
        dir
    }

    /// A change makes the row insensitive, which drops the focus, and then
    /// replaces every row: the switch must have it again.
    #[test]
    fn a_toggled_switch_keeps_the_focus() {
        let dir = three_apps("startup-focus");
        system::gtk_child("pages::startup::tests::child_toggle", &dir);
    }

    /// The row that takes the place of a removed one has the focus, else the
    /// last; it stays in the user's own list.
    #[test]
    fn a_removed_app_leaves_the_focus_in_its_list() {
        let dir = three_apps("startup-remove");
        system::gtk_child("pages::startup::tests::child_remove", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_removed_app_leaves_the_focus_in_its_list"]
    fn child_remove() {
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        let entry = |name: &str| {
            let entries = autostart::scan(&system::autostart_dir(), &[], &[]);
            entries.into_iter().find(|e| e.name == name).unwrap()
        };
        // One of the system's in between, whatever this one has.
        let mut other = entry("A two");
        other.name = "A system".into();
        other.system = Some("/a/system.desktop".into());
        let mut entries = vec![entry("A one"), entry("A three"), entry("A two")];
        entries.insert(1, other);
        state.show(entries);
        let remove = |name: &str, then: &str| {
            let old: adw::ActionRow = row(&page, name);
            old.grab_focus();
            state.change(&entry(name), Some(old), autostart::remove);
            let focused = || {
                let focus = GtkWindowExt::focus(&window).and_downcast::<adw::ActionRow>();
                focus.map(|row| row.title())
            };
            assert!(
                wait(|| focused().is_some_and(|title| title == then)),
                "{:?} after {name}",
                focused()
            );
        };
        remove("A one", "A three");
        remove("A two", "A three");
        remove("A three", "No startup apps of your own yet");
    }

    /// The list is read again behind the question, as after another change:
    /// the row that was asked about is a new one by the time of the answer.
    #[test]
    fn a_redraw_behind_the_question_keeps_the_focus_in_the_list() {
        let dir = three_apps("startup-remove-behind");
        system::gtk_child("pages::startup::tests::child_remove_behind", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_redraw_behind_the_question_keeps_the_focus_in_the_list"]
    fn child_remove_behind() {
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        state.refresh();
        assert!(wait(|| state.user_rows().len() == 3));
        let remove = find::<gtk::Button>(&row::<adw::ActionRow>(&page, "A one")).remove(0);
        remove.grab_focus();
        remove.emit_clicked();
        let question = window.visible_dialog().expect("a question");
        let text = "[Desktop Entry]\nType=Application\nName=A four\nExec=sh\n";
        std::fs::write(system::autostart_dir().join("A four.desktop"), text).unwrap();
        state.refresh();
        assert!(wait(|| state.user_rows().len() == 4));
        testing::press(&question, "Remove");
        let focused = || {
            let focus = GtkWindowExt::focus(&window).and_downcast::<adw::ActionRow>();
            focus.map(|row| row.title())
        };
        assert!(
            wait(|| focused().is_some_and(|title| title == "A three")),
            "{:?}",
            focused()
        );
    }

    /// Two startup apps can have the same name: the answer is about the one
    /// that was asked about.
    #[test]
    fn a_removed_app_with_the_name_of_another_leaves_the_focus_in_its_place() {
        let dir = three_apps("startup-remove-same");
        for id in ["B", "C"] {
            let text = "[Desktop Entry]\nType=Application\nName=Same\nExec=sh\n";
            std::fs::write(dir.join(format!("config/autostart/{id}.desktop")), text).unwrap();
        }
        system::gtk_child("pages::startup::tests::child_remove_same", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_removed_app_with_the_name_of_another_leaves_the_focus_in_its_place"]
    fn child_remove_same() {
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        state.refresh();
        assert!(wait(|| state.user_rows().len() == 5));
        let before = state.user_rows();
        let titles: Vec<_> = before.iter().map(|row| row.title()).collect();
        assert_eq!(titles, ["A one", "A three", "A two", "Same", "Same"]);
        let remove = find::<gtk::Button>(&before[4]).remove(0);
        remove.grab_focus();
        remove.emit_clicked();
        testing::press(&window.visible_dialog().expect("a question"), "Remove");
        // Locked until the list is read again, so it is not changed twice.
        assert!(before[3].is_sensitive() && !before[4].is_sensitive());
        assert!(wait(|| state.user_rows().len() == 4));
        let last = state.user_rows().remove(3);
        assert!(wait(|| last.is_focus()));
    }

    /// A switch that is on says that the app starts. An entry that never
    /// does here has none; your own can still be removed.
    #[test]
    fn an_entry_that_does_not_start_has_no_switch() {
        let dir = three_apps("startup-skip");
        for (name, line) in [
            ("Elsewhere", "Exec=sh\nOnlyShowIn=No such desktop;"),
            ("Own unit", "Exec=sh\nX-systemd-skip=true"),
            ("Gone", "Exec=no-such-program"),
            ("Off", "Exec=sh\nHidden=true"),
        ] {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\n{line}\n");
            std::fs::write(dir.join(format!("config/autostart/{name}.desktop")), text).unwrap();
        }
        system::gtk_child("pages::startup::tests::child_skip", &dir);
    }

    #[test]
    #[ignore = "run in a child process by an_entry_that_does_not_start_has_no_switch"]
    fn child_skip() {
        let (page, state) = new_page(&testing::ctx());
        state.show(autostart::scan(&system::autostart_dir(), &[], &[]));
        for (name, on) in [
            ("A one", Some(true)),
            ("Off", Some(false)),
            ("Elsewhere", None),
            ("Own unit", None),
            ("Gone", None),
        ] {
            let row: adw::ActionRow = row(&page, name);
            let switch = find::<gtk::Switch>(&row).pop();
            assert_eq!(switch.map(|switch| switch.is_active()), on, "{name}");
            assert_eq!(find::<gtk::Button>(&row).len(), 1, "{name}");
        }
    }

    /// The search box has the focus and Escape first.
    #[test]
    fn escape_closes_the_add_dialog() {
        let dir = system::scratch_dir("startup-escape");
        system::gtk_child("pages::startup::tests::child_escape", &dir);
    }

    #[test]
    #[ignore = "run in a child process by escape_closes_the_add_dialog"]
    fn child_escape() {
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        state.add_dialog(&find::<gtk::Button>(&page)[0]);
        let dialog = window.visible_dialog().unwrap();
        find::<gtk::SearchEntry>(&dialog)[0].emit_by_name::<()>("stop-search", &[]);
        assert!(wait(|| window.visible_dialog().is_none()));
    }

    #[test]
    #[ignore = "run in a child process by a_toggled_switch_keeps_the_focus"]
    fn child_toggle() {
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        state.refresh();
        let listed = || !state.rows.borrow().is_empty();
        assert!(wait(listed));
        let switch = |name: &str| {
            let row: adw::ActionRow = row(&page, name);
            find::<gtk::Switch>(&row).remove(0)
        };
        let focus = || GtkWindowExt::focus(&window);
        // The list was read after every change.
        let settled = |old: &gtk::Switch| {
            assert!(wait(
                || old.root().is_none() && state.pending.borrow().is_empty()
            ));
        };

        let old = switch("A two");
        old.grab_focus();
        old.set_active(false);
        settled(&old);
        let new = switch("A two");
        assert!(!new.is_active());
        assert_eq!(focus().as_ref(), Some(new.upcast_ref()));

        // The row can have it instead, and a second change can be waiting
        // when the list is shown.
        let old = switch("A one");
        let row_one: adw::ActionRow = row(&page, "A one");
        switch("A two").set_active(true);
        row_one.grab_focus();
        old.set_active(false);
        settled(&old);
        assert!(wait(
            || switch("A two").is_active() && !switch("A one").is_active()
        ));
        let row_one: adw::ActionRow = row(&page, "A one");
        assert!(wait(|| focus().as_ref() == Some(row_one.upcast_ref())));

        // The user went on to another row before the list was shown.
        let old = switch("A one");
        old.set_active(true);
        switch("A three").grab_focus();
        settled(&old);
        assert_eq!(focus().as_ref(), Some(switch("A three").upcast_ref()));
    }

    /// 60 characters.
    const LONG: &str = "An app with a name of sixty characters that goes on and on 1";

    /// A child of its own with the page on a private screen, with the startup
    /// apps `users` and `systems`: the name of each, and more of its file.
    fn on_screen(name: &str, users: &[(&str, &str)], systems: &[(&str, &str)]) {
        let dir = system::scratch_dir(&format!("startup-{name}"));
        screen::commands(&dir);
        for (folder, apps) in [("config/autostart", users), ("etc/autostart", systems)] {
            let folder = dir.join(folder);
            std::fs::create_dir_all(&folder).unwrap();
            for (name, more) in apps {
                std::fs::write(folder.join(format!("{name}.desktop")), entry(name, more)).unwrap();
            }
        }
        system::gtk_child(&format!("pages::startup::tests::child_{name}"), &dir);
    }

    fn entry(name: &str, more: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec=sh\n{more}")
    }

    /// The user's file for `name`.
    fn file(name: &str) -> Option<String> {
        std::fs::read_to_string(system::autostart_dir().join(format!("{name}.desktop"))).ok()
    }

    /// The titles in the list called `group`.
    fn titles(shown: &Shown, group: &str) -> Vec<String> {
        let groups = find::<adw::PreferencesGroup>(&shown.page).into_iter();
        let mut groups = groups.filter(|g| g.title() == group);
        let rows = find::<adw::ActionRow>(&groups.next().unwrap());
        rows.iter().map(|row| row.title().into()).collect()
    }

    const YOURS: &str = "Your Startup Apps";
    const SYSTEMS: &str = "Installed by the System";

    /// The switch of an app, once its row can be used.
    fn switch(shown: &Shown, name: &str) -> gtk::Switch {
        let ready = || row::<adw::ActionRow>(&shown.page, name).is_sensitive();
        assert!(wait(ready), "{name}");
        find::<gtk::Switch>(&row::<adw::ActionRow>(&shown.page, name)).remove(0)
    }

    /// Switches of both lists, the trash and its question, and changes from
    /// outside.
    #[test]
    fn startup_apps_are_switched_and_removed() {
        on_screen(
            "switched",
            &[("Mine", ""), ("Other", "Hidden=true\n"), ("Third", "")],
            &[
                ("System", "Comment=Something of the system\n"),
                ("Hidden", "Hidden=true\n"),
            ],
        );
    }

    #[test]
    #[ignore = "run in a child process by startup_apps_are_switched_and_removed"]
    fn child_switched() {
        screen::own_apps_only();
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("startup", 800);
        assert!(wait(|| titles(&shown, YOURS) == ["Mine", "Other", "Third"]));
        assert_eq!(titles(&shown, SYSTEMS), ["Hidden", "System"]);

        // By mouse on the row, by keyboard on the switch.
        for (name, on, line) in [
            ("Mine", false, "Hidden=true"),
            ("Other", true, "Hidden=false"),
        ] {
            assert_eq!(switch(&shown, name).is_active(), !on);
            screen.click(&row::<adw::ActionRow>(&shown.page, name));
            assert!(
                wait(|| file(name).is_some_and(|text| text.contains(line))),
                "{:?}",
                file(name)
            );
            assert_eq!(switch(&shown, name).is_active(), on);
            assert_eq!(shown.focused(), name);
        }
        switch(&shown, "System").grab_focus();
        screen.key(gdk::Key::space);
        assert!(wait(
            || file("System").is_some_and(|text| text.contains("Hidden=true"))
        ));
        assert!(!switch(&shown, "System").is_active());
        assert_eq!(shown.focused(), "System");
        screen.key(gdk::Key::space);
        assert!(wait(|| file("System").is_none()));
        assert!(switch(&shown, "System").is_active());

        // Five fast clicks: the first locks the row until it is saved.
        screen.click_fast(&switch(&shown, "Third"));
        assert!(wait(|| file("Third").unwrap().contains("Hidden=true")));
        assert!(!switch(&shown, "Third").is_active());
        assert!(file("Third").unwrap().contains("Hidden=true"));

        // Toggled, and the page left and entered at once.
        screen.click(&switch(&shown, "Mine"));
        shown.leave();
        shown.enter();
        assert!(wait(|| file("Mine").unwrap().contains("Hidden=false")));
        assert!(switch(&shown, "Mine").is_active());

        // The question: refused, then confirmed.
        let trash =
            |name: &str| find::<gtk::Button>(&row::<adw::ActionRow>(&shown.page, name)).remove(0);
        trash("Other").grab_focus();
        screen.key(gdk::Key::Return);
        assert!(wait(|| shown.window.visible_dialog().is_some()));
        settle(Duration::from_millis(50));
        screen.key(gdk::Key::Return); // Cancel has the focus
        assert!(wait(|| shown.window.visible_dialog().is_none()));
        assert!(file("Other").is_some());
        assert_eq!(shown.focused(), "Other");
        screen.click(&trash("Other"));
        assert!(wait(|| shown.window.visible_dialog().is_some()));
        settle(Duration::from_millis(50));
        let dialog = shown.window.visible_dialog().unwrap();
        let mut buttons = find::<gtk::Button>(&dialog).into_iter();
        screen.click(
            &buttons
                .find(|b| b.label().is_some_and(|l| l == "Remove"))
                .unwrap(),
        );
        assert!(wait(|| titles(&shown, YOURS) == ["Mine", "Third"]));
        assert!(file("Other").is_none());
        assert_eq!(shown.focused(), "Third");
        assert_eq!(shown.toast(), None);

        // Deleted by someone else, then switched: that is said, and the list
        // is up to date.
        let path = |name: &str| system::autostart_dir().join(format!("{name}.desktop"));
        std::fs::remove_file(path("Third")).unwrap();
        screen.click(&switch(&shown, "Third"));
        assert!(wait(|| shown.toast().is_some_and(
            |toast| toast.ends_with("Third.desktop has no file")
        )));
        assert!(wait(|| titles(&shown, YOURS) == ["Mine"]));
        // Added by someone else: there on the next visit.
        std::fs::write(path("New"), entry("New", "")).unwrap();
        shown.leave();
        shown.enter();
        assert!(wait(|| titles(&shown, YOURS) == ["Mine", "New"]));
    }

    /// The window to add an app: searched, picked, picked again, and closed.
    #[test]
    fn an_app_is_added_from_the_list() {
        on_screen("added", &[], &[]);
    }

    #[test]
    #[ignore = "run in a child process by an_app_is_added_from_the_list"]
    fn child_added() {
        screen::own_apps_only();
        let many: Vec<_> = (0..150)
            .map(|n| (format!("n{n}"), format!("Number {n:03}")))
            .collect();
        let many = many
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str(), &[][..]));
        let names = [
            LONG,
            "🎬 Filme",
            "נגן מוזיקה",
            "Anappwithanameofsixtycharactersthatgoesonandonwithoutaspace1",
        ];
        let ids = ["a", "b", "c", "d"];
        let mut apps: Vec<_> = ids
            .into_iter()
            .zip(names)
            .map(|(id, name)| (id, name, &[][..]))
            .collect();
        apps.extend(many);
        screen::install(&apps);
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("startup", 360);
        let none = "No startup apps of your own yet";
        assert!(wait(|| titles(&shown, YOURS) == [none]));
        // No heading over nothing.
        let groups = find::<adw::PreferencesGroup>(&shown.page).into_iter();
        let groups = groups
            .filter(|group| group.is_visible())
            .map(|group| group.title());
        assert_eq!(groups.collect::<Vec<_>>(), [YOURS]);
        shown.assert_nothing_is_cut();
        let buttons = find::<gtk::Button>(&shown.page).into_iter();
        let mut buttons = buttons.filter(|b| b.tooltip_text().is_some_and(|t| t == "Add App…"));
        let add = buttons.next().unwrap();
        let open = || {
            add.grab_focus();
            screen.key(gdk::Key::Return);
            assert!(wait(|| shown.window.visible_dialog().is_some()));
            let dialog = shown.window.visible_dialog().unwrap();
            assert!(wait(|| find::<adw::ActionRow>(&dialog).len() == 154));
            settle(Duration::from_millis(50));
            dialog
        };
        let closed = || shown.window.visible_dialog().is_none();
        let listed = |dialog: &adw::Dialog| {
            let rows = find::<adw::ActionRow>(dialog)
                .into_iter()
                .filter(|row| row.is_mapped());
            rows.map(|row| row.title().to_string()).collect::<Vec<_>>()
        };

        let dialog = open();
        for label in find::<gtk::Label>(&dialog) {
            assert!(
                !label.is_mapped() || !label.layout().is_ellipsized(),
                "cut: {:?}",
                label.text()
            );
        }
        screen.type_text("zzz");
        assert!(wait(|| listed(&dialog).is_empty()));
        let says = |text: &str| {
            find::<gtk::Label>(&dialog)
                .iter()
                .any(|l| l.is_mapped() && l.text() == text)
        };
        assert!(says("No matching apps"));
        screen.key(gdk::Key::Escape);
        assert!(wait(closed));
        assert!(add.is_focus());

        // By keyboard and by mouse.
        let dialog = open();
        screen.type_text("SIXTY char");
        assert!(wait(|| listed(&dialog) == [LONG]));
        screen.key(gdk::Key::Down);
        screen.key(gdk::Key::Return);
        assert!(wait(closed));
        shown.close_toast(&format!("{LONG} starts at the next login"));
        assert!(wait(|| titles(&shown, YOURS) == [LONG]));
        assert!(system::autostart_dir().join("a.desktop").exists());
        let dialog = open();
        screen.type_text("filme");
        assert!(wait(|| listed(&dialog).len() == 1));
        let mut rows = find::<adw::ActionRow>(&dialog).into_iter();
        screen.click(&rows.find(|row| row.is_mapped()).unwrap());
        shown.close_toast("🎬 Filme starts at the next login");
        assert!(wait(|| titles(&shown, YOURS).len() == 2));

        // One that is there but off is turned on again.
        screen.click(&switch(&shown, LONG));
        assert!(!switch(&shown, LONG).is_active());
        let dialog = open();
        screen.type_text("sixty char");
        assert!(wait(|| listed(&dialog) == [LONG]));
        let mut rows = find::<adw::ActionRow>(&dialog).into_iter();
        screen.click(&rows.find(|row| row.is_mapped()).unwrap());
        shown.close_toast(&format!("{LONG} starts at the next login"));
        assert!(wait(|| switch(&shown, LONG).is_active()));
        assert_eq!(titles(&shown, YOURS).len(), 2);
        shown.assert_nothing_is_cut();

        // No permission to write: said, and nothing changes.
        std::fs::remove_dir_all(system::autostart_dir()).unwrap();
        std::fs::write(system::autostart_dir(), "").unwrap();
        let dialog = open();
        screen.type_text("filme");
        assert!(wait(|| listed(&dialog).len() == 1));
        let mut rows = find::<adw::ActionRow>(&dialog).into_iter();
        screen.click(&rows.find(|row| row.is_mapped()).unwrap());
        assert!(wait(|| shown
            .toast()
            .is_some_and(|toast| toast.contains("File exists"))));
        assert!(wait(|| titles(&shown, YOURS) == [none]));
    }

    /// Forty startup apps with long names, in the narrowest window.
    #[test]
    fn forty_startup_apps_fit_the_narrowest_window() {
        let names: Vec<_> = (0..33).map(|n| format!("Number {n:02}")).collect();
        let mut users: Vec<_> = names.iter().map(|name| (name.as_str(), "")).collect();
        users.extend([
            (
                LONG,
                "Comment=And a comment that takes the second line, too\n",
            ),
            ("🎬 Filme", ""),
            ("נגן מוזיקה", ""),
            (
                "Anappwithanameofsixtycharactersthatgoesonandonwithoutaspace1",
                "Comment=Something\n",
            ),
            ("Elsewhere", "OnlyShowIn=GNOME;KDE;XFCE;Cinnamon;MATE;\n"),
            ("Not here", "NotShowIn=Hyprland;\n"),
            (
                "Gone",
                "TryExec=/opt/some-program/bin/some-program-that-is-gone\n",
            ),
        ]);
        on_screen("forty", &users, &[("System", "")]);
    }

    #[test]
    #[ignore = "run in a child process by forty_startup_apps_fit_the_narrowest_window"]
    fn child_forty() {
        screen::own_apps_only();
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("startup", 360);
        assert!(wait(|| titles(&shown, YOURS).len() == 40));
        screen.scroll_to(row::<adw::ActionRow>(&shown.page, LONG).upcast_ref());
        screen.scroll_to(row::<adw::ActionRow>(&shown.page, "Gone").upcast_ref());
        shown.assert_nothing_is_cut();
        // One in the middle keeps its place when it is switched.
        let place = |name: &str| {
            let row: adw::ActionRow = row(&shown.page, name);
            row.compute_point(&shown.window, &gtk::graphene::Point::zero())
                .unwrap()
                .y()
        };
        let switch = |name: &str| switch(&shown, name);
        screen.scroll_to(switch("Number 20").upcast_ref());
        let before = place("Number 20");
        let focus = shown.focused();
        screen.click(&switch("Number 20"));
        assert!(wait(|| file("Number 20").unwrap().contains("Hidden=true")));
        assert!(!switch("Number 20").is_active());
        settle(Duration::from_millis(100));
        // A click on the switch does not move the focus.
        assert_eq!((place("Number 20"), shown.focused()), (before, focus));
    }
}
