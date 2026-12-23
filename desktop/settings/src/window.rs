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

/// The sidebar: a search entry above the filtered page list.
fn sidebar() -> (adw::NavigationPage, gtk::SearchEntry, gtk::ListBox) {
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search settings")
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search settings")]);
    let search_box = gtk::Box::builder()
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    search.set_hexpand(true);
    search_box.append(&search);

    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .build();
    list.add_css_class("navigation-sidebar");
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
        let list = list.clone();
        search.connect_search_changed(move |_| list.invalidate_filter());
    }
    {
        // Enter in the search box opens the first visible page.
        let shell = Rc::downgrade(&shell);
        search.connect_activate(move |_| {
            let Some(shell) = shell.upgrade() else { return };
            // `search-changed` comes 150 ms after the last key, so the list
            // may still be filtered by the text before it.
            shell.list.invalidate_filter();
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
    /// Selects a page in the sidebar and shows it; `reveal` also switches
    /// a collapsed view to the content. False if the id is unknown.
    fn select(&self, id: &str, reveal: bool) -> bool {
        let Some(index) = PAGES.iter().position(|p| p.id == id) else {
            return false;
        };
        if let Some(row) = self.list.row_at_index(index as i32) {
            self.list.select_row(Some(&row));
        }
        self.show(id);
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
}
