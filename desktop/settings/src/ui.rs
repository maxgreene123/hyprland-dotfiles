//! What the pages share: rows, searches and dialogs, re-reading on a visit,
//! and keeping the focus and the place on a page over a redraw.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::hypr::validate;
use crate::task::Debounce;

/// Keeps `state` as long as `widget`: it is dropped when the widget is
/// disposed. For page state without a handler of its own to keep it. The
/// state's own widgets must hold it weakly, or the two keep each other alive.
pub fn own<T: 'static>(widget: &impl IsA<gtk::Widget>, state: T) {
    // Not disconnected: the notify runs, and drops `state`, on dispose.
    let _ = widget.add_weak_ref_notify_local(move || drop(state));
}

/// How often to look whether `blinks` is over. A frame can take long: a
/// window on a hidden workspace draws none.
const BLINK: Duration = Duration::from_millis(500);

/// After a monitor is plugged in or out, wait this long for Hyprland.
const HOTPLUG_DELAY: Duration = Duration::from_millis(500);

/// Calls `on_change` shortly after a monitor is plugged in or out, while
/// `widget` is on screen (pages re-read when shown anyway); a burst calls it
/// once. Disconnects when dropped.
pub struct MonitorWatch {
    monitors: gio::ListModel,
    handler: Option<glib::SignalHandlerId>,
}

impl MonitorWatch {
    pub fn new(widget: &impl IsA<gtk::Widget>, on_change: impl Fn() + 'static) -> Option<Self> {
        let monitors = gdk::Display::default()?.monitors();
        let widget = widget.upcast_ref::<gtk::Widget>().downgrade();
        let on_change = Rc::new(on_change);
        let debounce = Debounce::default();
        let handler = monitors.connect_items_changed(move |_, _, _, _| {
            if widget.upgrade().is_some_and(|widget| on_screen(&widget)) {
                let on_change = on_change.clone();
                debounce.schedule(HOTPLUG_DELAY, move || on_change());
            }
        });
        Some(Self {
            monitors,
            handler: Some(handler),
        })
    }
}

impl Drop for MonitorWatch {
    fn drop(&mut self) {
        if let Some(handler) = self.handler.take() {
            self.monitors.disconnect(handler);
        }
    }
}

/// Whether only a breakpoint that just applied hides `page`: libadwaita
/// hides all of a window or bin for a frame then.
fn blinks(page: &gtk::Widget) -> bool {
    let widgets = std::iter::successors(Some(page.clone()), |widget| widget.parent());
    let mut hidden = widgets
        .filter(|widget| !widget.is_child_visible())
        .peekable();
    let in_bin = |widget: gtk::Widget| {
        let parent = widget.parent();
        parent.is_some_and(|parent| parent.is::<adw::BreakpointBin>())
    };
    hidden.peek().is_some() && hidden.all(in_bin)
}

/// Whether `page` is on screen: it was visited and not left (`on_visit`).
pub fn on_screen(page: &impl IsA<gtk::Widget>) -> bool {
    page.is_mapped() || blinks(page.upcast_ref())
}

/// Calls `visit` when `page` comes on screen, and `leave` when it goes from
/// there. A window that is resized over a breakpoint does not count.
pub fn on_visit(
    page: &impl IsA<gtk::Widget>,
    visit: impl Fn() + 'static,
    leave: impl Fn() + 'static,
) {
    let visited = Rc::new(Cell::new(false));
    let leave = {
        let visited = visited.clone();
        Rc::new(move || {
            if visited.replace(false) {
                leave();
            }
        })
    };
    page.connect_map(move |_| {
        if !visited.replace(true) {
            visit();
        }
    });
    // It can go while it blinks.
    let gone = leave.clone();
    page.connect_destroy(move |_| gone());
    page.connect_unmap(move |page| {
        if !blinks(page.upcast_ref()) {
            return leave();
        }
        // It can end with the page gone: the sidebar has the narrow window.
        let (page, leave) = (page.downgrade(), leave.clone());
        glib::timeout_add_local(BLINK, move || match page.upgrade() {
            Some(page) if page.is_mapped() => glib::ControlFlow::Break,
            Some(page) if blinks(page.upcast_ref()) => glib::ControlFlow::Continue,
            _ => {
                leave();
                glib::ControlFlow::Break
            }
        });
    });
}

/// Numbers a page's reads, so that a slow one does not replace the result
/// of a newer one, or a change made since it started.
#[derive(Default)]
pub struct Reads(Cell<u64>);

impl Reads {
    /// The number of a read that starts now. A change calls it too, to
    /// outdate the reads that are running.
    pub fn start(&self) -> u64 {
        self.0.set(self.0.get() + 1);
        self.0.get()
    }

    pub fn is_newest(&self, read: u64) -> bool {
        self.0.get() == read
    }
}

/// The title of the row, else of the group, that `widget` is in.
fn title_above(widget: &gtk::Widget) -> Option<glib::GString> {
    let row = widget.ancestor(adw::PreferencesRow::static_type());
    let group = || widget.ancestor(adw::PreferencesGroup::static_type());
    match row.and_downcast::<adw::PreferencesRow>() {
        Some(row) => Some(row.title()),
        None => Some(group().and_downcast::<adw::PreferencesGroup>()?.title()),
    }
}

/// The controls of type `kind` under `root` and under `title`, in order.
fn controls(root: &gtk::Widget, kind: glib::Type, title: &str) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    if root.type_() == kind && title_above(root).is_some_and(|t| t == title) {
        found.push(root.clone());
    }
    // Not those of a menu: a button that opens one would count for more
    // buttons than one that does not.
    let mut child = root.first_child().filter(|_| !root.is::<gtk::Popover>());
    while let Some(widget) = child {
        found.extend(controls(&widget, kind, title));
        child = widget.next_sibling();
    }
    found
}

/// A button's label, or its tooltip if it shows an icon.
fn button_text(widget: &gtk::Widget) -> Option<glib::GString> {
    let label = widget.downcast_ref::<gtk::Button>().and_then(|b| b.label());
    label.or_else(|| widget.tooltip_text())
}

/// The control with the focus on a page whose rows are about to be replaced.
pub struct Place {
    page: glib::WeakRef<adw::PreferencesPage>,
    kind: glib::Type,
    title: glib::GString,
    text: Option<glib::GString>,
    /// Its position among the controls of its type under the same title, and
    /// among those with the same text.
    index: Option<usize>,
    index_same_text: Option<usize>,
    count: usize,
}

impl Place {
    /// `None` if the focus is not on the page.
    pub fn of(page: &adw::PreferencesPage) -> Option<Self> {
        let window = page.root().and_downcast::<gtk::Window>()?;
        let focus = gtk::prelude::GtkWindowExt::focus(&window)?;
        if !focus.is_ancestor(page) {
            return None;
        }
        let title = title_above(&focus).unwrap_or_default();
        let text = button_text(&focus);
        let before = controls(page.upcast_ref(), focus.type_(), &title);
        let mut same_text = before.iter().filter(|c| button_text(c) == text);
        Some(Self {
            page: page.downgrade(),
            index: before.iter().position(|c| *c == focus),
            index_same_text: same_text.position(|c| *c == focus),
            count: before.len(),
            kind: focus.type_(),
            title,
            text,
        })
    }

    /// Whether nothing in the window has the focus now.
    pub fn is_lost(&self) -> bool {
        let page = self.page.upgrade();
        let window = page.and_then(|page| page.root().and_downcast::<gtk::Window>());
        window.is_none_or(|w| gtk::prelude::GtkWindowExt::focus(&w).is_none())
    }

    /// Focuses the control that is there now, else its row, unless the focus
    /// went somewhere else. `false` if neither can have it.
    pub fn restore(&self) -> bool {
        if !self.is_lost() {
            return true;
        }
        let Some(page) = self.page.upgrade() else {
            return false;
        };
        self.control().is_some_and(|control| focus_new(&control))
            || self.row(&page).is_some_and(|row| focus_new(&row))
    }

    /// The control that is there now.
    fn control(&self) -> Option<gtk::Widget> {
        let after = controls(self.page.upgrade()?.upcast_ref(), self.kind, &self.title);
        let mut same_text = after.iter().filter(|c| button_text(c) == self.text);
        let control = self
            .index_same_text
            .and_then(|index| same_text.nth(index))
            // Or its text changed, as "Scan" to "Stop".
            .or_else(|| after.get(self.index?).filter(|_| after.len() == self.count));
        control.cloned()
    }

    /// Whether the control's row has the focus in its place.
    fn on_row(&self) -> bool {
        let row = self.page.upgrade().and_then(|page| self.row(&page));
        row.is_some_and(|row| row.type_() != self.kind && row.is_focus())
    }

    /// The row with the title the control was under.
    fn row(&self, page: &adw::PreferencesPage) -> Option<gtk::Widget> {
        let mut widgets = vec![page.clone().upcast::<gtk::Widget>()];
        while let Some(widget) = widgets.pop() {
            let row = widget.downcast_ref::<adw::PreferencesRow>();
            if row.is_some_and(|row| row.title() == self.title) {
                return Some(widget);
            }
            widgets.extend(std::iter::successors(widget.last_child(), |w| {
                w.prev_sibling()
            }));
        }
        None
    }
}

thread_local! {
    /// The place whose control cannot have the focus yet: it is insensitive
    /// while its change runs, and its row may have the focus for it. The next
    /// redraw tries again. Without the focus,
    /// Tab goes on from the top of the window.
    static WAITING: RefCell<Option<Place>> = const { RefCell::new(None) };
}

/// Makes a control insensitive until its page is redrawn (`keep_place`), when
/// it gets back the focus that it loses.
pub fn lock(control: &impl IsA<gtk::Widget>) {
    let page = control.ancestor(adw::PreferencesPage::static_type());
    let page = page.and_downcast::<adw::PreferencesPage>();
    let place = page.as_ref().and_then(Place::of);
    control.set_sensitive(false);
    if let (Some(place), Some(window)) = (place, control.root().and_downcast::<gtk::Window>()) {
        gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        WAITING.set(Some(place));
    }
}

/// Runs `redraw`, which replaces rows of `page`, and keeps the focus and
/// the scroll position. When the row with the focus is removed, GTK moves
/// the focus to the first control on the page (a power switch) and scrolls
/// up to it.
pub fn keep_place(page: &adw::PreferencesPage, redraw: impl FnOnce()) {
    let waiting = WAITING.with_borrow_mut(|place| {
        place.take_if(|place| place.page.upgrade().as_ref() == Some(page))
    });
    // Its row may have the focus until the control can.
    let waiting = waiting.filter(|place| place.is_lost() || place.on_row());
    let place = waiting.or_else(|| Place::of(page));
    if let (Some(_), Some(window)) = (&place, page.root().and_downcast::<gtk::Window>()) {
        gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
    }
    redraw();
    // A control that is gone is not waited for: one that comes later under
    // the same title would take the focus from the row.
    if let Some(place) = place
        && (!place.restore() || (place.on_row() && place.control().is_some()))
    {
        WAITING.set(Some(place));
    }
}

/// The rows under `root`, in order.
fn rows(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if widget.is::<adw::PreferencesRow>() {
            found.push(widget);
        } else {
            found.extend(rows(&widget));
        }
    }
    found
}

/// `keep_place` for a list that can lose the row with the focus, as when a
/// device is forgotten: the row that takes its place has the focus then, else
/// the one before.
pub fn keep_place_in_list(page: &adw::PreferencesPage, redraw: impl FnOnce()) {
    let place = Place::of(page);
    let window = page.root().and_downcast::<gtk::Window>();
    let focus = window.and_then(|w| gtk::prelude::GtkWindowExt::focus(&w));
    let has_focus = |row: &gtk::Widget| {
        let focus = focus.as_ref();
        focus.is_some_and(|focus| focus == row || focus.is_ancestor(row))
    };
    let index = rows(page.upcast_ref()).iter().position(has_focus);
    keep_place(page, redraw);
    if let (Some(place), Some(index)) = (place, index)
        && place.is_lost()
        && place.row(page).is_none()
    {
        let rows = rows(page.upcast_ref());
        let (before, after) = rows.split_at(index.min(rows.len()));
        after.iter().chain(before.iter().rev()).any(focus_new);
    }
}

/// Focuses a control that was just added to a page. It has no position
/// yet, and GTK would scroll to the top for it. `false` if it cannot have
/// the focus.
pub fn focus_new(control: &gtk::Widget) -> bool {
    let scrolled = control.ancestor(gtk::ScrolledWindow::static_type());
    let scrolled = scrolled.and_downcast::<gtk::ScrolledWindow>();
    let scroll = scrolled.map(|s| (s.vadjustment(), s.vadjustment().value()));
    let focused = control.grab_focus();
    if let Some((adjustment, value)) = scroll {
        adjustment.set_value(value);
    }
    focused
}

/// Sets a row's title and subtitle as plain text, for text from outside the
/// app. A subtitle given to the row's builder is parsed as markup first,
/// even with `use_markup(false)`, and GTK logs a warning for a `&` or `<`
/// (a title before `use_markup(false)` is not).
pub fn set_plain_text(row: &impl IsA<adw::ActionRow>, title: &str, subtitle: &str) {
    let row = row.upcast_ref();
    row.set_use_markup(false);
    row.set_title(title);
    row.set_subtitle(subtitle);
}

/// Stands in for an app without an icon.
pub const APP_ICON: &str = "application-x-executable-symbolic";

/// Shows an app's icon, a serialized `GIcon`; `APP_ICON` if there is none.
pub fn set_app_icon(image: &gtk::Image, icon: &str) {
    match gio::Icon::for_string(icon) {
        Ok(gicon) if !icon.is_empty() => image.set_from_gicon(&gicon),
        _ => image.set_icon_name(Some(APP_ICON)),
    }
}

/// Below this page width the sliders in rows (`.row-slider`) give room to the
/// titles: beside a slider of the full length, a title in the narrowest
/// window has a few letters per line.
const NARROW: &str = "max-width: 480px";

/// Puts `pages` in a bin that gives it the style class `narrow` below
/// `NARROW`.
pub fn narrow_bin(pages: &gtk::Stack) -> adw::BreakpointBin {
    let condition = adw::BreakpointCondition::parse(NARROW).expect("valid condition");
    let breakpoint = adw::Breakpoint::new(condition);
    breakpoint.add_setter(pages, "css-classes", Some(&["narrow"].to_value()));
    // The bin asks for a size of its own; the window has the real minimum.
    let bin = adw::BreakpointBin::builder()
        .child(pages)
        .width_request(1)
        .height_request(1)
        .build();
    bin.add_breakpoint(breakpoint);
    bin
}

/// A preferences row with a slider. `on_change` runs on every tick; the
/// callers debounce the expensive part (see `hypr::Applier`).
pub fn slider_row(
    title: &str,
    subtitle: Option<&str>,
    (min, max, step): (f64, f64, f64),
    digits: u32,
    value: f64,
    on_change: impl Fn(f64) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    let adjustment = gtk::Adjustment::new(value, min, max, step, step * 5.0, 0.0);
    let scale = gtk::Scale::builder()
        .adjustment(&adjustment)
        .digits(digits as i32)
        .round_digits(digits as i32)
        .draw_value(false)
        .valign(gtk::Align::Center)
        .build();
    scale.add_css_class("row-slider");
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    // The value sits in a fixed-width label so every slider in a group
    // lines up, whatever the number of digits.
    let format = move |v: f64| format!("{v:.prec$}", prec = digits as usize);
    let label = gtk::Label::builder()
        .label(format(value))
        .width_chars(5)
        .xalign(1.0)
        .valign(gtk::Align::Center)
        .build();
    label.add_css_class("dim-label");
    label.add_css_class("numeric");
    let suffix = gtk::Box::builder().spacing(6).build();
    suffix.append(&label);
    suffix.append(&scale);
    scale.connect_value_changed(move |scale| {
        label.set_label(&format(scale.value()));
        on_change(scale.value());
    });
    scroll_with_focus(&scale);
    row.add_suffix(&suffix);
    row
}

/// Lets the wheel change a slider only while it has the focus, as GTK does
/// for a spin button. Else a page that is scrolled stops at the first slider
/// under the pointer, and changes it.
pub fn scroll_with_focus(scale: &gtk::Scale) {
    let controllers = scale.observe_controllers();
    let controllers = controllers.iter::<glib::Object>().flatten();
    for wheel in controllers.filter_map(|c| c.downcast::<gtk::EventControllerScroll>().ok()) {
        let phase = wheel.propagation_phase();
        wheel.set_propagation_phase(gtk::PropagationPhase::None);
        scale.connect_has_focus_notify(move |scale| {
            wheel.set_propagation_phase(if scale.has_focus() {
                phase
            } else {
                gtk::PropagationPhase::None
            });
        });
    }
}

/// Gives `row` the focus back, which it had when a change made it
/// insensitive: GTK leaves it on the list around the row, or nowhere. Not if
/// the user went on to something else.
pub fn focus_again(row: &impl IsA<gtk::Widget>) {
    let row = row.upcast_ref::<gtk::Widget>();
    let window = row.root().and_downcast::<gtk::Window>();
    let focus = window.and_then(|w| gtk::prelude::GtkWindowExt::focus(&w));
    if focus.is_none_or(|focus| row.is_ancestor(&focus)) {
        row.grab_focus();
    }
}

/// Whether the focus is in `widget` or its popover.
pub fn has_focus_within(widget: &impl IsA<gtk::Widget>) -> bool {
    let state = widget.upcast_ref::<gtk::Widget>().state_flags();
    state.contains(gtk::StateFlags::FOCUS_WITHIN)
}

/// Replaces the items of a combo row's `StringList` in place. Swapping the
/// whole model leaves `adw::ComboRow` without its dropdown arrow.
pub fn set_combo_items(row: &adw::ComboRow, items: &[impl AsRef<str>]) {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match row.model().and_downcast::<gtk::StringList>() {
        Some(list) => list.splice(0, list.n_items(), &items),
        None => row.set_model(Some(&gtk::StringList::new(&items))),
    }
}

/// A flat button with only an icon, for a row or a group's title. `label` is
/// what a screen reader says.
pub fn icon_button(icon: &str, tooltip: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

pub fn switch_row(
    title: &str,
    subtitle: Option<&str>,
    active: bool,
    on_change: impl Fn(bool) + 'static,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(title)
        .active(active)
        .build();
    if let Some(subtitle) = subtitle {
        row.set_subtitle(subtitle);
    }
    row.connect_active_notify(move |row| on_change(row.is_active()));
    row
}

/// Gives a `StringList` combo row a search, which matches also in the middle:
/// "berlin" finds "Europe/Berlin".
pub fn search_by_string(row: &adw::ComboRow) {
    row.set_enable_search(true);
    row.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
    row.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    pick_first_match(row);
}

/// A search box that hides rows, which is quick: no wait for a pause in the
/// typing.
pub fn search_entry(label: &str) -> gtk::SearchEntry {
    let search = gtk::SearchEntry::builder()
        .placeholder_text(label)
        .search_delay(0)
        .build();
    search.update_property(&[gtk::accessible::Property::Label(label)]);
    search
}

/// Lets Escape clear a search box of a page, as in other apps. GTK leaves it
/// to the app: in a dialog it closes that.
pub fn clear_on_escape(search: &gtk::SearchEntry) {
    search.connect_stop_search(|search| search.set_text(""));
}

/// Every `T` in `root`.
pub fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
    let mut found = Vec::new();
    let root = root.upcast_ref::<gtk::Widget>();
    found.extend(root.downcast_ref::<T>().cloned());
    let mut child = root.first_child();
    while let Some(widget) = child {
        found.extend(find(&widget));
        child = widget.next_sibling();
    }
    found
}

/// Lets Down and Enter pick the first match of a combo row's search. After a
/// search libadwaita selects some match, and Down goes to another: Enter then
/// picks the selected one, not the one with the focus.
pub fn pick_first_match(row: &adw::ComboRow) {
    let popover = find::<gtk::Popover>(row).into_iter().next();
    let search = popover.iter().flat_map(find::<gtk::SearchEntry>).next();
    let list = popover.iter().flat_map(find::<gtk::ListView>).next();
    let (Some(search), Some(list)) = (search, list) else {
        return;
    };
    // A search that was given up leaves its first match selected in the list,
    // with the focus there: it opens again at the row's own choice, so Down
    // starts from the item that Enter picks. Not when the search is emptied,
    // which also happens while an item is picked.
    if let Some(popover) = &popover {
        let (list, row) = (list.downgrade(), row.downgrade());
        popover.connect_show(move |_| {
            if let (Some(list), Some(row)) = (list.upgrade(), row.upgrade())
                && list.model().is_some_and(|m| row.selected() < m.n_items())
            {
                let flags = gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT;
                list.scroll_to(row.selected(), flags, None);
            }
        });
        // The search box takes the first Escape for itself.
        let popover = popover.downgrade();
        search.connect_stop_search(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
        });
    }
    // Down and Enter right after the last letter pick a match, too.
    search.set_search_delay(0);
    let list = list.downgrade();
    search.connect_search_changed(move |search| {
        // It is emptied when an item is picked, too.
        let list = list.upgrade().filter(|_| !search.text().is_empty());
        if let Some(list) = list.filter(|l| l.model().is_some_and(|m| m.n_items() > 0)) {
            // Only where the focus goes: the search box keeps it.
            let flags = gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT;
            list.scroll_to(0, flags, None);
        }
    });
}

/// Keeps the focus on GTK's colour or font button `button`: it is insensitive
/// while its window is open, which takes the focus from it for good.
pub fn keep_focus(button: &impl IsA<gtk::Widget>) {
    let inner = find::<gtk::Button>(button).into_iter().next();
    if let Some(inner) = inner {
        inner.connect_sensitive_notify(move |inner| {
            let Some(window) = inner.root().and_downcast::<gtk::Window>() else {
                return;
            };
            if inner.is_sensitive() && gtk::prelude::GtkWindowExt::focus(&window).is_none() {
                inner.grab_focus();
            }
        });
    }
}

/// A combo row over `labels`; `on_change` gets the selected index.
pub fn combo_row(
    title: &str,
    labels: &[impl AsRef<str>],
    selected: usize,
    on_change: impl Fn(usize) + 'static,
) -> adw::ComboRow {
    let labels: Vec<&str> = labels.iter().map(AsRef::as_ref).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .selected(selected as u32)
        .build();
    row.connect_selected_notify(move |row| {
        let index = row.selected();
        if index != gtk::INVALID_LIST_POSITION {
            on_change(index as usize);
        }
    });
    row
}

/// Shows the items of a `StringList` combo row in full, in the row and in its
/// list. libadwaita cuts them after 20 letters, where "… Digital Stereo (HDMI
/// 1)" and "(HDMI 2)" are still the same, and to nothing beside a long subtitle.
pub fn show_whole_items(row: &adw::ComboRow) {
    let label = || {
        gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .natural_wrap_mode(gtk::NaturalWrapMode::None)
            .max_width_chars(34)
    };
    let selected = gtk::SignalListItemFactory::new();
    selected.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
        let label = label().xalign(1.0).justify(gtk::Justification::Right);
        item.set_child(Some(&label.build()));
    });
    selected.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
        let label = item.child().and_downcast::<gtk::Label>().expect("a label");
        let text = item.item().and_downcast::<gtk::StringObject>();
        let text = text.map(|text| text.string()).unwrap_or_default();
        // At least "1920 × 1080 ·" on a line.
        label.set_width_chars(text.chars().count().min(13) as i32);
        label.set_label(&text);
    });
    row.set_factory(Some(&selected));

    let list = gtk::SignalListItemFactory::new();
    let combo = row.downgrade();
    list.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
        let label = label().xalign(0.0).hexpand(true).build();
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        let content = gtk::Box::builder().spacing(6).build();
        content.append(&label);
        content.append(&check);
        item.set_child(Some(&content));
        let Some(combo) = combo.upgrade() else { return };
        let this = gtk::ListItem::this_expression("item");
        let text = this.chain_property::<gtk::StringObject>("string");
        text.bind(&label, "label", Some(item));
        let chosen = combo.property_expression_weak("selected-item");
        let is_chosen =
            glib::closure_local!(|_: Option<glib::Object>,
                                  this: Option<glib::Object>,
                                  chosen: Option<glib::Object>| {
                f64::from(u8::from(this == chosen))
            });
        gtk::ClosureExpression::new::<f64>([this.upcast_ref(), chosen.upcast_ref()], is_chosen)
            .bind(&check, "opacity", Some(item));
    });
    row.set_list_factory(Some(&list));

    // The row's minimum height is for one line of the item. An arrow in the
    // middle of three is below that, and GTK logs a warning for its baseline.
    // No other widget is aligned to it, so it can count from the top.
    let suffixes = row.first_child().and_then(|header| header.last_child());
    if let Some(suffixes) = suffixes.and_downcast::<gtk::Box>() {
        suffixes.set_baseline_position(gtk::BaselinePosition::Top);
    }
}

fn hypr_to_rgba(color: &str) -> gdk::RGBA {
    let [r, g, b, a] = validate::parse_color(color).unwrap_or([255, 255, 255, 255]);
    gdk::RGBA::new(
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    )
}

/// An RGBA channel (0 - 1) as a byte.
fn byte(channel: f32) -> u8 {
    (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgba_to_hypr(rgba: &gdk::RGBA) -> String {
    validate::format_color([
        byte(rgba.red()),
        byte(rgba.green()),
        byte(rgba.blue()),
        byte(rgba.alpha()),
    ])
}

/// `#rrggbb` as an opaque RGBA; white if invalid.
pub fn hex_to_rgba(hex: &str) -> gdk::RGBA {
    validate::hex_rgb(hex)
        .then(|| gdk::RGBA::parse(hex).ok())
        .flatten()
        .unwrap_or(gdk::RGBA::WHITE)
}

/// `#rrggbb` of an RGBA; alpha is dropped.
pub fn rgba_to_hex(rgba: &gdk::RGBA) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(rgba.red()),
        byte(rgba.green()),
        byte(rgba.blue())
    )
}

/// A colour button bound to a Hyprland colour string.
pub fn color_button(
    label: &str,
    color: &str,
    on_change: impl Fn(String) + 'static,
) -> gtk::ColorDialogButton {
    let dialog = gtk::ColorDialog::builder()
        .title(label)
        .with_alpha(true)
        .modal(true)
        .build();
    let button = gtk::ColorDialogButton::builder()
        .dialog(&dialog)
        .rgba(&hypr_to_rgba(color))
        .valign(gtk::Align::Center)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    keep_focus(&button);
    button.connect_rgba_notify(move |button| on_change(rgba_to_hypr(&button.rgba())));
    button
}

/// A stack of a status page (`"status"`, shown first) and `content`
/// (`"content"`), for pages that load or can fail.
pub fn status_stack(
    content: &impl IsA<gtk::Widget>,
    icon: &str,
    title: &str,
    description: Option<&str>,
) -> (gtk::Stack, adw::StatusPage) {
    let status = adw::StatusPage::builder()
        .icon_name(icon)
        .title(title)
        .build();
    status.set_description(description);
    let stack = gtk::Stack::new();
    stack.add_named(&status, Some("status"));
    stack.add_named(content, Some("content"));
    stack.set_visible_child_name("status");
    (stack, status)
}

/// Shows a message on a `status_stack`; `description` is plain text.
pub fn show_status(
    stack: &gtk::Stack,
    status: &adw::StatusPage,
    icon: Option<&str>,
    title: &str,
    description: &str,
) {
    if let Some(icon) = icon {
        status.set_icon_name(Some(icon));
    }
    status.set_title(title);
    // The description is markup; error texts may contain < or &.
    status.set_description(Some(&glib::markup_escape_text(description)));
    stack.set_visible_child_name("status");
}

/// Gives the focus back to its place on the page of `parent` when `dialog`
/// closes. libadwaita gives it to the widget that had it; if a redraw behind
/// the dialog replaced that, GTK takes the first control of the page, which
/// can be a power switch. Call it before `present`.
pub fn keep_place_behind(dialog: &adw::AlertDialog, parent: &impl IsA<gtk::Widget>) {
    let widgets = std::iter::successors(Some(parent.clone().upcast()), gtk::Widget::parent);
    let mut pages = widgets.filter_map(|widget| widget.downcast::<adw::PreferencesPage>().ok());
    let Some(place) = pages.next().as_ref().and_then(Place::of) else {
        return;
    };
    dialog.connect_response(None, move |_, _| {
        let Some(page) = place.page.upgrade() else {
            return;
        };
        let Some(window) = page.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let focus = gtk::prelude::GtkWindowExt::focus(&window);
        if focus.is_none_or(|focus| !focus.is_ancestor(&page)) {
            gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
            place.restore();
        }
    });
}

/// Asks before a destructive action; `on_confirm` runs on "confirm".
pub fn confirm(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    action: &str,
    on_confirm: impl Fn() + 'static,
) {
    let dialog = adw::AlertDialog::new(Some(heading), Some(body));
    dialog.add_responses(&[("cancel", "Cancel"), ("confirm", action)]);
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    keep_place_behind(&dialog, parent);
    dialog.connect_response(None, move |_, response| {
        if response == "confirm" {
            on_confirm();
        }
    });
    dialog.present(Some(parent));
    // In a narrow window the last response is the first button, and GTK gives
    // the focus to that: Enter would confirm.
    let buttons = find::<gtk::Button>(&dialog).into_iter();
    let cancel = buttons.filter(|button| button.label().is_some_and(|label| label == "Cancel"));
    cancel.for_each(|button| dialog.set_focus(Some(&button)));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gtk::prelude::GtkWindowExt;

    use super::*;
    use crate::pages::testing::{self, find};
    use crate::system;

    #[test]
    fn colour_conversion_round_trips() {
        for color in ["rgba(33ccffee)", "rgba(595959aa)", "rgba(00000000)"] {
            assert_eq!(rgba_to_hypr(&hypr_to_rgba(color)), color);
        }
        assert_eq!(rgba_to_hypr(&hypr_to_rgba("rgb(00ff99)")), "rgba(00ff99ff)");
    }

    #[test]
    fn hex_conversion_round_trips() {
        for hex in ["#7cafc2", "#000000", "#ffffff", "#e62d42"] {
            assert_eq!(rgba_to_hex(&hex_to_rgba(hex)), hex);
        }
        assert_eq!(rgba_to_hex(&hex_to_rgba("#3584E4")), "#3584e4");
        assert_eq!(rgba_to_hex(&hex_to_rgba("nope")), "#ffffff");
        assert_eq!(rgba_to_hex(&gdk::RGBA::new(1.0, 0.0, 0.0, 0.2)), "#ff0000");
    }

    /// `&` and `<` in a name show as they are, and GTK does not try them as
    /// markup.
    #[test]
    fn plain_text_rows_log_no_markup_warning() {
        let dir = system::scratch_dir("plain-text");
        if let Some(stderr) = system::gtk_child("ui::tests::child_plain_text_rows", &dir) {
            assert!(!stderr.contains("markup"), "{stderr}");
        }
    }

    /// In the narrowest window, 360 px, a slider row has room for about ten
    /// letters a line of its title, also beside an icon and a mute button.
    #[test]
    fn narrow_slider_rows_have_room_for_titles() {
        let dir = system::scratch_dir("narrow");
        system::gtk_child("ui::tests::child_narrow_rows", &dir);
    }

    #[test]
    #[ignore = "run in a child process by narrow_slider_rows_have_room_for_titles"]
    fn child_narrow_rows() {
        adw::init().expect("a display");
        crate::style::install();
        let min = |widget: &gtk::Widget| widget.measure(gtk::Orientation::Horizontal, -1).0;
        // The window is never shown, so the class is there from the start.
        let rooms = |classes: &[&str]| {
            let row = slider_row("Scroll speed", None, (0.0, 1.0, 0.1), 2, 0.5, |_| {});
            let volume = slider_row("Google Chrome", None, (0.0, 1.0, 0.1), 2, 0.5, |_| {});
            find::<gtk::Scale>(&volume)[0].add_css_class("short");
            volume.add_prefix(&gtk::Image::builder().pixel_size(24).build());
            volume.add_suffix(&gtk::Button::from_icon_name("audio-volume-high-symbolic"));
            let rows = gtk::ListBox::builder()
                .css_classes(classes.to_vec())
                .build();
            rows.append(&row);
            rows.append(&volume);
            let _window = adw::Window::builder().content(&rows).build();
            [row, volume].map(|row| {
                let mut labels = find::<gtk::Label>(&row).into_iter();
                let title = labels.find(|label| label.label() == row.title()).unwrap();
                // 12 px of margin on either side of the page, and its border.
                334 - (min(row.upcast_ref()) - min(title.upcast_ref()))
            })
        };
        let (wide, narrow) = (rooms(&[]), rooms(&["narrow"]));
        assert!(wide.iter().all(|room| *room < 60), "{wide:?}");
        assert!(narrow.iter().all(|room| *room > 80), "{narrow:?}");
    }

    /// The wheel over a slider without the focus scrolls the page.
    #[test]
    fn the_wheel_leaves_a_slider_alone() {
        let dir = system::scratch_dir("wheel");
        system::gtk_child("ui::tests::child_wheel", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_wheel_leaves_a_slider_alone"]
    fn child_wheel() {
        adw::init().expect("a display");
        let row = slider_row("Noise", None, (0.0, 1.0, 0.1), 2, 0.5, |_| {});
        assert_eq!(testing::wheel(&row), [gtk::PropagationPhase::None]);
    }

    /// The control with the focus is replaced by one that does the same: the
    /// focus must not end up on another row, or be lost.
    #[test]
    fn a_redraw_keeps_the_focus() {
        let dir = system::scratch_dir("focus");
        system::gtk_child("ui::tests::child_redraw_keeps_focus", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_redraw_keeps_the_focus"]
    fn child_redraw_keeps_focus() {
        adw::init().expect("a display");
        let page = adw::PreferencesPage::new();
        let window = adw::Window::builder().content(&page).build(); // never shown
        let old = RefCell::new(adw::PreferencesGroup::new());
        page.add(&*old.borrow());
        let show = |rows: &[(&str, &[&str])]| {
            let group = adw::PreferencesGroup::new();
            let mut buttons = Vec::new();
            for (title, labels) in rows {
                let row = adw::ActionRow::builder().title(*title).build();
                for label in *labels {
                    let button = gtk::Button::with_label(label);
                    row.add_suffix(&button);
                    buttons.push(button);
                }
                group.add(&row);
            }
            page.remove(&old.replace(group.clone()));
            page.add(&group);
            buttons
        };
        let focus = || GtkWindowExt::focus(&window).and_downcast::<gtk::Button>();

        let buttons = show(&[("a", &["Pair"]), ("b", &["Pair", "Forget"])]);
        buttons[2].grab_focus();
        assert_eq!(focus().as_ref(), Some(&buttons[2]));
        // Another device was found.
        let mut new = Vec::new();
        keep_place(&page, || {
            new = show(&[("0", &["Forget"]), ("a", &["Pair"]), ("b", &["Forget"])]);
        });
        assert_eq!(focus().as_ref(), Some(&new[2]));
        // The button now says what it does next.
        keep_place(&page, || new = show(&[("a", &["Pair"]), ("b", &["Undo"])]));
        assert_eq!(focus().as_ref(), Some(&new[1]));
        // The button runs its change, and cannot have the focus until it is
        // done: its row has it.
        lock(&new[1]);
        assert_eq!(focus(), None);
        keep_place(&page, || {
            new = show(&[("a", &["Pair"]), ("b", &["Undo"])]);
            new[1].set_sensitive(false);
        });
        let row = GtkWindowExt::focus(&window).and_downcast::<adw::ActionRow>();
        assert_eq!(row.map(|row| row.title()).as_deref(), Some("b"));
        // Once the change is done, the button has it again.
        keep_place(&page, || new = show(&[("a", &["Pair"]), ("b", &["Undo"])]));
        assert_eq!(focus().as_ref(), Some(&new[1]));
        // A row that has the focus for a button that is gone keeps it.
        lock(&new[1]);
        keep_place(&page, || {
            new = show(&[("a", &["Pair"]), ("b", &["Undo"])]);
            new[1].set_sensitive(false);
        });
        keep_place(&page, || new = show(&[("a", &["Pair"]), ("b", &[])]));
        keep_place(&page, || new = show(&[("a", &["Pair"]), ("b", &["Undo"])]));
        let row = GtkWindowExt::focus(&window).and_downcast::<adw::ActionRow>();
        assert_eq!(row.map(|row| row.title()).as_deref(), Some("b"));
        // The row cannot have it either, as with a power switch, until the
        // second redraw.
        new[1].set_sensitive(true);
        new[1].grab_focus();
        lock(&new[1]);
        keep_place(&page, || {
            new = show(&[("a", &["Pair"]), ("b", &["Undo"])]);
            old.borrow().set_sensitive(false);
        });
        assert_eq!(GtkWindowExt::focus(&window), None);
        keep_place(&page, || new = show(&[("a", &["Pair"]), ("b", &["Undo"])]));
        assert_eq!(focus().as_ref(), Some(&new[1]));
        // The row is gone.
        keep_place(&page, || new = show(&[("a", &["Pair"])]));
        assert_eq!(focus(), None);
    }

    /// The page is redrawn behind an open dialog, as when iwd reports a change
    /// while it asks for a password: the control that had the focus is gone.
    #[test]
    fn a_dialog_gives_the_focus_back_to_its_place() {
        let dir = system::scratch_dir("dialog-focus");
        system::gtk_child("ui::tests::child_dialog_focus", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_dialog_gives_the_focus_back_to_its_place"]
    fn child_dialog_focus() {
        adw::init().expect("a display");
        let page = adw::PreferencesPage::new();
        let window = adw::Window::builder().content(&page).build(); // never shown
        let old = RefCell::new(adw::PreferencesGroup::new());
        page.add(&*old.borrow());
        // A power switch first, as on the Wi-Fi page, then a network.
        let show = || {
            let group = adw::PreferencesGroup::new();
            group.add(&adw::SwitchRow::builder().title("Wi-Fi").build());
            let row = adw::ActionRow::builder().title("Home").build();
            let forget = gtk::Button::with_label("Forget");
            row.add_suffix(&forget);
            group.add(&row);
            page.remove(&old.replace(group.clone()));
            page.add(&group);
            forget
        };
        let focus = || GtkWindowExt::focus(&window);

        for close in [true, false] {
            let forget = show();
            forget.grab_focus();
            confirm(&forget, "Forget Home?", "", "Forget", || {});
            let dialog = window.visible_dialog().expect("a dialog");
            let new = show();
            if close {
                dialog.close();
            } else {
                testing::press(&dialog, "Cancel");
            }
            assert!(testing::wait(|| window.visible_dialog().is_none()));
            assert_eq!(focus(), Some(new.upcast()), "closed: {close}");
        }
    }

    /// A search that was given up, as with Escape, must not decide what Down
    /// and Enter pick when the list is opened again.
    #[test]
    fn an_abandoned_search_picks_nothing_later() {
        let dir = system::scratch_dir("abandoned-search");
        system::gtk_child("ui::tests::child_abandoned_search", &dir);
    }

    #[test]
    #[ignore = "run in a child process by an_abandoned_search_picks_nothing_later"]
    fn child_abandoned_search() {
        adw::init().expect("a display");
        let layouts = ["A custom layout", "English", "German"];
        let row = adw::ComboRow::builder()
            .title("Layout")
            .model(&gtk::StringList::new(&layouts))
            .build();
        search_by_string(&row);
        row.set_selected(2);
        let rows = gtk::ListBox::new();
        rows.append(&row);
        let window = gtk::Window::builder().child(&rows).build(); // never shown
        let popover = find::<gtk::Popover>(&row).remove(0);
        let search = find::<gtk::SearchEntry>(&popover).remove(0);
        let list = find::<gtk::ListView>(&popover).remove(0);

        popover.popup();
        search.grab_focus();
        search.set_text("a");
        search.emit_by_name::<()>("search-changed", &[]);
        popover.popdown();
        assert_eq!(row.selected(), 2);
        popover.popup();
        search.grab_focus();
        assert!(list.child_focus(gtk::DirectionType::Down));
        // The focus is on the item that Enter picks, not on the old match.
        let focus = GtkWindowExt::focus(&window).unwrap();
        assert_eq!(find::<gtk::Label>(&focus).remove(0).text(), "German");
        assert!(focus.activate());
        assert_eq!(
            row.selected(),
            2,
            "the first match of the old search was picked"
        );
    }

    /// Two outputs of one card differ only at the end of their names.
    #[test]
    fn long_items_are_shown_whole() {
        let dir = system::scratch_dir("long-items");
        if let Some(stderr) = system::gtk_child("ui::tests::child_long_items", &dir) {
            assert!(!stderr.contains("WARNING"), "{stderr}");
        }
    }

    #[test]
    #[ignore = "run in a child process by long_items_are_shown_whole"]
    fn child_long_items() {
        adw::init().expect("a display");
        let name = "Navi 48 HDMI/DP Audio Controller Digital Stereo (HDMI 2)";
        let row = adw::ComboRow::builder()
            .title("Output device")
            .subtitle("What plays the sound of every app that has no device of its own")
            .model(&gtk::StringList::new(&[name, "Another"])) // one has no arrow
            .build();
        show_whole_items(&row);
        let list = gtk::ListBox::new();
        list.append(&row);
        let _window = gtk::Window::builder().child(&list).build(); // never shown
        // As wide as in a window of 360 px.
        let height = row.measure(gtk::Orientation::Vertical, 336).1;
        row.allocate(336, height, -1, None);
        let labels = find::<gtk::Label>(&row).into_iter();
        let shown: Vec<_> = labels.filter(|label| label.text() == name).collect();
        assert!(!shown.is_empty());
        for label in shown.iter().filter(|label| label.width() > 0) {
            assert!(!label.layout().is_ellipsized());
            assert!(label.layout().pixel_size().1 <= label.height());
        }
        // GTK has nothing to warn about when the item is higher than the title.
        row.set_subtitle("");
        for width in 300..700 {
            let height = row.measure(gtk::Orientation::Vertical, width).1;
            row.allocate(width, height, -1, None);
        }
    }

    #[test]
    #[ignore = "run in a child process by plain_text_rows_log_no_markup_warning"]
    fn child_plain_text_rows() {
        adw::init().expect("a display");
        let row = adw::ActionRow::new();
        set_plain_text(&row, "AT&T <guest>", "a & b");
        assert_eq!(row.title(), "AT&T <guest>");
        assert_eq!(row.subtitle().as_deref(), Some("a & b"));
        assert!(!row.uses_markup());
        let row = adw::SwitchRow::builder().active(true).build();
        set_plain_text(&row, "Wi-Fi", "Connected to AT&T");
        assert_eq!(row.subtitle().as_deref(), Some("Connected to AT&T"));
    }
}
