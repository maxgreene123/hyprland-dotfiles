//! Default Apps: which app opens links, folders and files. The roles
//! (browser, image viewer, archives, ...) on top, then every registered file
//! type with a search. The GIO side is in `defaults.rs`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib, pango};

use super::{Ctx, Page};
use crate::defaults::{self, AppRecord, Details, FileType, Rule};
use crate::task::{self, Debounce};
use crate::ui;

pub const PAGE: Page = Page {
    id: "apps",
    title: "Default Apps",
    icon: "application-x-executable-symbolic",
    keywords: &[
        "default applications",
        "web browser",
        "links",
        "file types",
        "file associations",
        "extensions",
        "mime",
        "open files with",
        "email",
        "mail client",
        "calendar",
        "torrents",
        "magnet",
        "file manager",
        "folders",
        "archives",
        "zip",
        "disk images",
        "iso",
        "image viewer",
        "photos",
        "pictures",
        "jpg",
        "png",
        "video player",
        "movies",
        "mp4",
        "mkv",
        "music player",
        "audio",
        "mp3",
        "pdf",
        "word",
        "documents",
        "office",
        "spreadsheets",
        "excel",
        "csv",
        "presentations",
        "powerpoint",
        "e-books",
        "epub",
        "text editor",
        "markdown",
        "source code",
    ],
    build,
};

/// File types listed at once; "Show more" adds this many.
const TYPE_PAGE: usize = 50;

/// What the name of a chosen app gets of its row at least, in pixels: a longer
/// one takes more lines. The narrowest window has as much for the title.
const NAME_WIDTH: i32 = 110;

/// A combo row choosing the default app for a set of types.
struct Chooser {
    ctx: Rc<Ctx>,
    page: Weak<State>,
    types: Vec<String>,
    rule: Rule,
    row: adw::ComboRow,
    store: gio::ListStore,
    details: RefCell<Option<Details>>,
    /// Set while the model or selection is changed from code.
    updating: Cell<bool>,
    /// A `set` is running; refreshes wait for its result.
    busy: Cell<bool>,
}

/// Icon and name for an app: in the list of a combo row, or `in_row`, where a
/// long name takes more lines beside the title in a narrow window.
fn app_factory(in_row: bool) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let image = gtk::Image::from_icon_name(ui::APP_ICON);
        let label = gtk::Label::builder().xalign(0.0).build();
        if in_row {
            label.set_wrap(true);
            label.set_wrap_mode(pango::WrapMode::WordChar);
            label.set_natural_wrap_mode(gtk::NaturalWrapMode::None);
        } else {
            label.set_ellipsize(pango::EllipsizeMode::End);
        }
        let content = gtk::Box::builder().spacing(8).build();
        content.append(&image);
        content.append(&label);
        item.set_child(Some(&content));
    });
    factory.connect_bind(move |_, item| {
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
            if in_row {
                let (width, _) = label.create_pango_layout(Some(&app.name)).pixel_size();
                label.set_width_request(width.min(NAME_WIDTH));
            }
        }
        ui::set_app_icon(&image, &app.icon);
    });
    factory
}

impl Chooser {
    fn new(
        ctx: &Rc<Ctx>,
        page: &Weak<State>,
        title: &str,
        types: Vec<String>,
        rule: Rule,
    ) -> Rc<Self> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let row = adw::ComboRow::builder()
            .title(title)
            .use_markup(false)
            .model(&store)
            .factory(&app_factory(true))
            .list_factory(&app_factory(false))
            .sensitive(false)
            .subtitle("Loading…")
            .build();
        row.set_tooltip_text(Some(&types.join("\n")));
        let chooser = Rc::new(Chooser {
            ctx: ctx.clone(),
            page: page.clone(),
            types,
            rule,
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
        let rule = self.rule;
        let weak = Rc::downgrade(self);
        task::read(
            move || defaults::get(&types, rule),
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
        let selected = details.selected.as_ref().filter(|_| details.settled);
        if selected.is_none() && !details.apps.is_empty() {
            // The combo always shows an item, and reports only a new one: it
            // must not show an app that is still to get some of the types.
            let several = details.selected.is_some();
            items.push(AppRecord {
                id: String::new(),
                name: if several { "Several apps" } else { "Not set" }.into(),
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
        let selected = selected
            .and_then(|current| items.iter().position(|a| a.id == current.id))
            .unwrap_or(0);
        self.row.set_selected(selected as u32);
        self.updating.set(false);

        if details.apps.is_empty() {
            self.row
                .set_subtitle("No compatible applications installed.");
            self.row.set_sensitive(false);
        } else {
            let names = details.names.join(", ");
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
        let unchanged = self.details.borrow().as_ref().is_some_and(|d| {
            d.settled && d.selected.as_ref().is_some_and(|app| app.id == chosen.id)
        });
        if chosen.id.is_empty() || unchanged {
            return;
        }
        self.busy.set(true);
        let focused = ui::has_focus_within(&self.row);
        self.row.set_sensitive(false);
        self.row.set_subtitle("Saving…");
        let types = self.types.clone();
        let rule = self.rule;
        let id = chosen.id.clone();
        // The search can remove the row meanwhile: the result still shows.
        let ctx = self.ctx.clone();
        let page = self.page.clone();
        let weak = Rc::downgrade(self);
        // `task::run`: closing the window does not cut off the check and
        // rollback.
        task::run(
            move || defaults::set(&types, rule, &id),
            move |result| {
                match &result {
                    Ok(_) => ctx.toast(&format!("Default saved: {}", chosen.name)),
                    Err(err) => ctx.error(err),
                }
                // A role and a file type can be the same type. GIO does not
                // report changes made in this process.
                if let Some(page) = page.upgrade() {
                    page.reload_choosers();
                }
                let Some(chooser) = weak.upgrade() else {
                    return;
                };
                chooser.busy.set(false);
                match result {
                    Ok(details) => chooser.show(details),
                    Err(_) => {
                        // Put the previous choice back, then re-read what is
                        // actually set after the rollback.
                        let old = chooser.details.borrow_mut().take();
                        if let Some(old) = old {
                            chooser.show(old);
                        }
                        chooser.load();
                    }
                }
                if focused {
                    ui::focus_again(&chooser.row);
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
    type_reads: ui::Reads,
    types_group: adw::PreferencesGroup,
    type_rows: RefCell<Vec<gtk::Widget>>,
    /// File types to list at most.
    shown: Cell<usize>,
    search: gtk::SearchEntry,
    _monitor: gio::AppInfoMonitor,
    debounce: Debounce,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();

    let role_groups = defaults::ROLES.map(|(title, roles)| {
        let group = adw::PreferencesGroup::builder().title(title).build();
        page.add(&group);
        (group, roles)
    });
    role_groups[0].0.set_description(Some(
        "Choose which apps open links, folders and files. \
         The browser, file manager and editor keybinds follow these choices.",
    ));

    let types_group = adw::PreferencesGroup::builder()
        .title("File Types")
        .description("Loading file types…")
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Extension or file type…")
        .valign(gtk::Align::Center)
        .width_chars(8) // in the narrowest window, for the title
        .max_width_chars(24)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search file types")]);
    ui::clear_on_escape(&search);
    types_group.set_header_suffix(Some(&search));
    page.add(&types_group);

    let monitor = gio::AppInfoMonitor::get();
    let state = Rc::new_cyclic(|weak| State {
        ctx: ctx.clone(),
        roles: role_groups
            .iter()
            .flat_map(|(group, roles)| roles.iter().map(move |role| (group, role)))
            .map(|(group, role)| {
                let types = role.types.iter().map(|t| (*t).to_owned()).collect();
                let chooser = Chooser::new(ctx, weak, role.name, types, role.rule);
                group.add(&chooser.row);
                chooser
            })
            .collect(),
        type_choosers: RefCell::default(),
        types: RefCell::default(),
        type_reads: ui::Reads::default(),
        types_group,
        type_rows: RefCell::default(),
        shown: Cell::new(TYPE_PAGE),
        search: search.clone(),
        _monitor: monitor.clone(),
        debounce: Debounce::default(),
    });
    for chooser in &state.roles {
        chooser.load();
    }
    {
        // Installing or removing apps (or another tool changing defaults)
        // fires several changes in a row. An app can bring file types.
        let weak = Rc::downgrade(&state);
        monitor.connect_changed(move |_| {
            let Some(state) = weak.upgrade() else { return };
            let again = Rc::downgrade(&state);
            state
                .debounce
                .schedule(Duration::from_millis(500), move || {
                    if let Some(state) = again.upgrade() {
                        state.reload_choosers();
                        state.load_types();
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
                state.shown.set(TYPE_PAGE);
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
        let read = self.type_reads.start();
        task::read(
            || Ok(defaults::types()),
            move |types| {
                let types = types.unwrap_or_default();
                let Some(state) = weak.upgrade() else { return };
                if !state.type_reads.is_newest(read)
                    || state.types.borrow().as_ref() == Some(&types)
                {
                    return;
                }
                if types.is_empty() {
                    state
                        .types_group
                        .set_description(Some("No registered file types found."));
                }
                state.types.replace(Some(types));
                let in_rows = |row: &gtk::Widget| row.is_focus() || row.focus_child().is_some();
                let focused = state.type_rows.borrow().iter().any(in_rows);
                let page = state
                    .types_group
                    .ancestor(adw::PreferencesPage::static_type());
                match page.and_downcast::<adw::PreferencesPage>() {
                    Some(page) if focused => ui::keep_place(&page, || state.render_types()),
                    _ => state.render_types(),
                }
            },
        );
    }

    /// Lists the types the search finds. Those listed before keep their
    /// row, expanded or not.
    fn render_types(self: &Rc<Self>) {
        let mut old = HashMap::new();
        for row in self.type_rows.take() {
            self.types_group.remove(&row);
            if let Ok(row) = row.downcast::<adw::ExpanderRow>() {
                old.insert(row.widget_name().to_string(), row);
            }
        }
        self.list_types(old);
        // Of the rows that are gone.
        let listed = |chooser: &Rc<Chooser>| chooser.row.is_ancestor(&self.types_group);
        self.type_choosers.borrow_mut().retain(listed);
    }

    fn list_types(self: &Rc<Self>, old: HashMap<String, adw::ExpanderRow>) {
        let types = self.types.borrow();
        let Some(types) = types.as_ref() else { return };
        if types.is_empty() {
            return;
        }
        let matches = self.matching(types);
        let description = if self.search.text().trim().is_empty() {
            format!("{} file types", types.len())
        } else {
            format!("{} of {} file types match", matches.len(), types.len())
        };
        self.types_group
            .set_description(Some(&glib::markup_escape_text(&description)));

        if matches.is_empty() {
            let row = adw::ActionRow::builder()
                .title("No file types match")
                .sensitive(false)
                .build();
            self.types_group.add(&row);
            self.type_rows.borrow_mut().push(row.upcast());
        }
        self.add_type_rows(&matches, 0, old);
    }

    /// The file types the search finds.
    fn matching<'a>(&self, types: &'a [FileType]) -> Vec<&'a FileType> {
        let query = self.search.text();
        types.iter().filter(|t| t.matches(&query)).collect()
    }

    /// Lists the matches from the `start`th on, and a row for more; `old`
    /// has rows to use again, by MIME type.
    fn add_type_rows(
        self: &Rc<Self>,
        matches: &[&FileType],
        start: usize,
        mut old: HashMap<String, adw::ExpanderRow>,
    ) {
        let mut rows = self.type_rows.borrow_mut();
        let mut add = |row: gtk::Widget| {
            self.types_group.add(&row);
            rows.push(row);
        };
        let shown = self.shown.get();
        for file_type in matches.iter().take(shown).skip(start) {
            let row = old.remove(&file_type.mime);
            let row = row.unwrap_or_else(|| self.type_row(&file_type.mime));
            // As `ui::set_plain_text`, which is for action rows.
            row.set_title(&file_type.name);
            row.set_subtitle(&if file_type.extensions.is_empty() {
                file_type.mime.clone()
            } else {
                format!("{} · {}", file_type.mime, file_type.extensions)
            });
            add(row.upcast());
        }
        if matches.len() > shown {
            let more = adw::ButtonRow::builder()
                .title(format!("Show more ({} not shown)", matches.len() - shown))
                .build();
            let weak = Rc::downgrade(self);
            more.connect_activated(move |more| {
                if let Some(state) = weak.upgrade() {
                    state.show_more(more);
                }
            });
            add(more.upcast());
        }
    }

    /// Puts `TYPE_PAGE` more matches in place of the `more` row. The rows
    /// above stay as they are, expanded ones too.
    fn show_more(self: &Rc<Self>, more: &adw::ButtonRow) {
        let types = self.types.borrow();
        let Some(types) = types.as_ref() else { return };
        self.type_rows.borrow_mut().pop(); // `more`, always the last
        let start = self.shown.get();
        self.shown.set(start + TYPE_PAGE);
        self.add_type_rows(&self.matching(types), start, HashMap::new());
        // Or GTK moves the focus, and the view, to a row far above.
        if let Some(next) = more.next_sibling() {
            ui::focus_new(&next);
        }
        self.types_group.remove(more);
    }

    /// An expander per type; its chooser is created on first expansion.
    fn type_row(self: &Rc<Self>, mime: &str) -> adw::ExpanderRow {
        let row = adw::ExpanderRow::builder()
            .use_markup(false)
            .name(mime)
            .build();
        let mime = mime.to_owned();
        let weak = Rc::downgrade(self);
        let created = Cell::new(false);
        row.connect_expanded_notify(move |row| {
            if !row.is_expanded() || created.replace(true) {
                return;
            }
            let Some(state) = weak.upgrade() else { return };
            let types = vec![mime.clone()];
            let chooser = Chooser::new(&state.ctx, &weak, "Open with", types, Rule::All);
            row.add_row(&chooser.row);
            chooser.load();
            state.type_choosers.borrow_mut().push(chooser);
        });
        row
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gtk::prelude::GtkWindowExt;

    use super::super::testing::{self, find, row, wait};
    use super::*;
    use crate::system;

    /// Registers a file type, as an app's package does.
    fn register(data: &Path, name: &str) {
        let folder = data.join("mime/application");
        std::fs::create_dir_all(&folder).unwrap();
        let xml = format!(
            "<?xml version=\"1.0\"?>\n\
             <mime-type xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\" \
             type=\"application/x-zz-{name}\"><comment>Zz {name}</comment></mime-type>\n"
        );
        std::fs::write(folder.join(format!("x-zz-{name}.xml")), xml).unwrap();
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec=sh\n\
             MimeType=application/x-zz-{name};\n"
        );
        std::fs::create_dir_all(data.join("applications")).unwrap();
        std::fs::write(data.join(format!("applications/{name}.desktop")), text).unwrap();
    }

    /// An app that is installed or removed while the page is open changes
    /// the list of file types; the search, an expanded row and the focus stay.
    #[test]
    fn file_types_follow_installed_apps() {
        let dir = system::scratch_dir("apps-types");
        register(&dir.join("data"), "beta");
        system::gtk_child("pages::apps::tests::child_types", &dir);
    }

    /// The row is locked while the choice is saved, which drops the focus.
    #[test]
    fn a_chosen_app_keeps_the_focus() {
        let dir = system::scratch_dir("apps-focus");
        register(&dir.join("data"), "beta");
        let applications = dir.join("data/applications");
        let text = std::fs::read_to_string(applications.join("beta.desktop")).unwrap();
        let text = text.replace("Name=beta", "Name=gamma");
        std::fs::write(applications.join("gamma.desktop"), text).unwrap();
        let cache = "[MIME Cache]\napplication/x-zz-beta=beta.desktop;gamma.desktop;\n";
        std::fs::write(applications.join("mimeinfo.cache"), cache).unwrap();
        system::gtk_child("pages::apps::tests::child_focus", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_chosen_app_keeps_the_focus"]
    fn child_focus() {
        let page = build(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        let types = || find::<adw::ExpanderRow>(&page);
        assert!(wait(|| types().len() == TYPE_PAGE));
        type_search(&page).set_text("zz-");
        assert!(wait(|| types().len() == 1));
        types()[0].set_expanded(true);
        let chooser = || find::<adw::ComboRow>(&types()[0]).pop();
        assert!(wait(|| chooser().is_some_and(|row| row.is_sensitive())));
        let chooser = chooser().unwrap();
        chooser.grab_focus();
        let other = 1 - chooser.selected();
        chooser.set_selected(other);
        assert!(!chooser.is_sensitive());
        assert!(wait(|| chooser.is_sensitive()));
        assert_eq!(chooser.selected(), other);
        let focus = GtkWindowExt::focus(&window);
        assert_eq!(focus.as_ref(), Some(chooser.upcast_ref()));
    }

    /// In the narrowest window, 360 px, the search leaves room for the title.
    #[test]
    fn the_file_type_search_leaves_room_for_the_title() {
        let dir = system::scratch_dir("apps-narrow");
        system::gtk_child("pages::apps::tests::child_narrow", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_file_type_search_leaves_room_for_the_title"]
    fn child_narrow() {
        let page = build(&testing::ctx());
        let mut labels = find::<gtk::Label>(&page).into_iter();
        let title = labels.find(|label| label.label() == "File Types").unwrap();
        let (_, title, ..) = title.measure(gtk::Orientation::Horizontal, -1);
        let (search, ..) = type_search(&page).measure(gtk::Orientation::Horizontal, -1);
        // 12 px of margin on either side of the page.
        assert!(title + search < 336, "{title} + {search}");
    }

    /// The combo rows have search entries too.
    fn type_search(page: &gtk::Widget) -> gtk::SearchEntry {
        let mut searches = find::<gtk::SearchEntry>(page).into_iter();
        let search = searches.find(|s| s.placeholder_text().is_some_and(|t| t.contains("type")));
        search.unwrap()
    }

    #[test]
    #[ignore = "run in a child process by file_types_follow_installed_apps"]
    fn child_types() {
        let page = build(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        let listed = || {
            let rows = find::<adw::ExpanderRow>(&page).into_iter();
            rows.map(|row| row.title().to_string()).collect::<Vec<_>>()
        };
        assert!(wait(|| listed().len() == TYPE_PAGE));
        type_search(&page).set_text("zz-");
        assert!(wait(|| listed() == ["Zz beta"]), "{:?}", listed());
        let beta: adw::ExpanderRow = row(&page, "Zz beta");
        beta.set_expanded(true);
        beta.grab_focus();
        let focus = GtkWindowExt::focus(&window).unwrap();
        assert!(focus.is_ancestor(&beta));

        let data = std::env::var("XDG_DATA_HOME").unwrap();
        register(Path::new(&data), "alpha");
        assert!(
            wait(|| listed() == ["Zz alpha", "Zz beta"]),
            "{:?}",
            listed()
        );
        assert_eq!(row::<adw::ExpanderRow>(&page, "Zz beta"), beta);
        assert!(beta.is_expanded());
        assert_eq!(GtkWindowExt::focus(&window), Some(focus));

        std::fs::remove_file(format!("{data}/mime/application/x-zz-alpha.xml")).unwrap();
        std::fs::remove_file(format!("{data}/applications/alpha.desktop")).unwrap();
        assert!(wait(|| listed() == ["Zz beta"]), "{:?}", listed());

        // Escape clears the search.
        type_search(&page).emit_by_name::<()>("stop-search", &[]);
        assert!(wait(|| listed().len() == TYPE_PAGE));
    }
}
