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
                    // New items take the focus from a list that is open: the
                    // next key does nothing.
                    Ok(details) if chooser.details.borrow().as_ref() == Some(&details) => {}
                    Ok(details) => chooser.show(details),
                    Err(err) => {
                        chooser.details.take();
                        chooser.row.set_subtitle(&err);
                    }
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
    use std::collections::BTreeMap;
    use std::path::Path;

    use gtk::gdk;
    use gtk::prelude::GtkWindowExt;

    use super::super::screen::{self, Screen, Shown};
    use super::super::testing::{self, find, row, settle, wait};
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

    /// 60 characters.
    const LONG: &str = "An app with a name of sixty characters that goes on and on 1";

    /// A child of its own with the page on a private screen.
    fn on_screen(name: &str) {
        let dir = system::scratch_dir(&format!("apps-{name}"));
        screen::commands(&dir);
        system::gtk_child(&format!("pages::apps::tests::child_{name}"), &dir);
    }

    /// Shows the page, with what each role has.
    fn open(screen: &Screen, width: i32) -> Shown {
        let shown = screen.open("apps", width);
        let loaded = |row: adw::ComboRow| row.subtitle().is_some_and(|text| text != "Loading…");
        for role in roles() {
            assert!(
                wait(|| loaded(row(&shown.page, role.name))),
                "{}",
                role.name
            );
        }
        shown
    }

    fn roles() -> impl Iterator<Item = &'static defaults::Role> {
        defaults::ROLES.iter().flat_map(|(_, roles)| roles.iter())
    }

    /// The app that `row` shows, and what stands under its title.
    fn chosen(row: &adw::ComboRow) -> (String, String) {
        let item = row.selected_item().and_downcast::<glib::BoxedAnyObject>();
        let name = item.map(|item| item.borrow::<AppRecord>().name.clone());
        let current = row.subtitle().unwrap();
        let current = current.strip_prefix("Current: ").unwrap_or(&current);
        (name.unwrap_or_default(), current.to_owned())
    }

    fn list_path() -> std::path::PathBuf {
        system::hypr_dir().parent().unwrap().join("mimeapps.list")
    }

    /// The default app of each type in mimeapps.list.
    fn saved() -> BTreeMap<String, String> {
        let text = std::fs::read_to_string(list_path()).unwrap_or_default();
        let lines = text
            .lines()
            .skip_while(|line| *line != "[Default Applications]")
            .skip(1);
        let entries = lines.take_while(|line| !line.starts_with('['));
        let entries = entries.filter_map(|line| line.split_once('='));
        let id = |ids: &str| ids.trim_end_matches(';').to_owned();
        entries
            .map(|(mime, ids)| (mime.to_owned(), id(ids)))
            .collect()
    }

    /// Picks the app called `name` in the list of `row`, by keyboard.
    fn pick(screen: &Screen, row: &adw::ComboRow, name: &str) {
        let items = row.model().unwrap();
        let mut items = items.iter::<glib::BoxedAnyObject>().map(Result::unwrap);
        let index = items
            .position(|item| item.borrow::<AppRecord>().name == name)
            .expect(name);
        screen.open_list(row);
        screen.key(gdk::Key::Home);
        (0..index).for_each(|_| screen.key(gdk::Key::Down));
        screen.key(gdk::Key::Return);
    }

    /// Every role: an app that opens all of its types gets all of them, one
    /// that opens only the first gets what its rule says, and the types of
    /// other roles keep their app.
    #[test]
    fn a_role_sets_its_types_and_no_other() {
        on_screen("roles_even");
    }

    /// The other half of them, at the same time.
    #[test]
    fn each_other_role_does_so_too() {
        on_screen("roles_odd");
    }

    #[test]
    #[ignore = "run in a child process by a_role_sets_its_types_and_no_other"]
    fn child_roles_even() {
        roles_from(0);
    }

    #[test]
    #[ignore = "run in a child process by each_other_role_does_so_too"]
    fn child_roles_odd() {
        roles_from(1);
    }

    fn roles_from(start: usize) {
        screen::own_apps_only();
        let all: Vec<&str> = roles().flat_map(|role| role.types).copied().collect();
        let first: Vec<&str> = roles().map(|role| role.types[0]).collect();
        screen::install(&[("first", "First only", &first), ("all", "All of it", &all)]);
        let mut expected =
            BTreeMap::from([("x-scheme-handler/other".into(), "other.desktop".into())]);
        let text = "[Default Applications]\nx-scheme-handler/other=other.desktop\n";
        std::fs::write(list_path(), text).unwrap();
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = open(&screen, 800);
        for role in roles().skip(start).step_by(2) {
            let row: adw::ComboRow = row(&shown.page, role.name);
            let mut picks = [
                ("All of it", "all.desktop"),
                ("First only", "first.desktop"),
            ];
            if chosen(&row).0 == picks[0].0 {
                picks.reverse();
            }
            for (name, id) in picks {
                pick(&screen, &row, name);
                assert!(wait(|| row.is_sensitive()));
                shown.close_toast(&format!("Default saved: {name}"));
                let gets = |mime: &str| match role.rule {
                    _ if id == "all.desktop" || mime == role.types[0] => true,
                    Rule::All => true,
                    // Also under another name.
                    Rule::Listed => gio::content_type_equals(mime, role.types[0]),
                    Rule::Opens => {
                        mime.starts_with("text/") || gio::content_type_is_a(mime, "text/plain")
                    }
                };
                for mime in role.types.iter().filter(|mime| gets(mime)) {
                    expected.insert((*mime).into(), id.into());
                }
                assert_eq!(saved(), expected, "{}: {name}", role.name);
                assert_eq!(chosen(&row).0, name, "{}", role.name);
                assert_eq!(shown.focused(), role.name);
            }
        }
        assert_eq!(shown.toast(), None);
    }

    /// A choice that cannot be saved, one made while the page is left, and
    /// changes from outside.
    #[test]
    fn a_choice_that_fails_goes_back() {
        on_screen("changes");
    }

    #[test]
    #[ignore = "run in a child process by a_choice_that_fails_goes_back"]
    fn child_changes() {
        screen::own_apps_only();
        let web = ["x-scheme-handler/http", "x-scheme-handler/https"];
        screen::install(&[
            ("a", "Aa", &web),
            ("b", "Bb", &web),
            ("f", "Ff", &web),
            ("c", "Cc", &["image/png"]),
            ("d", "Dd", &["image/png", "image/gif"]),
        ]);
        let write = |text: &str| {
            std::fs::write(list_path(), format!("[Default Applications]\n{text}")).unwrap()
        };
        write("x-scheme-handler/http=a.desktop\nx-scheme-handler/https=b.desktop\n");
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = open(&screen, 800);
        let browser: adw::ComboRow = row(&shown.page, "Browser");
        // Two apps share the role; no app opens the rest of it.
        let several = || ("Several apps".into(), "Aa, Bb, Not set".into());
        assert_eq!(chosen(&browser), several());
        let email: adw::ComboRow = row(&shown.page, "Email");
        assert!(!email.is_sensitive());
        // "Several apps" is no choice.
        pick(&screen, &browser, "Several apps");
        assert_eq!((chosen(&browser), shown.toast()), (several(), None));

        // A line that GIO cannot read: nothing is lost, and that is said.
        let broken = "x-scheme-handler/http=a.desktop\ntext/html: b.desktop\n";
        write(broken);
        let one = || ("Several apps".into(), "Aa, Not set".into());
        assert!(wait(|| chosen(&browser) == one()), "{:?}", chosen(&browser));
        pick(&screen, &browser, "Bb");
        shown.close_toast("Not changed, since other associations would be lost: ");
        assert_eq!(
            (chosen(&browser), shown.focused().as_str()),
            (one(), "Browser")
        );
        assert!(
            std::fs::read_to_string(list_path())
                .unwrap()
                .ends_with(broken)
        );

        // Another tool sets the browser.
        write(
            "x-scheme-handler/http=b.desktop\nx-scheme-handler/https=b.desktop\ntext/html=b.desktop\napplication/xhtml+xml=b.desktop\n",
        );
        assert!(
            wait(|| chosen(&browser) == ("Bb".into(), "Bb".into())),
            "{:?}",
            chosen(&browser)
        );

        // Picked, clicked five times while that is saved, and left.
        pick(&screen, &browser, "Aa");
        for _ in 0..5 {
            screen.click(&browser);
        }
        screen.key(gdk::Key::Escape);
        pick(&screen, &browser, "Bb");
        shown.leave();
        shown.enter();
        assert!(wait(|| browser.is_sensitive()));
        assert_eq!(chosen(&browser), ("Bb".into(), "Bb".into()));
        let ids: Vec<_> = saved().into_values().collect();
        assert_eq!(ids, ["b.desktop"; 4]);
        shown.close_toast("Default saved: Bb");

        // A list that is open stays as it is when something else changes: a
        // key pressed right after its items are replaced does nothing.
        screen.open_list(&browser);
        let replaced = Rc::new(Cell::new(false));
        let seen = replaced.clone();
        let items = browser.model().unwrap();
        let watch = items.connect_items_changed(move |_, _, _, _| seen.set(true));
        screen.key(gdk::Key::End);
        let text = std::fs::read_to_string(list_path()).unwrap();
        std::fs::write(list_path(), text + "image/png=d.desktop\n").unwrap();
        let images: adw::ComboRow = row(&shown.page, "Image viewer");
        assert_ne!(chosen(&images).0, "Dd");
        assert!(wait(|| chosen(&images).0 == "Dd"), "{:?}", chosen(&images));
        settle(Duration::from_millis(200)); // the others, too
        assert!(!replaced.get());
        items.disconnect(watch);
        screen.key(gdk::Key::Return);
        shown.close_toast("Default saved: Ff");
        assert!(wait(|| chosen(&browser).0 == "Ff"));

        // An app removed, one installed.
        screen::install(&[("e", "Ee", &["x-scheme-handler/mailto"])]);
        assert!(wait(|| email.is_sensitive()));
        assert_eq!(chosen(&email), ("Ee".into(), "Ee".into()));
        assert!(wait(|| !browser.is_sensitive()));
    }

    /// With 150 apps, names of 60 characters and other scripts, all of the
    /// chosen name is there in the narrowest window.
    #[test]
    fn long_names_fit_the_narrowest_window() {
        on_screen("long");
    }

    #[test]
    #[ignore = "run in a child process by long_names_fit_the_narrowest_window"]
    fn child_long() {
        screen::own_apps_only();
        let many: Vec<_> = (0..150)
            .map(|n| (format!("n{n}"), format!("Number {n:03}")))
            .collect();
        let many = many
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str(), &["image/png", "text/plain"][..]));
        let mut apps = vec![
            ("a", "Files", &["inode/directory", "application/zip"][..]),
            (
                "b",
                "Disk Image Mounter",
                &["application/x-cd-image", "image/png"],
            ),
            ("c", "Some Web Browser", &["x-scheme-handler/http"]),
            ("d", LONG, &["image/png"]),
            ("e", "🎬 Filme", &["video/mp4"]),
            ("f", "נגן מוזיקה", &["audio/mpeg"]),
            (
                "g",
                "Anappwithanameofsixtycharactersthatgoesonandonwithoutaspace1",
                &["application/pdf"],
            ),
        ];
        apps.extend(many);
        screen::install(&apps);
        std::fs::write(list_path(), "[Default Applications]\nimage/png=d.desktop\n").unwrap();
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = open(&screen, 360);
        shown.assert_nothing_is_cut();
        let images: adw::ComboRow = row(&shown.page, "Image viewer");
        assert_eq!(chosen(&images).0, LONG);
        pick(&screen, &images, "Number 149");
        assert!(wait(|| images.is_sensitive()));
        shown.close_toast("Default saved: Number 149");
        assert_eq!(chosen(&images).0, "Number 149");
        shown.assert_nothing_is_cut();
    }

    /// The file types: searched, opened with the keyboard, changed, and more
    /// of them listed.
    #[test]
    fn a_file_type_is_found_and_changed() {
        on_screen("search");
    }

    #[test]
    #[ignore = "run in a child process by a_file_type_is_found_and_changed"]
    fn child_search() {
        screen::own_apps_only();
        screen::install(&[
            ("a", "Aa", &["application/epub+zip"]),
            ("b", "Bb", &["application/epub+zip"]),
        ]);
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = open(&screen, 360);
        let listed = || find::<adw::ExpanderRow>(&shown.page);
        assert!(wait(|| listed().len() == TYPE_PAGE));
        let more = || {
            let mut rows = find::<adw::ButtonRow>(&shown.page).into_iter();
            rows.find(|row| row.title().starts_with("Show more"))
        };
        screen.click(&more().unwrap());
        assert_eq!(listed().len(), 2 * TYPE_PAGE);
        assert_eq!(shown.focused(), listed()[TYPE_PAGE].title());
        shown.assert_nothing_is_cut();

        let search = type_search(&shown.page);
        screen.click(&search);
        screen.type_text(".EPUB");
        assert!(wait(|| listed().len() == 1));
        assert!(more().is_none());
        let book = listed().remove(0);
        assert_eq!(book.subtitle(), "application/epub+zip · .epub");
        screen.key(gdk::Key::Tab);
        assert_eq!(shown.focused(), book.title());
        screen.key(gdk::Key::Return);
        assert!(book.is_expanded());
        let open_with = || find::<adw::ComboRow>(&book).pop();
        assert!(wait(|| open_with().is_some_and(|row| row.is_sensitive())));
        let open_with = open_with().unwrap();
        assert_eq!(chosen(&open_with), ("Aa".into(), "Aa".into()));
        pick(&screen, &open_with, "Bb");
        shown.close_toast("Default saved: Bb");
        assert_eq!(chosen(&open_with), ("Bb".into(), "Bb".into()));
        assert_eq!(shown.focused(), "Open with");
        assert_eq!(
            saved(),
            BTreeMap::from([("application/epub+zip".into(), "b.desktop".into())])
        );
        // The role with the same type shows it.
        let books: adw::ComboRow = row(&shown.page, "E-books");
        assert!(wait(|| chosen(&books).0 == "Bb"), "{:?}", chosen(&books));

        screen.click(&search);
        screen.type_text("zzz");
        assert!(wait(|| listed().is_empty()));
        assert!(!row::<adw::ActionRow>(&shown.page, "No file types match").is_sensitive());
        screen.key(gdk::Key::Escape);
        assert!(wait(|| listed().len() == TYPE_PAGE));
        assert_eq!(search.text(), "");
    }

    /// Without any app: said in each row, and none can be opened.
    #[test]
    fn no_app_is_said_in_each_row() {
        on_screen("none");
    }

    #[test]
    #[ignore = "run in a child process by no_app_is_said_in_each_row"]
    fn child_none() {
        screen::own_apps_only();
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = open(&screen, 360);
        for role in roles() {
            let row: adw::ComboRow = row(&shown.page, role.name);
            assert_eq!(
                row.subtitle().unwrap(),
                "No compatible applications installed."
            );
            assert!(!row.is_sensitive());
        }
        shown.assert_nothing_is_cut();
        assert_eq!(shown.toast(), None);
    }
}
