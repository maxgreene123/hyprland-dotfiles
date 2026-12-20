//! Default Apps: which app opens links, folders and files. The five roles
//! (browser, email, file manager, PDF, text editor) on top, then every
//! registered file type with a search. Port of the "Default apps" and
//! "File types" tabs of the old Quickshell SettingsPage.qml; the GIO side
//! is in `defaults.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib, pango};

use super::{Ctx, Page};
use crate::defaults::{self, AppRecord, Details, FileType};
use crate::task::{self, Debounce};
use crate::ui;

pub const PAGE: Page = Page {
    id: "apps",
    title: "Default Apps",
    icon: "application-x-executable-symbolic",
    keywords: &[
        "browser",
        "file types",
        "mime",
        "open with",
        "email",
        "pdf",
        "editor",
        "file manager",
    ],
    build,
};

/// File types listed at once; "Show more" adds this many.
const TYPE_PAGE: usize = 50;
const FALLBACK_ICON: &str = "application-x-executable-symbolic";

/// A combo row choosing the default app for a set of types.
struct Chooser {
    ctx: Rc<Ctx>,
    types: Vec<String>,
    row: adw::ComboRow,
    store: gio::ListStore,
    details: RefCell<Option<Details>>,
    /// Set while the model or selection is changed from code.
    updating: Cell<bool>,
    /// A `set` is running; refreshes wait for its result.
    busy: Cell<bool>,
}

/// Icon and name for an app in the combo rows.
fn app_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let image = gtk::Image::from_icon_name(FALLBACK_ICON);
        let label = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        let content = gtk::Box::builder().spacing(8).build();
        content.append(&image);
        content.append(&label);
        item.set_child(Some(&content));
    });
    factory.connect_bind(|_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(app) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let app = app.borrow::<AppRecord>();
        let Some(image) = item
            .child()
            .and_then(|c| c.first_child())
            .and_downcast::<gtk::Image>()
        else {
            return;
        };
        if let Some(label) = image.next_sibling().and_downcast::<gtk::Label>() {
            label.set_label(&app.name);
        }
        match gio::Icon::for_string(&app.icon) {
            Ok(icon) if !app.icon.is_empty() => image.set_from_gicon(&icon),
            _ => image.set_icon_name(Some(FALLBACK_ICON)),
        }
    });
    factory
}

impl Chooser {
    fn new(ctx: &Rc<Ctx>, title: &str, types: Vec<String>) -> Rc<Self> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let row = adw::ComboRow::builder()
            .title(title)
            .use_markup(false)
            .model(&store)
            .factory(&app_factory())
            .sensitive(false)
            .subtitle("Loading…")
            .build();
        row.set_tooltip_text(Some(&types.join("\n")));
        let chooser = Rc::new(Chooser {
            ctx: ctx.clone(),
            types,
            row: row.clone(),
            store,
            details: RefCell::default(),
            updating: Cell::new(false),
            busy: Cell::new(false),
        });
        let weak = Rc::downgrade(&chooser);
        row.connect_selected_notify(move |_| {
            if let Some(chooser) = weak.upgrade() {
                chooser.picked();
            }
        });
        chooser
    }

    /// Reads the defaults and candidates off the main thread.
    fn load(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let types = self.types.clone();
        let weak = Rc::downgrade(self);
        task::read(
            move || defaults::get(&types),
            move |result| {
                let Some(chooser) = weak.upgrade() else {
                    return;
                };
                if chooser.busy.get() {
                    return; // a change started meanwhile; its result wins
                }
                match result {
                    Ok(details) => chooser.show(details),
                    Err(err) => chooser.row.set_subtitle(&err),
                }
            },
        );
    }

    fn show(&self, details: Details) {
        self.updating.set(true);
        let mut items: Vec<AppRecord> = Vec::new();
        if details.selected().is_none() && !details.apps.is_empty() {
            // The combo always shows an item, so say plainly that none is set.
            items.push(AppRecord {
                id: String::new(),
                name: "Not set".into(),
                icon: String::new(),
            });
        }
        items.extend(details.apps.iter().cloned());
        let objects: Vec<glib::BoxedAnyObject> = items
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        self.store.splice(0, self.store.n_items(), &objects);
        let selected = details
            .selected()
            .and_then(|current| items.iter().position(|a| a.id == current.id))
            .unwrap_or(0);
        self.row.set_selected(selected as u32);
        self.updating.set(false);

        if details.apps.is_empty() {
            self.row
                .set_subtitle("No compatible applications installed.");
            self.row.set_sensitive(false);
        } else {
            let names = details.current_names().join(", ");
            self.row.set_subtitle(&format!("Current: {names}"));
            self.row.set_sensitive(true);
        }
        self.details.replace(Some(details));
    }

    fn picked(self: &Rc<Self>) {
        if self.updating.get() || self.busy.get() {
            return;
        }
        let Some(item) = self
            .row
            .selected_item()
            .and_downcast::<glib::BoxedAnyObject>()
        else {
            return;
        };
        let chosen = item.borrow::<AppRecord>().clone();
        let unchanged = self
            .details
            .borrow()
            .as_ref()
            .is_some_and(|d| d.is_default_everywhere(&chosen.id));
        if chosen.id.is_empty() || unchanged {
            return;
        }
        self.busy.set(true);
        self.row.set_sensitive(false);
        self.row.set_subtitle("Saving…");
        let types = self.types.clone();
        let id = chosen.id.clone();
        let weak = Rc::downgrade(self);
        // `task::run`: closing the window does not cut off the check and
        // rollback.
        task::run(
            move || defaults::set(&types, &id),
            move |result| {
                let Some(chooser) = weak.upgrade() else {
                    return;
                };
                chooser.busy.set(false);
                match result {
                    Ok(details) => {
                        chooser.show(details);
                        chooser
                            .ctx
                            .toast(&format!("Default saved: {}", chosen.name));
                    }
                    Err(err) => {
                        chooser.ctx.error(&err);
                        // Put the previous choice back, then re-read what is
                        // actually set after the rollback.
                        let old = chooser.details.borrow_mut().take();
                        if let Some(old) = old {
                            chooser.show(old);
                        }
                        chooser.load();
                    }
                }
            },
        );
    }
}

struct State {
    ctx: Rc<Ctx>,
    roles: Vec<Rc<Chooser>>,
    /// Choosers inside expanded file type rows that are currently listed.
    type_choosers: RefCell<Vec<Rc<Chooser>>>,
    types: RefCell<Option<Vec<FileType>>>,
    types_group: adw::PreferencesGroup,
    type_rows: RefCell<Vec<gtk::Widget>>,
    search: gtk::SearchEntry,
    limit: Cell<usize>,
    _monitor: gio::AppInfoMonitor,
    debounce: Debounce,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();

    let roles_group = adw::PreferencesGroup::builder()
        .title("Default Apps")
        .description(
            "Choose which apps open links, folders and files. \
             The browser, file manager and editor keybinds follow these choices.",
        )
        .build();
    let roles: Vec<Rc<Chooser>> = defaults::ROLES
        .iter()
        .map(|role| {
            let types = role.types.iter().map(|t| (*t).to_owned()).collect();
            let chooser = Chooser::new(ctx, role.name, types);
            roles_group.add(&chooser.row);
            chooser
        })
        .collect();
    page.add(&roles_group);

    let types_group = adw::PreferencesGroup::builder()
        .title("File Types")
        .description("Loading file types…")
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Extension or file type…")
        .valign(gtk::Align::Center)
        .width_chars(24)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search file types")]);
    types_group.set_header_suffix(Some(&search));
    page.add(&types_group);

    let monitor = gio::AppInfoMonitor::get();
    let state = Rc::new(State {
        ctx: ctx.clone(),
        roles,
        type_choosers: RefCell::default(),
        types: RefCell::default(),
        types_group,
        type_rows: RefCell::default(),
        search: search.clone(),
        limit: Cell::new(TYPE_PAGE),
        _monitor: monitor.clone(),
        debounce: Debounce::default(),
    });
    for chooser in &state.roles {
        chooser.load();
    }
    {
        // Installing or removing apps (or another tool changing defaults)
        // fires several changes in a row.
        let weak = Rc::downgrade(&state);
        monitor.connect_changed(move |_| {
            let Some(state) = weak.upgrade() else { return };
            let again = Rc::downgrade(&state);
            state
                .debounce
                .schedule(Duration::from_millis(500), move || {
                    if let Some(state) = again.upgrade() {
                        state.reload_choosers();
                    }
                });
        });
    }
    state.load_types();
    {
        // Weak: the state holds the search entry.
        let state = Rc::downgrade(&state);
        search.connect_search_changed(move |_| {
            if let Some(state) = state.upgrade() {
                state.limit.set(TYPE_PAGE);
                state.render_types();
            }
        });
    }
    ui::own(&page, state);
    page.upcast()
}

impl State {
    fn reload_choosers(&self) {
        for chooser in self.roles.iter().chain(self.type_choosers.borrow().iter()) {
            chooser.load();
        }
    }

    fn load_types(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let types = gio::spawn_blocking(defaults::types)
                .await
                .unwrap_or_default();
            let Some(state) = weak.upgrade() else { return };
            if types.is_empty() {
                state
                    .types_group
                    .set_description(Some("No registered file types found."));
            }
            state.types.replace(Some(types));
            state.render_types();
        });
    }

    fn render_types(self: &Rc<Self>) {
        for row in self.type_rows.take() {
            self.types_group.remove(&row);
        }
        self.type_choosers.borrow_mut().clear();
        let types = self.types.borrow();
        let Some(types) = types.as_ref() else { return };
        if types.is_empty() {
            return;
        }
        let query = self.search.text().to_string();
        let matches: Vec<&FileType> = types.iter().filter(|t| t.matches(&query)).collect();
        let description = if query.trim().is_empty() {
            format!("{} file types", types.len())
        } else {
            format!("{} of {} file types match", matches.len(), types.len())
        };
        self.types_group
            .set_description(Some(&glib::markup_escape_text(&description)));

        let mut rows: Vec<gtk::Widget> = Vec::new();
        if matches.is_empty() {
            let row = adw::ActionRow::builder()
                .title("No file types match")
                .sensitive(false)
                .build();
            rows.push(row.upcast());
        }
        let limit = self.limit.get();
        for file_type in matches.iter().take(limit) {
            rows.push(self.type_row(file_type).upcast());
        }
        if matches.len() > limit {
            let more = adw::ButtonRow::builder()
                .title(format!("Show more ({} not shown)", matches.len() - limit))
                .build();
            let weak = Rc::downgrade(self);
            more.connect_activated(move |_| {
                if let Some(state) = weak.upgrade() {
                    state.limit.set(state.limit.get() + TYPE_PAGE);
                    state.render_types();
                }
            });
            rows.push(more.upcast());
        }
        for row in &rows {
            self.types_group.add(row);
        }
        self.type_rows.replace(rows);
    }

    /// An expander per type; its chooser is created on first expansion.
    fn type_row(self: &Rc<Self>, file_type: &FileType) -> adw::ExpanderRow {
        let subtitle = if file_type.extensions.is_empty() {
            file_type.mime.clone()
        } else {
            format!("{} · {}", file_type.mime, file_type.extensions)
        };
        let row = adw::ExpanderRow::builder()
            .title(&file_type.name)
            .subtitle(subtitle)
            .use_markup(false)
            .build();
        let mime = file_type.mime.clone();
        let weak = Rc::downgrade(self);
        let created = Cell::new(false);
        row.connect_expanded_notify(move |row| {
            if !row.is_expanded() || created.replace(true) {
                return;
            }
            let Some(state) = weak.upgrade() else { return };
            let chooser = Chooser::new(&state.ctx, "Open with", vec![mime.clone()]);
            row.add_row(&chooser.row);
            chooser.load();
            state.type_choosers.borrow_mut().push(chooser);
        });
        row
    }
}
