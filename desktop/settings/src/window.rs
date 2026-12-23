//! The main window: a searchable sidebar of pages next to a lazily built
//! page stack, in an `adw::NavigationSplitView` that collapses on narrow
//! widths.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::gsettings;
use crate::hypr::Applier;
use crate::pages::{self, Ctx, PAGES};
use crate::store::Store;
use crate::{style, task, thumbnails, ui};

/// State shared by the application for its whole lifetime.
struct Shared {
    store: Rc<Store>,
    applier: Rc<Applier>,
    warnings: RefCell<Vec<String>>,
}

struct Shell {
    window: adw::ApplicationWindow,
    ctx: Rc<Ctx>,
    split: adw::NavigationSplitView,
    content: adw::NavigationPage,
    stack: gtk::Stack,
    list: gtk::ListBox,
    built: RefCell<HashSet<&'static str>>,
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
    static SHELL: RefCell<Option<Rc<Shell>>> = const { RefCell::new(None) };
}

/// `startup` handler: loads settings and the stylesheet once, and trims
/// the thumbnail cache in the background.
pub fn startup(_app: &adw::Application) {
    let (store, warnings) = Store::load();
    style::install();
    task::read(|| Ok(thumbnails::prune()), |_: Result<usize, String>| {});
    let applier = Applier::new(&store.get());
    for warning in &warnings {
        eprintln!("hyprland-settings: {warning}");
    }
    let shared = Shared {
        store,
        applier,
        warnings: RefCell::new(warnings),
    };
    SHARED.with(|s| s.replace(Some(Rc::new(shared))));
}

/// `shutdown` handler: writes pending changes.
pub fn shutdown(_app: &adw::Application) {
    if let Some(shared) = SHARED.with(|s| s.borrow().clone()) {
        shared.store.flush();
    }
    gsettings::sync();
}

/// Shows the window, creating it on first use, and selects `page`.
pub fn present(app: &adw::Application, page: Option<&str>) {
    let existing = SHELL.with(|s| s.borrow().clone());
    let created = existing.is_none();
    let shell = existing.unwrap_or_else(|| {
        let shell = build(app);
        SHELL.with(|s| s.replace(Some(shell.clone())));
        shell
    });
    if let Some(id) = page
        && !shell.select(id, true)
    {
        let known: Vec<_> = PAGES.iter().map(|p| p.id).collect();
        eprintln!(
            "hyprland-settings: unknown page {id:?}; known pages: {}",
            known.join(", ")
        );
    }
    // A new window without a valid `--page` opens at the first page; with
    // one, the first page is not built (Wi-Fi registers its iwd agent).
    if created && shell.stack.visible_child().is_none() {
        shell.select(PAGES[0].id, false);
    }
    shell.window.present();
}

fn sidebar_row(page: &pages::Page) -> gtk::ListBoxRow {
    let icon = gtk::Image::from_icon_name(page.icon);
    let label = gtk::Label::builder()
        .label(page.title)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let content = gtk::Box::builder()
        .spacing(12)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    content.append(&icon);
    content.append(&label);
    let row = gtk::ListBoxRow::builder()
        .child(&content)
        .name(page.id)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(page.title)]);
    row
}

/// The sidebar: a search entry above the filtered page list. Tab goes on to
/// the open page, not to the next one in the list, which would open that.
fn sidebar() -> (adw::NavigationPage, gtk::SearchEntry, gtk::ListBox) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search settings")
        // Hiding a few rows is quick: no wait for a pause in the typing.
        .search_delay(0)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search settings")]);
    ui::clear_on_escape(&search);
    let search_box = gtk::Box::builder()
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    search.set_hexpand(true);
    search_box.append(&search);

    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .tab_behavior(gtk::ListTabBehavior::Item)
        .build();
    list.add_css_class("navigation-sidebar");
    let none = gtk::Label::builder()
        .label("No matching settings")
        .margin_top(12)
        .build();
    none.add_css_class("dim-label");
    list.set_placeholder(Some(&none));
    for page in PAGES {
        list.append(&sidebar_row(page));
    }
    {
        // Weak: the search entry's handler holds the list.
        let search = search.downgrade();
        list.set_filter_func(move |row| {
            let query = search.upgrade().map(|s| s.text()).unwrap_or_default();
            pages::find(&row.widget_name()).is_none_or(|p| p.matches(&query))
        });
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let sidebar_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar_box.append(&search_box);
    sidebar_box.append(&scrolled);

    let sidebar_view = adw::ToolbarView::new();
    sidebar_view.add_top_bar(&adw::HeaderBar::new());
    sidebar_view.set_content(Some(&sidebar_box));
    let sidebar = adw::NavigationPage::builder()
        .title("Settings")
        .tag("sidebar")
        .child(&sidebar_view)
        .build();
    (sidebar, search, list)
}

fn build(app: &adw::Application) -> Rc<Shell> {
    let shared = SHARED.with(|s| s.borrow().clone()).expect("startup ran");

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Settings")
        .icon_name("preferences-system")
        .default_width(1000)
        .default_height(700)
        .width_request(360)
        .height_request(400)
        .build();
    let (sidebar, search, list) = sidebar();

    // Content: lazily built pages in a stack, toasts on top.
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    let content_view = adw::ToolbarView::new();
    content_view.add_top_bar(&adw::HeaderBar::new());
    content_view.set_content(Some(&ui::narrow_bin(&stack)));
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&content_view));
    let content = adw::NavigationPage::builder()
        .title(PAGES[0].title)
        .tag("content")
        .child(&toasts)
        .build();

    let split = adw::NavigationSplitView::builder()
        .sidebar(&sidebar)
        .content(&content)
        .min_sidebar_width(220.0)
        .max_sidebar_width(280.0)
        .build();
    window.set_content(Some(&split));

    let breakpoint = adw::Breakpoint::new(
        adw::BreakpointCondition::parse("max-width: 600sp").expect("valid condition"),
    );
    breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(breakpoint);

    let ctx = Rc::new(Ctx {
        store: shared.store.clone(),
        applier: shared.applier.clone(),
        toasts: toasts.downgrade(),
        window: window.downgrade(),
    });
    {
        let weak = Rc::downgrade(&ctx);
        shared.store.set_error_handler(move |err| {
            if let Some(ctx) = weak.upgrade() {
                ctx.error(&err);
            }
        });
    }
    // One toast, however many keys fell back; startup logged each.
    let warnings = shared.warnings.take();
    if let Some(first) = warnings.first() {
        let more = match warnings.len() - 1 {
            0 => String::new(),
            n => format!(", and {n} more"),
        };
        ctx.error(&format!(
            "{first}{more} (defaults used; the old file is kept as settings.json.invalid on next save)"
        ));
    }

    let shell = Rc::new(Shell {
        window: window.clone(),
        ctx,
        split,
        content,
        stack,
        list: list.clone(),
        built: RefCell::default(),
    });

    {
        let shell = Rc::downgrade(&shell);
        search.connect_search_changed(move |_| {
            if let Some(shell) = shell.upgrade() {
                shell.filter();
            }
        });
    }
    {
        // Enter in the search box opens the first visible page. With nothing
        // to search for that is the first of all: the open page stays.
        let shell = Rc::downgrade(&shell);
        search.connect_activate(move |search| {
            let Some(shell) = shell.upgrade() else { return };
            if search.text().trim().is_empty() {
                shell.split.set_show_content(true);
                return;
            }
            // `search-changed` comes a moment after the last key, so the list
            // may still be filtered by the text before it.
            shell.filter();
            let mut index = 0;
            while let Some(row) = shell.list.row_at_index(index) {
                if row.is_child_visible() {
                    shell.select(&row.widget_name(), true);
                    break;
                }
                index += 1;
            }
        });
    }
    {
        let shell_weak = Rc::downgrade(&shell);
        list.connect_row_activated(move |_, row| {
            if let Some(shell) = shell_weak.upgrade() {
                shell.show(&row.widget_name());
                shell.split.set_show_content(true);
            }
        });
    }
    {
        let shell_weak = Rc::downgrade(&shell);
        list.connect_row_selected(move |_, row| {
            if let (Some(shell), Some(row)) = (shell_weak.upgrade(), row) {
                shell.show(&row.widget_name());
            }
        });
    }

    // Ctrl+F focuses the search box.
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_scope(gtk::ShortcutScope::Managed);
    {
        let search = search.clone();
        let split = shell.split.clone();
        let action = gtk::CallbackAction::new(move |_, _| {
            split.set_show_content(false);
            search.grab_focus();
            search.select_region(0, -1); // the next word replaces the last
            glib::Propagation::Stop
        });
        shortcuts.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>f"),
            Some(action),
        ));
    }
    window.add_controller(shortcuts);

    window.connect_close_request(|_| {
        if let Some(shared) = SHARED.with(|s| s.borrow().clone()) {
            shared.store.flush();
        }
        glib::Propagation::Proceed
    });
    // Forget the window only once it is really closing (closing unrealizes
    // it): libadwaita keeps it open when a close request just dismisses an
    // open dialog.
    window.connect_unrealize(|_| {
        let _ = SHELL.try_with(|s| s.replace(None));
    });

    shell
}

impl Shell {
    /// Lists the pages the search finds. The open page is selected only while
    /// it is one of them: GTK moves the focus from the search box to the
    /// selected row, also to a hidden one.
    fn filter(&self) {
        self.list.invalidate_filter();
        let open = self.stack.visible_child_name();
        let open = PAGES.iter().position(|p| Some(p.id) == open.as_deref());
        let open = open.and_then(|index| self.list.row_at_index(index as i32));
        let listed = open.filter(|row| row.is_child_visible());
        self.list.select_row(listed.as_ref());
    }

    /// Selects a page in the sidebar and shows it; `reveal` also switches
    /// a collapsed view to the content. False if the id is unknown.
    fn select(&self, id: &str, reveal: bool) -> bool {
        if pages::find(id).is_none() {
            return false;
        }
        self.show(id);
        self.filter(); // selects its row, unless a search hides it
        if reveal {
            self.split.set_show_content(true);
        }
        true
    }

    fn show(&self, id: &str) {
        let Some(page) = pages::find(id) else { return };
        if self.built.borrow_mut().insert(page.id) {
            self.stack.add_named(&page.widget(&self.ctx), Some(page.id));
        }
        self.stack.set_visible_child_name(page.id);
        self.content.set_title(page.title);
    }
}

#[cfg(test)]
mod tests {
    use gtk::gio;

    use super::*;
    use crate::pages::testing::find;
    use crate::system;

    /// `search-changed` comes a moment after the last key; Enter before it
    /// must not open the first page of the old list.
    #[test]
    fn enter_right_after_typing_opens_the_match() {
        let dir = system::scratch_dir("search");
        std::fs::create_dir_all(dir.join("config")).unwrap();
        system::gtk_child("window::tests::child_search_enter", &dir);
    }

    #[test]
    #[ignore = "run in a child process by enter_right_after_typing_opens_the_match"]
    fn child_search_enter() {
        assert!(system::is_gtk_child(), "only run as a child");
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build(); // without an id it stays off the session bus
        app.connect_startup(startup);
        app.register(gio::Cancellable::NONE).unwrap();
        let shell = build(&app); // never shown, so its pages read nothing
        let search = find::<gtk::SearchEntry>(&shell.window).remove(0);
        search.set_text("about");
        search.emit_by_name::<()>("activate", &[]);
        assert_eq!(shell.stack.visible_child_name().as_deref(), Some("about"));
        assert_eq!(shell.built.borrow().len(), 1);
    }

    /// The keyboard in the sidebar: it opens no page that was not asked for.
    #[test]
    fn the_sidebar_opens_only_the_chosen_page() {
        let dir = system::scratch_dir("sidebar");
        std::fs::create_dir_all(dir.join("config")).unwrap();
        system::gtk_child("window::tests::child_sidebar", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_sidebar_opens_only_the_chosen_page"]
    fn child_sidebar() {
        assert!(system::is_gtk_child(), "only run as a child");
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build(); // without an id it stays off the session bus
        app.connect_startup(startup);
        app.register(gio::Cancellable::NONE).unwrap();
        let shell = build(&app); // never shown, so its pages read nothing
        let search = find::<gtk::SearchEntry>(&shell.window).remove(0);
        let open = || shell.stack.visible_child_name().unwrap();
        let selected = || shell.list.selected_row().map(|row| row.widget_name());
        let find_text = |text: &str| {
            search.set_text(text);
            search.emit_by_name::<()>("search-changed", &[]);
        };
        shell.select("startup", false);

        // Tab leaves the list: the next row would open its page. (It moves
        // only in a window that is shown.)
        assert_eq!(shell.list.tab_behavior(), gtk::ListTabBehavior::Item);
        // Enter with nothing typed.
        search.emit_by_name::<()>("activate", &[]);
        assert_eq!(open(), "startup");
        // Down goes from the search box to the selected row: not to one that
        // is hidden.
        find_text("about");
        assert_eq!(selected(), None);
        assert_eq!(open(), "startup");
        let none = find::<gtk::Label>(&shell.window).into_iter();
        let mut none = none.filter(|label| label.label() == "No matching settings");
        let none = none.next().expect("a placeholder");
        assert!(!none.is_child_visible());
        find_text("no such setting");
        assert!(none.is_child_visible());
        find_text("");
        assert_eq!(selected().as_deref(), Some("startup"));
        // A page opened from outside (`--page`) while the search hides its row.
        find_text("startup");
        shell.select("about", false);
        assert_eq!(open(), "about");
        assert_eq!(selected(), None);
        find_text("");
        assert_eq!(selected().as_deref(), Some("about"));
        // Escape clears the search, and lists every page again.
        search.set_text("sound");
        shell.filter();
        assert_eq!(selected(), None);
        search.emit_by_name::<()>("stop-search", &[]);
        assert_eq!(search.text(), "");
        assert_eq!(selected().as_deref(), Some("about"));
    }
}
