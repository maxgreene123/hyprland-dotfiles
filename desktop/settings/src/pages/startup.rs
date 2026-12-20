//! Startup Apps: turn XDG autostart entries on or off, remove your own,
//! and add installed apps. The file work is in `autostart.rs`.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib, pango};

use super::{Ctx, Page};
use crate::autostart::{self, App, Entry};
use crate::{system, task, ui};

pub const PAGE: Page = Page {
    id: "startup",
    title: "Startup Apps",
    icon: "system-run-symbolic",
    keywords: &["autostart", "login", "startup", "background apps", "boot"],
    build,
};

const FALLBACK_ICON: &str = "application-x-executable-symbolic";

fn icon_image(icon: &str) -> gtk::Image {
    let image = match gio::Icon::for_string(icon) {
        Ok(gicon) if !icon.is_empty() => gtk::Image::from_gicon(&gicon),
        _ => gtk::Image::from_icon_name(FALLBACK_ICON),
    };
    image.set_pixel_size(32);
    image
}

struct State {
    ctx: Rc<Ctx>,
    user_group: adw::PreferencesGroup,
    system_group: adw::PreferencesGroup,
    rows: RefCell<Vec<(adw::PreferencesGroup, adw::ActionRow)>>,
    /// Entries with a change in flight: their rows stay insensitive until
    /// the list is read again, so a second toggle never acts on old state.
    pending: RefCell<HashSet<String>>,
    /// Bumped per read; an older read that finishes later is dropped.
    generation: Cell<u64>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let user_group = adw::PreferencesGroup::builder()
        .title("Your Startup Apps")
        .description(glib::markup_escape_text(&format!(
            "Start when you log in; changes apply at the next login. Saved in {}",
            system::display_path(&system::autostart_dir())
        )))
        .build();
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text("Add App…")
        .valign(gtk::Align::Center)
        .build();
    add.add_css_class("flat");
    add.update_property(&[gtk::accessible::Property::Label("Add app")]);
    user_group.set_header_suffix(Some(&add));
    let system_group = adw::PreferencesGroup::builder()
        .title("Installed by the System")
        .description("Turning one off saves an override with Hidden=true in your folder")
        .build();
    page.add(&user_group);
    page.add(&system_group);

    let state = Rc::new(State {
        ctx: ctx.clone(),
        user_group,
        system_group,
        rows: RefCell::default(),
        pending: RefCell::default(),
        generation: Cell::new(0),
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
    // Re-read whenever the page is shown; the handler owns the state.
    page.connect_map(move |_| state.refresh());
    page.upcast()
}

impl State {
    fn refresh(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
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
                if let (Some(state), Ok(entries)) = (weak.upgrade(), result)
                    && state.generation.get() == generation
                {
                    state.render(entries);
                }
            },
        );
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
        self.rows.replace(rows);
    }

    fn row(self: &Rc<Self>, entry: Entry) -> adw::ActionRow {
        let subtitle = match (&entry.skip, entry.comment.is_empty()) {
            (Some(reason), _) => reason.clone(),
            (None, false) => entry.comment.clone(),
            (None, true) => entry.id.clone(),
        };
        let row = adw::ActionRow::builder()
            .title(&entry.name)
            .subtitle(&subtitle)
            .use_markup(false)
            .subtitle_lines(2)
            .build();
        let path = entry.user.as_ref().or(entry.system.as_ref());
        if let Some(path) = path {
            row.set_tooltip_text(Some(&system::display_path(path)));
        }
        row.set_sensitive(!self.pending.borrow().contains(&entry.id));
        row.add_prefix(&icon_image(&entry.icon));
        if entry.system.is_none() {
            let remove = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text("Remove")
                .valign(gtk::Align::Center)
                .build();
            remove.add_css_class("flat");
            remove.update_property(&[gtk::accessible::Property::Label(&format!(
                "Remove {}",
                entry.name
            ))]);
            let state = Rc::downgrade(self);
            let entry = entry.clone();
            let weak_row = row.downgrade();
            remove.connect_clicked(move |button| {
                let Some(state) = state.upgrade() else { return };
                let body = format!(
                    "{} no longer starts at login. Its file in your autostart folder is deleted.",
                    entry.name
                );
                let entry = entry.clone();
                let state = Rc::downgrade(&state);
                let weak_row = weak_row.clone();
                ui::confirm(button, "Remove startup app?", &body, "Remove", move || {
                    if let Some(state) = state.upgrade() {
                        state.change(&entry, weak_row.upgrade(), autostart::remove);
                    }
                });
            });
            row.add_suffix(&remove);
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
            row.set_sensitive(false);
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
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search apps")
            .hexpand(true)
            .build();
        search.update_property(&[gtk::accessible::Property::Label("Search apps")]);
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
                        .map(|added| (app.name, added.skip))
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
