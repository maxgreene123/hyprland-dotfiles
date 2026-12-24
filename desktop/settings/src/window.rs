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
    let search = ui::search_entry("Search settings");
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
    // In a narrow window the list covers the page, and its toasts with it.
    let narrow_toasts = adw::ToastOverlay::new();
    narrow_toasts.set_child(Some(&split));
    window.set_content(Some(&narrow_toasts));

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
        let ctx = Rc::downgrade(&ctx);
        let (wide, narrow) = (toasts.downgrade(), narrow_toasts.downgrade());
        split.connect_collapsed_notify(move |split| {
            if let Some(ctx) = ctx.upgrade() {
                let toasts = if split.is_collapsed() { &narrow } else { &wide };
                ctx.toasts.set(toasts.upgrade().as_ref());
            }
        });
    }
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
    use gtk::gdk::{Key, ModifierType};
    use gtk::gio;
    use gtk::prelude::GtkWindowExt;

    use super::*;
    use crate::pages::screen::{self, Screen};
    use std::time::Duration;

    use crate::pages::testing::{self, find, settle, wait};
    use crate::system;

    /// The main window, never shown, so its pages read nothing.
    fn shell() -> Rc<Shell> {
        assert!(system::is_gtk_child(), "only run as a child");
        let app = adw::Application::builder()
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build(); // without an id it stays off the session bus
        app.connect_startup(startup);
        app.register(gio::Cancellable::NONE).unwrap();
        build(&app)
    }

    /// `search-changed` comes a moment after the last key; Enter before it
    /// must not open the first page of the old list.
    #[test]
    fn enter_right_after_typing_opens_the_match() {
        let dir = system::scratch_dir("search");
        system::gtk_child("window::tests::child_search_enter", &dir);
    }

    #[test]
    #[ignore = "run in a child process by enter_right_after_typing_opens_the_match"]
    fn child_search_enter() {
        let shell = shell();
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
        system::gtk_child("window::tests::child_sidebar", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_sidebar_opens_only_the_chosen_page"]
    fn child_sidebar() {
        let shell = shell();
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

    /// A child of its own with the main window on a private screen.
    fn child(name: &str) {
        let dir = system::scratch_dir(&format!("window-{name}"));
        screen::commands(&dir);
        system::gtk_child(&format!("window::tests::child_{name}"), &dir);
    }

    /// The main window on `screen`.
    fn shown(screen: &Screen, width: i32) -> Rc<Shell> {
        let shell = shell();
        shell.select("about", false);
        screen.show(&shell.window, width, 700);
        shell
    }

    fn search(shell: &Shell) -> gtk::SearchEntry {
        find::<gtk::SearchEntry>(&shell.window).remove(0)
    }

    fn focus(shell: &Shell) -> gtk::Widget {
        GtkWindowExt::focus(&shell.window).expect("something has the focus")
    }

    /// The page on screen, after a check that the sidebar and the title bar
    /// say the same.
    fn open(shell: &Shell) -> String {
        let id = shell.stack.visible_child_name().unwrap();
        let page = pages::find(&id).unwrap();
        assert_eq!(shell.content.title(), page.title);
        assert_eq!(shell.stack.visible_child().unwrap().is_mapped(), {
            !shell.split.is_collapsed() || shell.split.shows_content()
        });
        id.to_string()
    }

    /// Every page opens with a click on its row, with the arrow keys, and
    /// with its title typed in the search box and Enter.
    #[test]
    fn every_page_opens_by_mouse_keyboard_and_search() {
        child("every_page");
    }

    #[test]
    #[ignore = "run in a child process by every_page_opens_by_mouse_keyboard_and_search"]
    fn child_every_page() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 1000);
        let selected = || shell.list.selected_row().map(|row| row.widget_name());
        for (index, page) in PAGES.iter().enumerate() {
            let row = shell.list.row_at_index(index as i32).unwrap();
            screen.click(&row);
            assert_eq!(open(&shell), page.id, "clicked");
            assert_eq!(selected().as_deref(), Some(page.id));
        }
        // From the last one up to the first and back.
        for page in PAGES.iter().rev().skip(1) {
            screen.key(Key::Up);
            assert_eq!(open(&shell), page.id, "Up");
        }
        for page in PAGES.iter().skip(1) {
            screen.key(Key::Down);
            assert_eq!(open(&shell), page.id, "Down");
        }
        for page in PAGES {
            screen.key_with(ModifierType::CONTROL_MASK, Key::f);
            screen.type_text(page.title);
            screen.key(Key::Return);
            assert_eq!(open(&shell), page.id, "typed");
            assert_eq!(selected().as_deref(), Some(page.id));
        }
        // To look at a page changes nothing.
        settle(Duration::from_millis(300));
        assert!(!screen::calls("monitors").is_empty());
        for change in [
            "eval",
            "reload",
            "setcursor",
            " set",
            "dnd true",
            "wallpaper ",
        ] {
            assert_eq!(screen::calls(change), [""; 0]);
        }
        assert!(!system::config_dir().join("settings.json").exists());
    }

    /// Ctrl+F, typing, Escape, Down and Tab, pressed for real.
    #[test]
    fn the_keyboard_gets_around_the_window() {
        child("keyboard");
    }

    #[test]
    #[ignore = "run in a child process by the_keyboard_gets_around_the_window"]
    fn child_keyboard() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 1000);
        let search = search(&shell);
        let in_page = || focus(&shell).is_ancestor(&shell.stack);
        let in_list = || focus(&shell).is_ancestor(&shell.list);
        let in_search = || focus(&shell).is_ancestor(&search);

        // Ctrl+F from anywhere; the next word replaces the last.
        screen.click(&shell.list.row_at_index(9).unwrap());
        assert_eq!(open(&shell), "notifications");
        for text in ["blur", "volume"] {
            screen.key_with(ModifierType::CONTROL_MASK, Key::f);
            assert!(in_search());
            screen.type_text(text);
            assert_eq!(search.text(), text);
        }
        assert_eq!(open(&shell), "notifications", "typing opens nothing");
        // Escape clears it and stays; a second one does nothing.
        for _ in 0..2 {
            screen.key(Key::Escape);
            assert_eq!(search.text(), "");
            assert!(in_search() && shell.window.is_visible());
        }
        assert_eq!(open(&shell), "notifications");

        // Down goes to the list, on the open page, which stays.
        screen.key(Key::Down);
        assert!(in_list());
        assert_eq!(open(&shell), "notifications");
        // Tab goes on to the page, Shift+Tab comes back.
        let mut stops = 0;
        while !in_page() {
            screen.key(Key::Tab);
            stops += 1;
            assert!(stops < 6, "{:?}", focus(&shell));
        }
        assert_eq!(open(&shell), "notifications");
        while !in_list() {
            screen.key_with(ModifierType::SHIFT_MASK, Key::ISO_Left_Tab);
            stops += 1;
            assert!(stops < 12, "{:?}", focus(&shell));
        }
        assert_eq!(open(&shell), "notifications");

        // Down from a search that hides the open page: as everywhere in the
        // list, the row it comes to opens.
        screen.key_with(ModifierType::CONTROL_MASK, Key::f);
        screen.type_text("uptime");
        screen.key(Key::Down);
        assert!(in_list());
        assert_eq!(open(&shell), "about");
        // Enter in the search box with nothing found.
        screen.key_with(ModifierType::CONTROL_MASK, Key::f);
        screen.type_text("no such setting");
        screen.key(Key::Return);
        assert!(in_search());
        assert_eq!(open(&shell), "about");
    }

    /// Narrower than the breakpoint there is one of the two at a time.
    #[test]
    fn a_narrow_window_shows_the_list_or_the_page() {
        child("narrow");
    }

    #[test]
    #[ignore = "run in a child process by a_narrow_window_shows_the_list_or_the_page"]
    fn child_narrow() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 360);
        assert!(shell.split.is_collapsed() && !shell.split.shows_content());
        let back = || {
            let buttons = find::<gtk::Button>(&shell.content).into_iter();
            let mut back = buttons.filter(|b| b.is_mapped());
            back.find(|b| b.has_css_class("back"))
                .expect("a back button")
        };
        for (index, page) in PAGES.iter().enumerate() {
            screen.click(&shell.list.row_at_index(index as i32).unwrap());
            assert!(shell.split.shows_content(), "{}", page.id);
            assert_eq!(open(&shell), page.id);
            // Nothing is wider than the window.
            let page = shell.stack.visible_child().unwrap();
            assert!(wait(|| page.width() == 360), "{}", page.width());
            screen.click(&back());
            assert!(!shell.split.shows_content());
        }
        // The open page again, by mouse and with Enter.
        let last = shell.list.selected_row().unwrap();
        screen.click(&last);
        assert!(shell.split.shows_content());
        screen.key(Key::Escape);
        assert!(!shell.split.shows_content(), "Escape goes back");
        last.grab_focus();
        screen.key(Key::Return);
        assert!(shell.split.shows_content());
        // Ctrl+F goes to the list, a hit to its page.
        screen.key_with(ModifierType::CONTROL_MASK, Key::f);
        assert!(!shell.split.shows_content());
        screen.type_text("time zone");
        screen.key(Key::Return);
        assert!(shell.split.shows_content());
        assert_eq!(open(&shell), "datetime");

        // Wide and narrow again: the same page, and room for both.
        screen.show(&shell.window, 1000, 700);
        assert!(!shell.split.is_collapsed());
        assert_eq!(open(&shell), "datetime");
        assert!(shell.list.is_mapped());
        screen.show(&shell.window, 400, 700);
        assert!(shell.split.is_collapsed());
        assert_eq!(open(&shell), "datetime");
        assert!(!shell.list.is_mapped());
    }

    /// A dialog has the keyboard: Ctrl+F does not take the page away behind it.
    #[test]
    fn ctrl_f_waits_for_a_dialog() {
        child("dialog");
    }

    #[test]
    #[ignore = "run in a child process by ctrl_f_waits_for_a_dialog"]
    fn child_dialog() {
        let Some(screen) = Screen::start() else {
            return;
        };
        for width in [1000, 360] {
            let shell = shown(&screen, width);
            shell.select("appearance", true);
            let page = shell.stack.visible_child().unwrap();
            let reset: adw::ButtonRow = testing::row(&page, "Reset to Defaults");
            reset.grab_focus();
            settle(Duration::from_millis(50));
            screen.click(&reset);
            let dialog = || shell.window.visible_dialog();
            assert!(wait(|| dialog().is_some_and(|d| d.is_mapped())));
            screen.key_with(ModifierType::CONTROL_MASK, Key::f);
            screen.type_text("w");
            assert!(shell.split.shows_content(), "{width}");
            assert_eq!(search(&shell).text(), "");
            assert!(focus(&shell).is_ancestor(&dialog().unwrap()));
            screen.key(Key::Escape);
            assert!(wait(|| dialog().is_none()));
            assert_eq!(open(&shell), "appearance");
            assert_eq!(focus(&shell), reset);
            shell.window.close();
        }
    }

    /// What a control is called on its page finds that page in the search.
    #[test]
    fn the_title_of_a_control_finds_its_page() {
        child("titles");
    }

    /// Titles that are left to another page, or that nobody looks for.
    const NOT_SEARCHED: &[&str] = &[
        "Monitor",              // the Display page; the one of Wallpaper is a detail
        "Apply",                // of what is above it
        "DP-1",                 // the computer's own names
        "~/Pictures",           //
        "Default",              // a preset of the accent colour
        "Graphics 2",           // the first is found
        "Num Lock on at login", // "login" is for Startup Apps; "num lock" is found
        "Options (comma-separated, e.g. caps:escape)",
        "Type here to test the layout and repeat",
        "No apps are playing sound",
        "No startup apps of your own yet",
    ];

    #[test]
    #[ignore = "run in a child process by the_title_of_a_control_finds_its_page"]
    fn child_titles() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 1000);
        // Rows for what this child has none of.
        let mut titles = vec![
            ("wifi", "Forget network".to_owned()),
            ("wifi", "Saved Networks".to_owned()),
            ("bluetooth", "Forget Device…".to_owned()),
            ("bluetooth", "Nearby Devices".to_owned()),
            ("bluetooth", "Trusted".to_owned()),
            ("sound", "Output device".to_owned()),
            ("sound", "Input device".to_owned()),
            ("sound", "Mute".to_owned()),
        ];
        for page in PAGES {
            shell.select(page.id, true);
            settle(Duration::from_millis(200));
            let widget = shell.stack.visible_child().unwrap();
            let rows = find::<adw::PreferencesRow>(&widget).into_iter();
            // The file types have a search of their own.
            let is_file_type = |row: &adw::PreferencesRow| {
                row.is::<adw::ExpanderRow>()
                    || row.ancestor(adw::ExpanderRow::static_type()).is_some()
                    || row.title().starts_with("Show more")
            };
            let rows = rows.filter(|row| !is_file_type(row));
            titles.extend(rows.map(|row| (page.id, row.title().into())));
            let buttons = find::<gtk::Button>(&widget).into_iter();
            let buttons = buttons.filter(|button| !button.has_css_class("accent-swatch"));
            let labels = buttons.filter_map(|b| b.label().or_else(|| b.tooltip_text()));
            titles.extend(labels.map(|label| (page.id, label.into())));
        }
        assert!(titles.len() > 100, "{}", titles.len());
        let missed = titles.iter().filter(|(id, title)| {
            let page = pages::find(id).unwrap();
            let searched = !title.is_empty() && !NOT_SEARCHED.contains(&title.as_str());
            searched && !page.matches(title)
        });
        let missed: Vec<_> = missed.collect();
        assert!(missed.is_empty(), "not found: {missed:?}");
    }

    /// A second start shows the page it names in the window that is open, and
    /// makes a new one once that is closed.
    #[test]
    fn a_second_start_uses_the_open_window() {
        child("second_start");
    }

    #[test]
    #[ignore = "run in a child process by a_second_start_uses_the_open_window"]
    fn child_second_start() {
        assert!(system::is_gtk_child(), "only run as a child");
        const ARGS: &str = "SECOND_START";
        if let Ok(args) = std::env::var(ARGS) {
            // The process of the second start.
            let args: Vec<_> = args.split(' ').collect();
            assert_eq!(crate::application().run_with_args(&args), 0.into());
            return assert!(!gtk::is_initialized(), "a window of its own");
        }
        let Some(_screen) = Screen::start() else {
            return;
        };
        let _bus = screen::session_bus();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let app = crate::application();
        let (log, running) = (seen.clone(), app.clone());
        glib::timeout_add_local_once(Duration::from_millis(100), move || {
            let start = |args: &str| {
                let test = std::env::current_exe().unwrap();
                let mut second = std::process::Command::new(test);
                second.args(["--exact", "window::tests::child_second_start", "--ignored"]);
                let second = RefCell::new(second.env(ARGS, args).spawn().unwrap());
                let status = || second.borrow_mut().try_wait().unwrap();
                wait(|| status().is_some());
                let ended = status().is_some_and(|status| status.success());
                let _ = second.borrow_mut().kill();
                settle(Duration::from_millis(50));
                let shell = SHELL.with(|s| s.borrow().clone());
                let page = shell
                    .as_ref()
                    .and_then(|shell| shell.stack.visible_child_name());
                log.borrow_mut().push((
                    ended,
                    page.unwrap_or_default().to_string(),
                    running.windows().len(),
                ));
                shell
            };
            let first = start("settings");
            let second = start("settings --page sound");
            log.borrow_mut().push((
                Rc::ptr_eq(&first.unwrap(), second.as_ref().unwrap()),
                "same".into(),
                1,
            ));
            start("settings -p no-such-page");
            // Closed while something still runs.
            let _hold = running.hold();
            second.unwrap().window.close();
            settle(Duration::from_millis(50));
            start("settings --page=startup");
            running.quit();
        });
        app.run_with_args(&["settings", "--page", "about"]);
        let shown = |page: &str| (true, page.to_owned(), 1);
        let expected = ["about", "sound", "same", "sound", "startup"].map(shown);
        assert_eq!(*seen.borrow(), expected);
    }

    /// What the toasts in view say.
    fn toasts(shell: &Shell) -> Vec<String> {
        let toasts = find::<adw::ToastOverlay>(&shell.window).into_iter();
        let beside = toasts.flat_map(|toasts| {
            let child = toasts.child();
            let widgets = std::iter::successors(toasts.first_child(), |w| w.next_sibling());
            let widgets: Vec<_> = widgets.filter(|w| Some(w) != child.as_ref()).collect();
            widgets
                .into_iter()
                .flat_map(|toast| find::<gtk::Label>(&toast))
        });
        let labels = beside.filter(|label| label.is_mapped() && !label.text().is_empty());
        labels.map(|label| label.text().into()).collect()
    }

    /// What went wrong on a page is said also after "Back" to the list, in a
    /// narrow window, and beside it in a wide one.
    #[test]
    fn an_error_is_seen_from_the_list() {
        child("error");
    }

    #[test]
    #[ignore = "run in a child process by an_error_is_seen_from_the_list"]
    fn child_error() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 360);
        for width in [360, 1000, 400] {
            screen.show(&shell.window, width, 700);
            shell.split.set_show_content(false);
            settle(Duration::from_millis(50));
            assert!(shell.list.is_mapped());
            let text = format!("Test at {width}: it failed");
            shell.ctx.error(&text);
            assert!(wait(|| toasts(&shell).contains(&text)), "{width} px");
        }
    }

    /// A settings file that cannot be read is said when the window opens,
    /// and kept beside the new one.
    #[test]
    fn a_broken_settings_file_is_said() {
        let dir = system::scratch_dir("window-broken");
        screen::commands(&dir);
        let folder = dir.join("config/hyprland-settings");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("settings.json"), "{ no settings").unwrap();
        system::gtk_child("window::tests::child_broken", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_broken_settings_file_is_said"]
    fn child_broken() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 1000);
        let says = || toasts(&shell).concat().contains("(defaults used; ");
        assert!(wait(says), "{:?}", toasts(&shell));
        shell
            .ctx
            .store
            .update(|settings| settings.appearance.rounding = 9);
        let kept = system::config_dir().join("settings.json.invalid");
        assert!(wait(|| kept.exists()));
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "{ no settings");
    }

    /// A change made just before the window closes is in the file, though a
    /// save waits a moment for the next change.
    #[test]
    fn closing_the_window_saves_the_last_change() {
        child("close");
    }

    #[test]
    #[ignore = "run in a child process by closing_the_window_saves_the_last_change"]
    fn child_close() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shell = shown(&screen, 1000);
        shell.select("notifications", true);
        let page = shell.stack.visible_child().unwrap();
        let quiet: adw::SwitchRow = testing::row(&page, "Hide popups in fullscreen");
        screen.click(&quiet);
        assert!(quiet.is_active());
        let file = system::config_dir().join("settings.json");
        assert!(!file.exists(), "saved before the window closed");
        let buttons = find::<gtk::Button>(&shell.window).into_iter();
        let mut close = buttons.filter(|button| button.has_css_class("close"));
        screen.click(&close.find(|button| button.is_mapped()).unwrap());
        assert!(!shell.window.is_visible());
        let saved = std::fs::read_to_string(file).unwrap();
        let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["notifications"]["quiet_fullscreen"], true);
    }
}
