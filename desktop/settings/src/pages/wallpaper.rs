//! Wallpaper: a thumbnail grid of `~/Pictures` and user-added folders,
//! applied through hyprpaper IPC and persisted to hyprpaper.conf (and
//! optionally the hyprlock background).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use super::{Ctx, Page};
use crate::hypr::{self, validate};
use crate::hyprpaper::{self, FitMode};
use crate::task::Debounce;
use crate::{system, task, thumbnails, ui};

pub const PAGE: Page = Page {
    id: "wallpaper",
    title: "Wallpaper",
    icon: "preferences-desktop-wallpaper-symbolic",
    keywords: &["background", "image", "picture", "lock screen", "hyprpaper"],
    build,
};

/// Thumbnails decoded at once.
const THUMB_WORKERS: usize = 4;
/// After a monitor is plugged in or out, wait this long for Hyprland.
const HOTPLUG_DELAY: Duration = Duration::from_millis(500);

struct State {
    ctx: Rc<Ctx>,
    /// Connected outputs, from `hyprctl monitors -j`.
    monitors: RefCell<Vec<String>>,
    /// Output → image, from `hyprctl hyprpaper listactive`.
    active: RefCell<HashMap<String, String>>,
    /// Bumped when a wallpaper is set, so a monitor read that started
    /// before does not put the old image back in `active`.
    active_epoch: Cell<u64>,
    monitor_row: adw::ComboRow,
    /// Output names behind `monitor_row`'s items after "All monitors".
    monitor_names: RefCell<Vec<String>>,
    /// Set while `monitor_row` is filled from code.
    filling: Cell<bool>,
    /// GDK's monitor list and the handler that re-reads on hotplug.
    hotplug: RefCell<Option<(gio::ListModel, glib::SignalHandlerId)>>,
    hotplug_debounce: Debounce,
    grid: gtk::FlowBox,
    empty: gtk::Label,
    folders_group: adw::PreferencesGroup,
    folder_rows: RefCell<Vec<adw::ActionRow>>,
    tiles: RefCell<HashMap<PathBuf, gtk::Button>>,
    /// Bumped on every rescan so stale thumbnail loaders stop.
    generation: Cell<u64>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let settings = ctx.store.get().wallpaper.clone();
    let page = adw::PreferencesPage::new();

    // Where and how to apply.
    let options = adw::PreferencesGroup::builder().title("Wallpaper").build();
    let monitor_row = adw::ComboRow::builder()
        .title("Monitor")
        .model(&gtk::StringList::new(&["All monitors"]))
        .sensitive(false)
        .build();
    options.add(&monitor_row);

    let fit = FitMode::from_config(&settings.fit_mode);
    let labels: Vec<&str> = FitMode::ALL.iter().map(|f| f.label()).collect();
    let fit_index = FitMode::ALL.iter().position(|f| *f == fit).unwrap_or(0);
    let fit_row = ui::combo_row("Fit", &labels, fit_index, |_| {});
    options.add(&fit_row);

    let c = ctx.clone();
    options.add(&ui::switch_row(
        "Also use on lock screen",
        Some("Sets the hyprlock background when you pick a wallpaper"),
        settings.lock_screen,
        move |on| {
            c.store.update(|s| s.wallpaper.lock_screen = on);
        },
    ));

    let choose = adw::ActionRow::builder()
        .title("Choose file…")
        .activatable(true)
        .build();
    choose.add_suffix(&gtk::Image::from_icon_name("document-open-symbolic"));
    options.add(&choose);
    page.add(&options);

    // The grid.
    let images = adw::PreferencesGroup::builder()
        .title("Images")
        .description("Click an image to use it")
        .build();
    let add_folder = gtk::Button::builder()
        .icon_name("folder-new-symbolic")
        .tooltip_text("Add folder…")
        .valign(gtk::Align::Center)
        .build();
    add_folder.add_css_class("flat");
    add_folder.update_property(&[gtk::accessible::Property::Label("Add folder")]);
    images.set_header_suffix(Some(&add_folder));
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(6)
        .row_spacing(12)
        .column_spacing(12)
        .build();
    let empty = gtk::Label::builder()
        .label("Looking for images…")
        .wrap(true)
        .build();
    empty.add_css_class("dim-label");
    let grid_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    grid_box.append(&empty);
    grid_box.append(&grid);
    images.add(&grid_box);
    page.add(&images);

    let folders_group = adw::PreferencesGroup::builder().title("Folders").build();
    page.add(&folders_group);

    let state = Rc::new(State {
        ctx: ctx.clone(),
        monitors: RefCell::default(),
        active: RefCell::default(),
        active_epoch: Cell::new(0),
        monitor_row: monitor_row.clone(),
        monitor_names: RefCell::default(),
        filling: Cell::new(false),
        hotplug: RefCell::default(),
        hotplug_debounce: Debounce::default(),
        grid,
        empty,
        folders_group,
        folder_rows: RefCell::default(),
        tiles: RefCell::default(),
        generation: Cell::new(0),
    });

    {
        let state = state.clone();
        fit_row.connect_selected_notify(move |row| {
            let Some(fit) = FitMode::ALL.get(row.selected() as usize).copied() else {
                return;
            };
            if state
                .ctx
                .store
                .update(|s| s.wallpaper.fit_mode = fit.config_name().into())
            {
                state.reapply();
            }
        });
    }
    {
        // Weak: the state owns this row.
        let state = Rc::downgrade(&state);
        monitor_row.connect_selected_notify(move |row| {
            if let Some(state) = state.upgrade() {
                state.monitor_picked(row.selected());
            }
        });
    }
    {
        let state = state.clone();
        choose.connect_activated(move |_| state.choose_file());
    }
    {
        let state = state.clone();
        add_folder.connect_clicked(move |_| state.add_folder());
    }
    state.watch_hotplug();

    state.refresh_folders();
    state.rescan();
    // Monitors and the active wallpapers change outside the app: read them
    // on every visit.
    {
        let state = Rc::downgrade(&state);
        page.connect_map(move |_| {
            if let Some(state) = state.upgrade() {
                state.load_monitors();
            }
        });
    }
    page.upcast()
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some((monitors, handler)) = self.hotplug.take() {
            monitors.disconnect(handler);
        }
    }
}

impl State {
    /// Outputs the next wallpaper goes to.
    fn targets(&self) -> Vec<String> {
        let chosen = self.ctx.store.get().wallpaper.monitor.clone();
        if chosen.is_empty() {
            let mut all = self.monitors.borrow().clone();
            if all.is_empty() {
                // hyprctl monitors failed; fall back to what hyprpaper shows.
                all = self.active.borrow().keys().cloned().collect();
                all.sort();
            }
            all
        } else {
            vec![chosen]
        }
    }

    fn folders(&self) -> Vec<PathBuf> {
        let mut folders = vec![system::pictures_dir()];
        folders.extend(
            self.ctx
                .store
                .get()
                .wallpaper
                .folders
                .iter()
                .map(PathBuf::from),
        );
        folders
    }

    /// Re-reads the monitors shortly after one is plugged in or out, if
    /// the page is shown (it re-reads when shown anyway).
    fn watch_hotplug(self: &Rc<Self>) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let monitors = display.monitors();
        let weak = Rc::downgrade(self);
        let handler = monitors.connect_items_changed(move |_, _, _, _| {
            let Some(state) = weak.upgrade() else { return };
            if !state.monitor_row.is_mapped() {
                return; // the page re-reads when it is shown
            }
            let again = Rc::downgrade(&state);
            state.hotplug_debounce.schedule(HOTPLUG_DELAY, move || {
                if let Some(state) = again.upgrade() {
                    state.load_monitors();
                }
            });
        });
        self.hotplug.replace(Some((monitors, handler)));
    }

    /// Reads monitors and the active wallpapers off the main thread.
    fn load_monitors(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let epoch = self.active_epoch.get();
        task::read(
            || Ok((hypr::monitors(), hyprpaper::list_active())),
            move |result| {
                let (monitors, active) =
                    result.unwrap_or_else(|err: String| (Err(err.clone()), Err(err)));
                let Some(state) = weak.upgrade() else { return };
                match monitors {
                    Ok(list) => {
                        *state.monitors.borrow_mut() = list.into_iter().map(|m| m.name).collect()
                    }
                    Err(err) => state.ctx.error(&format!("Could not list monitors: {err}")),
                }
                match active {
                    // A wallpaper set since this read started is newer.
                    Ok(_) if state.active_epoch.get() != epoch => {}
                    Ok(list) => *state.active.borrow_mut() = list.into_iter().collect(),
                    Err(err) => eprintln!("hyprland-settings: hyprpaper listactive: {err}"),
                }
                state.fill_monitor_row();
                state.mark_active();
            },
        );
    }

    fn fill_monitor_row(&self) {
        let chosen = self.ctx.store.get().wallpaper.monitor.clone();
        let mut names = self.monitors.borrow().clone();
        if !chosen.is_empty() && !names.contains(&chosen) {
            names.push(chosen.clone()); // keep a disconnected choice visible
        }
        let mut labels = vec!["All monitors".to_owned()];
        labels.extend(names.iter().cloned());
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let index = names.iter().position(|n| *n == chosen).map_or(0, |i| i + 1);
        let row = &self.monitor_row;
        self.filling.set(true);
        ui::set_combo_items(row, &refs);
        row.set_selected(index as u32);
        self.filling.set(false);
        self.monitor_names.replace(names);
        row.set_sensitive(true);
    }

    fn monitor_picked(&self, selected: u32) {
        if self.filling.get() {
            return;
        }
        let monitor = match selected {
            0 | gtk::INVALID_LIST_POSITION => String::new(),
            i => self
                .monitor_names
                .borrow()
                .get(i as usize - 1)
                .cloned()
                .unwrap_or_default(),
        };
        self.ctx.store.update(|s| s.wallpaper.monitor = monitor);
        self.mark_active();
    }

    fn refresh_folders(self: &Rc<Self>) {
        for row in self.folder_rows.take() {
            self.folders_group.remove(&row);
        }
        let mut rows = Vec::new();
        // Paths are plain text (a folder may be called "Tom & Jerry").
        let pictures = adw::ActionRow::builder()
            .title(system::display_path(&system::pictures_dir()))
            .subtitle("Always included")
            .use_markup(false)
            .build();
        pictures.add_prefix(&gtk::Image::from_icon_name("folder-pictures-symbolic"));
        rows.push(pictures);
        let mut checks = Vec::new();
        for folder in self.ctx.store.get().wallpaper.folders.clone() {
            let path = PathBuf::from(&folder);
            let row = adw::ActionRow::builder()
                .title(system::display_path(&path))
                .use_markup(false)
                .build();
            checks.push((row.downgrade(), path));
            row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
            let remove = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text("Remove folder")
                .valign(gtk::Align::Center)
                .build();
            remove.add_css_class("flat");
            remove.update_property(&[gtk::accessible::Property::Label("Remove folder")]);
            let state = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                let Some(state) = state.upgrade() else { return };
                state
                    .ctx
                    .store
                    .update(|s| s.wallpaper.folders.retain(|f| *f != folder));
                state.refresh_folders();
                state.rescan();
            });
            row.add_suffix(&remove);
            rows.push(row);
        }
        for row in &rows {
            self.folders_group.add(row);
        }
        self.folder_rows.replace(rows);
        // A stat can hang on an unreachable network folder: check off the
        // main thread.
        let paths: Vec<PathBuf> = checks.iter().map(|(_, path)| path.clone()).collect();
        task::read(
            move || Ok(paths.iter().map(|p| p.is_dir()).collect::<Vec<_>>()),
            move |found| {
                for ((row, _), found) in checks.iter().zip(found.unwrap_or_default()) {
                    if let (false, Some(row)) = (found, row.upgrade()) {
                        row.set_subtitle("Folder not found");
                    }
                }
            },
        );
    }

    /// Lists images off the main thread, then fills the grid and starts
    /// the thumbnail loaders.
    fn rescan(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let folders = self.folders();
        let weak = Rc::downgrade(self);
        task::read(
            move || Ok(thumbnails::scan(&folders)),
            move |images| {
                let Some(state) = weak.upgrade() else { return };
                if state.generation.get() == generation {
                    state.fill_grid(images.unwrap_or_default(), generation);
                }
            },
        );
    }

    fn fill_grid(self: &Rc<Self>, images: Vec<PathBuf>, generation: u64) {
        self.grid.remove_all();
        self.tiles.borrow_mut().clear();
        self.empty.set_visible(images.is_empty());
        self.empty
            .set_label("No images found. Add a folder with the button above, or choose a file.");

        let mut queue = VecDeque::new();
        for path in images {
            let (tile, picture, spinner) = self.tile(&path);
            self.grid.append(&tile);
            self.tiles.borrow_mut().insert(path.clone(), tile);
            queue.push_back((path, picture, spinner));
        }
        self.mark_active();

        let queue = Rc::new(RefCell::new(queue));
        for _ in 0..THUMB_WORKERS {
            let queue = queue.clone();
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                loop {
                    let Some((path, picture, spinner)) = queue.borrow_mut().pop_front() else {
                        break;
                    };
                    if weak
                        .upgrade()
                        .is_none_or(|s| s.generation.get() != generation)
                    {
                        break;
                    }
                    let result = gio::spawn_blocking(move || thumbnails::load(&path))
                        .await
                        .unwrap_or_else(|_| Err("thumbnail panicked".into()));
                    spinner.set_visible(false);
                    match result {
                        Ok(texture) => picture.set_paintable(Some(&texture)),
                        Err(err) => {
                            eprintln!("hyprland-settings: {err}");
                            picture.set_visible(false);
                        }
                    }
                }
            });
        }
    }

    /// One grid tile: picture with a spinner on top until it loads.
    fn tile(self: &Rc<Self>, path: &Path) -> (gtk::Button, gtk::Picture, adw::Spinner) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .width_request(160)
            .height_request(100)
            .build();
        let fallback = gtk::Image::builder()
            .icon_name("image-x-generic-symbolic")
            .pixel_size(32)
            .build();
        let backdrop = gtk::Box::builder()
            .width_request(160)
            .height_request(100)
            .build();
        backdrop.add_css_class("thumb-fallback");
        backdrop.append(&fallback);
        fallback.set_hexpand(true);
        let spinner = adw::Spinner::builder()
            .width_request(24)
            .height_request(24)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&backdrop));
        overlay.add_overlay(&picture);
        overlay.add_overlay(&spinner);
        let button = gtk::Button::builder()
            .child(&overlay)
            .tooltip_text(&name)
            .build();
        button.add_css_class("wallpaper-thumb");
        button.add_css_class("flat");
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        let state = Rc::downgrade(self);
        let path = path.to_owned();
        button.connect_clicked(move |_| {
            if let Some(state) = state.upgrade() {
                state.apply(path.clone());
            }
        });
        (button, picture, spinner)
    }

    /// Outlines the tiles showing on the selected monitor(s).
    fn mark_active(&self) {
        let active = self.active.borrow();
        let targets = self.targets();
        for (path, tile) in self.tiles.borrow().iter() {
            let shown = path.to_str().is_some_and(|p| {
                targets
                    .iter()
                    .any(|t| active.get(t).is_some_and(|a| a == p))
            });
            if shown {
                tile.add_css_class("active");
            } else {
                tile.remove_css_class("active");
            }
        }
    }

    /// Sets the wallpaper on the chosen monitor(s).
    fn apply(self: &Rc<Self>, path: PathBuf) {
        self.apply_to(path, self.targets());
    }

    /// Sets the wallpaper live and persists it, off the main thread.
    fn apply_to(self: &Rc<Self>, path: PathBuf, targets: Vec<String>) {
        let Some(path_str) = path.to_str().map(str::to_owned) else {
            return self.ctx.error("Wallpaper path is not valid UTF-8");
        };
        if !validate::wallpaper_path(&path_str) {
            return self.ctx.error(&format!(
                "Unsupported wallpaper path ({}): {path_str}",
                validate::WALLPAPER_PATH_RULE
            ));
        }
        let settings = self.ctx.store.get().wallpaper.clone();
        let fit = FitMode::from_config(&settings.fit_mode);
        let lock = settings.lock_screen;
        let weak = Rc::downgrade(self);
        let job_targets = targets.clone();
        task::run(
            move || hyprpaper::apply(&job_targets, &path, fit, lock),
            move |result| {
                let Some(state) = weak.upgrade() else { return };
                let lock_screen = match result {
                    Ok(lock_screen) => lock_screen,
                    Err(err) => {
                        return state.ctx.error(&format!("Could not set wallpaper: {err}"));
                    }
                };
                {
                    let mut active = state.active.borrow_mut();
                    for monitor in &targets {
                        active.insert(monitor.clone(), path_str.clone());
                    }
                }
                state.active_epoch.set(state.active_epoch.get() + 1);
                state.mark_active();
                match lock_screen {
                    None => state.ctx.toast("Wallpaper set"),
                    Some(Ok(0)) => state
                        .ctx
                        .toast("Wallpaper set; hyprlock.conf has no matching background block"),
                    Some(Ok(_)) => state.ctx.toast("Wallpaper and lock screen set"),
                    Some(Err(err)) => state
                        .ctx
                        .error(&format!("Wallpaper set, but not on the lock screen: {err}")),
                }
            },
        );
    }

    /// Re-applies each chosen monitor's own wallpaper after a fit change
    /// (with "All monitors", they may differ).
    fn reapply(self: &Rc<Self>) {
        let mut by_image: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for monitor in self.targets() {
            if let Some(path) = self.active.borrow().get(&monitor) {
                by_image.entry(path.clone()).or_default().push(monitor);
            }
        }
        for (path, monitors) in by_image {
            self.apply_to(PathBuf::from(path), monitors);
        }
    }

    fn choose_file(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Images"));
        for ext in thumbnails::EXTENSIONS {
            filter.add_suffix(ext);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Choose a wallpaper")
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .initial_folder(&gio::File::for_path(system::pictures_dir()))
            .build();
        let window = self.ctx.window();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(file) = dialog.open_future(window.as_ref()).await else {
                return;
            };
            let (Some(state), Some(path)) = (weak.upgrade(), file.path()) else {
                return;
            };
            state.apply(path);
        });
    }

    fn add_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title("Add a wallpaper folder")
            .modal(true)
            .build();
        let window = self.ctx.window();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(folder) = dialog.select_folder_future(window.as_ref()).await else {
                return;
            };
            let (Some(state), Some(path)) = (weak.upgrade(), folder.path()) else {
                return;
            };
            let Some(text) = path.to_str().map(str::to_owned) else {
                return state.ctx.error("Folder path is not valid UTF-8");
            };
            if !validate::path(&text) {
                return state.ctx.error(&format!("Unsupported folder path: {text}"));
            }
            if path == system::pictures_dir() {
                return state.ctx.toast("~/Pictures is always included");
            }
            let added = state.ctx.store.update(|s| {
                if !s.wallpaper.folders.contains(&text) {
                    s.wallpaper.folders.push(text.clone());
                }
            });
            if added {
                state.refresh_folders();
                state.rescan();
            }
        });
    }
}
