//! Wallpaper: a thumbnail grid of `~/Pictures` and user-added folders,
//! applied through hyprpaper IPC and persisted to hyprpaper.conf (and
//! optionally the hyprlock background).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::{Ctx, Page};
use crate::hypr::{self, validate};
use crate::hyprpaper::{self, FitMode};
use crate::thumbnails::{self, Image};
use crate::{system, task, ui};

pub const PAGE: Page = Page {
    id: "wallpaper",
    title: "Wallpaper",
    icon: "preferences-desktop-wallpaper-symbolic",
    keywords: &[
        "background",
        "desktop",
        "images",
        "pictures",
        "photos",
        "folders",
        "lock screen",
        "lockscreen",
        "fit",
        "stretch",
        "hyprpaper",
    ],
    build,
};

/// For a monitor that hyprpaper.conf names by a part of its description, or
/// while hyprpaper does not run.
const SHOWN_AFTER_RESTART: &str = "Saved; it shows after hyprpaper restarts";
/// See `FitMode::works_live`.
const FIT_AFTER_RESTART: &str = "Hyprpaper stretches it after its next start";

/// The smallest tile. Two fit beside each other in the narrowest window, 360 px.
const TILE: (i32, i32) = (150, 100);
/// Thumbnails decoded at once.
const THUMB_WORKERS: usize = 4;

struct State {
    ctx: Rc<Ctx>,
    /// Connected outputs, from `hyprctl monitors -j`.
    monitors: RefCell<Vec<String>>,
    /// Output → image without symlinks, from `hyprctl hyprpaper listactive`.
    active: RefCell<HashMap<String, PathBuf>>,
    /// Bumped when a wallpaper is set (or fails, maybe half way), so a
    /// monitor read that started before does not put the old image back in
    /// `active`.
    active_epoch: Cell<u64>,
    monitor_reads: ui::Reads,
    monitor_row: adw::ComboRow,
    /// Output names behind `monitor_row`'s items after "All monitors".
    monitor_names: RefCell<Vec<String>>,
    /// Set while `monitor_row` is filled from code.
    updating: Cell<bool>,
    /// Re-reads the monitors on hotplug.
    hotplug: RefCell<Option<ui::MonitorWatch>>,
    grid: gtk::FlowBox,
    empty: gtk::Label,
    folders_group: adw::PreferencesGroup,
    /// `~/Pictures`, always the first folder.
    pictures_row: adw::ActionRow,
    /// The added folders, each with its remove button.
    folder_rows: RefCell<Vec<(adw::ActionRow, gtk::Button)>>,
    tiles: RefCell<Vec<(Image, gtk::Button)>>,
    scans: ui::Reads,
    /// Bumped on every rescan so stale thumbnail loaders stop.
    generation: Cell<u64>,
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let (page, state) = new_page(ctx);
    // Monitors, the active wallpapers and the images change outside the app:
    // read them on every visit. The handler owns the state.
    let visit = move || {
        state.load_monitors();
        state.rescan();
    };
    ui::on_visit(&page, visit, || {});
    page.upcast()
}

fn new_page(ctx: &Rc<Ctx>) -> (adw::PreferencesPage, Rc<State>) {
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
    // The keyboard focuses the box around a tile, not the tile: Enter there
    // does what a click on the tile does.
    grid.connect_child_activated(|_, item| {
        if let Some(tile) = item.child().and_downcast::<gtk::Button>() {
            tile.emit_clicked();
        }
    });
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
    // Paths are plain text (a folder may be called "Tom & Jerry").
    let pictures_row = adw::ActionRow::builder()
        .title(system::display_path(&system::pictures_dir()))
        .subtitle("Always included")
        .use_markup(false)
        .build();
    pictures_row.add_prefix(&gtk::Image::from_icon_name("folder-pictures-symbolic"));
    folders_group.add(&pictures_row);
    page.add(&folders_group);

    let state = Rc::new(State {
        ctx: ctx.clone(),
        monitors: RefCell::default(),
        active: RefCell::default(),
        active_epoch: Cell::new(0),
        monitor_reads: ui::Reads::default(),
        monitor_row: monitor_row.clone(),
        monitor_names: RefCell::default(),
        updating: Cell::new(false),
        hotplug: RefCell::default(),
        grid,
        empty,
        folders_group,
        pictures_row,
        folder_rows: RefCell::default(),
        tiles: RefCell::default(),
        scans: ui::Reads::default(),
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
                state.apply_fit(fit);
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
    {
        let weak = Rc::downgrade(&state);
        let watch = ui::MonitorWatch::new(&state.monitor_row, move || {
            if let Some(state) = weak.upgrade() {
                state.load_monitors();
            }
        });
        state.hotplug.replace(watch);
    }

    state.refresh_folders();
    (page, state)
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

    /// Reads monitors and the active wallpapers off the main thread.
    fn load_monitors(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let epoch = self.active_epoch.get();
        let read = self.monitor_reads.start();
        task::read(
            || {
                let real = |(monitor, path): (String, String)| {
                    (monitor, system::real_path(Path::new(&path)))
                };
                let active = hyprpaper::list_active()
                    .map(|list| list.into_iter().map(real).collect::<HashMap<_, _>>());
                Ok((hypr::monitors(), active))
            },
            move |result| {
                let (monitors, active) =
                    result.unwrap_or_else(|err: String| (Err(err.clone()), Err(err)));
                let Some(state) = weak.upgrade() else { return };
                if !state.monitor_reads.is_newest(read) {
                    return;
                }
                match monitors {
                    Ok(list) => {
                        *state.monitors.borrow_mut() = list.into_iter().map(|m| m.name).collect()
                    }
                    Err(err) => state.ctx.error(&format!("Could not list monitors: {err}")),
                }
                match active {
                    // A wallpaper set since this read started is newer.
                    Ok(_) if state.active_epoch.get() != epoch => {}
                    Ok(active) => *state.active.borrow_mut() = active,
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
        self.updating.set(true);
        ui::set_combo_items(row, &refs);
        row.set_selected(index as u32);
        self.updating.set(false);
        self.monitor_names.replace(names);
        row.set_sensitive(true);
    }

    fn monitor_picked(&self, selected: u32) {
        if self.updating.get() {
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
        for (row, _) in self.folder_rows.take() {
            self.folders_group.remove(&row);
        }
        let mut rows = Vec::new();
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
            remove.connect_clicked(move |button| {
                let Some(state) = state.upgrade() else { return };
                state
                    .ctx
                    .store
                    .update(|s| s.wallpaper.folders.retain(|f| *f != folder));
                state.remove_folder_row(button);
                state.rescan();
            });
            row.add_suffix(&remove);
            self.folders_group.add(&row);
            rows.push((row, remove));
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

    /// Takes out the row of a remove button. The focus goes to the folder
    /// that takes its place, else to the one above: GTK would move it to
    /// the first folder.
    fn remove_folder_row(&self, button: &gtk::Button) {
        let mut rows = self.folder_rows.borrow_mut();
        let Some(index) = rows.iter().position(|(_, b)| b == button) else {
            return;
        };
        let (row, _) = rows.remove(index);
        match rows.get(index).or(rows.last()) {
            Some((_, next)) => next.grab_focus(),
            None => self.pictures_row.grab_focus(),
        };
        self.folders_group.remove(&row);
    }

    /// Lists images off the main thread. New or changed ones, or fewer,
    /// fill the grid again.
    fn rescan(self: &Rc<Self>) {
        let scan = self.scans.start();
        let folders = self.folders();
        let weak = Rc::downgrade(self);
        task::read(
            move || Ok(thumbnails::scan(&folders)),
            move |images| {
                let Some(state) = weak.upgrade() else { return };
                let images: Vec<Image> = images.unwrap_or_default();
                let same = || {
                    let tiles = state.tiles.borrow();
                    !images.is_empty() && images.iter().eq(tiles.iter().map(|(image, _)| image))
                };
                if state.scans.is_newest(scan) && !same() {
                    state.fill_grid(images);
                }
            },
        );
    }

    /// Shows `images` and starts the thumbnail loaders.
    fn fill_grid(self: &Rc<Self>, images: Vec<Image>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.grid.remove_all();
        self.empty.set_visible(images.is_empty());
        self.empty
            .set_label("No images found. Add a folder with the button above, or choose a file.");

        let mut queue = VecDeque::new();
        let mut tiles = Vec::new();
        for image in images {
            let (tile, picture, spinner) = self.tile(&image.path);
            self.grid.append(&tile);
            queue.push_back((image.path.clone(), picture, spinner));
            tiles.push((image, tile));
        }
        self.tiles.replace(tiles);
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
            .width_request(TILE.0)
            .height_request(TILE.1)
            .build();
        let fallback = gtk::Image::builder()
            .icon_name("image-x-generic-symbolic")
            .pixel_size(32)
            .build();
        let backdrop = gtk::Box::builder()
            .width_request(TILE.0)
            .height_request(TILE.1)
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
            // The box around it has the focus: one Tab stop, not two.
            .focusable(false)
            .build();
        button.add_css_class("wallpaper-thumb");
        button.add_css_class("flat");
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        let state = Rc::downgrade(self);
        let path = path.to_owned();
        button.connect_clicked(move |button| {
            if let Some(item) = button.parent() {
                item.grab_focus(); // as a click on any button does
            }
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
        for (image, tile) in self.tiles.borrow().iter() {
            if targets.iter().any(|t| active.get(t) == Some(&image.real)) {
                tile.add_css_class("active");
            } else {
                tile.remove_css_class("active");
            }
        }
    }

    /// Sets the wallpaper on the chosen monitor(s), live and persisted, off
    /// the main thread; as the hyprlock background too if that is on.
    fn apply(self: &Rc<Self>, path: PathBuf) {
        let Some(path_str) = path.to_str() else {
            return self.ctx.error("Wallpaper path is not valid UTF-8");
        };
        if !validate::wallpaper_path(path_str) {
            return self.ctx.error(&format!(
                "Unsupported wallpaper path ({}): {path_str}",
                validate::WALLPAPER_PATH_RULE
            ));
        }
        let (fit, lock_screen) = {
            let wallpaper = &self.ctx.store.get().wallpaper;
            let fit = FitMode::from_config(&wallpaper.fit_mode);
            (fit, wallpaper.lock_screen)
        };
        // Numbered now, in click order: only the newest pick for a monitor
        // is applied and saved, however the workers interleave.
        let pick = hyprpaper::pick(self.targets(), fit, lock_screen);
        let weak = Rc::downgrade(self);
        task::run(
            move || hyprpaper::apply(&pick, &path).map(|a| (a, system::real_path(&path))),
            move |result| {
                let Some(state) = weak.upgrade() else { return };
                let (applied, image) = match result {
                    Ok(applied) => applied,
                    Err(err) => {
                        // Some monitors may have changed before the error: read
                        // what shows now, and drop a read from before.
                        state.active_epoch.set(state.active_epoch.get() + 1);
                        state.load_monitors();
                        return state.ctx.error(&format!("Could not set wallpaper: {err}"));
                    }
                };
                let restart = !applied.after_restart.is_empty();
                if applied.monitors.is_empty() && !restart && applied.lock_screen.is_none() {
                    return; // newer picks replaced all of it
                }
                {
                    let mut active = state.active.borrow_mut();
                    for monitor in applied.monitors {
                        active.insert(monitor, image.clone());
                    }
                }
                state.active_epoch.set(state.active_epoch.get() + 1);
                state.mark_active();
                match applied.lock_screen {
                    None => state.ctx.toast("Wallpaper set"),
                    Some(Ok(0)) => state
                        .ctx
                        .toast("Wallpaper set; hyprlock.conf has no matching background block"),
                    Some(Ok(_)) => state.ctx.toast("Wallpaper and lock screen set"),
                    Some(Err(err)) => state
                        .ctx
                        .error(&format!("Wallpaper set, but not on the lock screen: {err}")),
                }
                if restart {
                    state.ctx.toast(SHOWN_AFTER_RESTART);
                } else if applied.fit_after_restart {
                    state.ctx.toast(FIT_AFTER_RESTART);
                }
            },
        );
    }

    /// Gives the wallpapers of the chosen monitor(s) a new fit, off the main
    /// thread. Not a new pick: images and lock screen stay.
    fn apply_fit(&self, fit: FitMode) {
        let pick = hyprpaper::pick_fit(self.targets(), fit);
        let ctx = Rc::downgrade(&self.ctx);
        task::run(
            move || hyprpaper::apply_fit(&pick),
            move |result| {
                let Some(ctx) = ctx.upgrade() else { return };
                match result {
                    Ok(true) => ctx.toast("Fit set"),
                    Ok(false) => ctx.toast(SHOWN_AFTER_RESTART),
                    Err(err) => ctx.error(&format!("Fit: {err}")),
                }
            },
        );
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

#[cfg(test)]
mod tests {
    use gtk::prelude::GtkWindowExt;

    use super::super::testing::{self, find, row, stub, wait};
    use super::*;

    /// The settings and hypr configs of a scratch folder: DP-3 is chosen,
    /// with the lock screen switch on.
    fn scratch(name: &str) -> PathBuf {
        let dir = system::scratch_dir(name);
        let (settings, hypr) = (
            dir.join("config/hyprland-settings"),
            dir.join("config/hypr"),
        );
        std::fs::create_dir_all(&settings).unwrap();
        std::fs::create_dir_all(&hypr).unwrap();
        let json = serde_json::json!({ "wallpaper": {
            "monitor": "DP-3", "lock_screen": true, "folders": ["/no/a", "/no/b", "/no/c"]
        }});
        std::fs::write(settings.join("settings.json"), json.to_string()).unwrap();
        std::fs::write(hypr.join("hyprlock.conf"), LOCK).unwrap();
        std::fs::write(hypr.join("hyprpaper.conf"), PAPER).unwrap();
        // Lists the wallpapers in `active`, else hyprpaper is not running.
        stub(
            &dir,
            "hyprctl",
            "cd \"$XDG_CONFIG_HOME\"\ncase \"$*\" in\n\
             *monitors*) echo '[{\"name\":\"DP-3\",\"description\":\"ASUS VG N2\"}]';;\n\
             *) [ -e active ] || { echo \"error: can't send\"; exit 1; }\n\
             case \"$*\" in *listactive) cat active;; *) echo \"$@\" >> log; echo ok;; esac;;\nesac",
        );
        dir
    }

    const LOCK: &str = "background {\n    monitor = DP-3\n    path = /lock.png\n}\n";
    const PAPER: &str =
        "wallpaper {\n    monitor = DP-3\n    path = /w/a.png\n    fit_mode = cover\n}\n";

    /// A new fit is saved whether hyprpaper runs or not, and the lock
    /// screen stays as it is.
    #[test]
    fn the_fit_is_saved_without_hyprpaper() {
        let dir = scratch("fit");
        system::gtk_child("pages::wallpaper::tests::child_fit", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_fit_is_saved_without_hyprpaper"]
    fn child_fit() {
        let page = build(&testing::ctx());
        let fit: adw::ComboRow = row(&page, "Fit");
        let read = |name: &str| {
            let path = system::hypr_dir().parent().unwrap().join(name);
            std::fs::read_to_string(path).unwrap_or_default()
        };
        let write = |name: &str, text: &str| {
            std::fs::write(system::hypr_dir().parent().unwrap().join(name), text).unwrap();
        };
        let saved =
            |mode: &str| wait(|| read("hypr/hyprpaper.conf") == PAPER.replace("cover", mode));

        fit.set_selected(1);
        assert!(saved("contain"), "{}", read("hypr/hyprpaper.conf"));
        // It runs, but shows nothing on DP-3.
        write("active", "DP-4: /w/b.png\n");
        fit.set_selected(2);
        assert!(saved("tile"), "{}", read("hypr/hyprpaper.conf"));
        assert_eq!(read("log"), "");
        // The image on screen, which another tool set, gets the fit too.
        write("active", "DP-3: /tmp/c.png\n");
        fit.set_selected(3);
        assert!(saved("fill"), "{}", read("hypr/hyprpaper.conf"));
        assert!(wait(|| !read("log").is_empty()));
        assert_eq!(read("log"), "hyprpaper wallpaper DP-3,c.png,stretch\n");

        // A block that names the monitor by description is its block too.
        let block = |mode: &str| {
            let block = PAPER.replace("DP-3", "desc:ASUS VG N2");
            block.replace("cover", mode)
        };
        write("hypr/hyprpaper.conf", &block("tile"));
        write("log", "");
        fit.set_selected(0);
        let requests = "hyprpaper wallpaper DP-3,c.png,cover\n\
                        hyprpaper wallpaper desc:ASUS VG N2,c.png,cover\n";
        assert!(wait(|| read("log") == requests), "{}", read("log"));
        assert_eq!(read("hypr/hyprpaper.conf"), block("cover"));
        assert_eq!(read("hypr/hyprlock.conf"), LOCK);
    }

    /// A pick is saved while hyprpaper does not run, for its next start, and
    /// goes on the lock screen.
    #[test]
    fn a_pick_is_saved_without_hyprpaper() {
        let dir = scratch("pick");
        system::gtk_child("pages::wallpaper::tests::child_pick", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_pick_is_saved_without_hyprpaper"]
    fn child_pick() {
        let hypr = system::hypr_dir();
        let image = hypr.join("new.png");
        std::fs::write(&image, "").unwrap();
        let pick = hyprpaper::pick(vec!["DP-3".into()], FitMode::from_config("tile"), true);
        let applied = hyprpaper::apply(&pick, &image).unwrap();
        assert!(applied.monitors.is_empty());
        assert_eq!(applied.after_restart, ["DP-3"]);
        assert_eq!(applied.lock_screen, Some(Ok(1)));
        let image = image.to_str().unwrap();
        let saved = |name: &str| std::fs::read_to_string(hypr.join(name)).unwrap();
        let paper = PAPER.replace("/w/a.png", image).replace("cover", "tile");
        assert_eq!(saved("hyprpaper.conf"), paper);
        assert_eq!(saved("hyprlock.conf"), LOCK.replace("/lock.png", image));

        // It runs: a stretched image shows, but as Cover until the next start.
        std::fs::write(hypr.join("../active"), format!("DP-3: {image}\n")).unwrap();
        for (fit, live) in [("cover", true), ("fill", false)] {
            let fit = FitMode::from_config(fit);
            let pick = hyprpaper::pick(vec!["DP-3".into()], fit, false);
            let applied = hyprpaper::apply(&pick, Path::new(image)).unwrap();
            assert_eq!(applied.monitors, ["DP-3"]);
            assert_eq!(applied.fit_after_restart, !live);
            let pick = hyprpaper::pick_fit(vec!["DP-3".into()], fit);
            assert_eq!(hyprpaper::apply_fit(&pick), Ok(live));
        }
    }

    /// The outline finds an image that hyprpaper names by another path, and
    /// the grid keeps its tiles until the images change.
    #[test]
    fn the_grid_follows_links_and_new_images() {
        let dir = scratch("grid");
        system::gtk_child("pages::wallpaper::tests::child_grid", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_grid_follows_links_and_new_images"]
    fn child_grid() {
        let config = system::hypr_dir().parent().unwrap().to_owned();
        let (images, link) = (config.join("images"), config.join("link"));
        std::fs::create_dir(&images).unwrap();
        std::os::unix::fs::symlink(&images, &link).unwrap();
        std::fs::write(images.join("a.png"), "").unwrap();
        let real = system::real_path(&images.join("a.png"));
        std::fs::write(config.join("active"), format!("DP-3: {}\n", real.display())).unwrap();

        let ctx = testing::ctx();
        let folder = link.to_str().unwrap().to_owned();
        ctx.store.update(|s| s.wallpaper.folders = vec![folder]);
        let state = new_page(&ctx).1;
        let tile = |name: &str| {
            let tiles = state.tiles.borrow();
            let mut tiles = tiles.iter();
            let tile = tiles.find(|(image, _)| image.path == link.join(name));
            tile.map(|(_, tile)| tile.clone())
        };
        state.load_monitors();
        state.rescan();
        assert!(wait(
            || tile("a.png").is_some_and(|t| t.has_css_class("active"))
        ));

        let (first, generation) = (tile("a.png"), state.generation.get());
        state.rescan();
        std::thread::sleep(std::time::Duration::from_millis(200));
        while glib::MainContext::default().iteration(false) {}
        assert_eq!((tile("a.png"), state.generation.get()), (first, generation));
        std::fs::write(images.join("b.png"), "").unwrap();
        state.rescan();
        assert!(wait(|| tile("b.png").is_some()));
        assert!(tile("a.png").unwrap().has_css_class("active"));
        assert!(!tile("b.png").unwrap().has_css_class("active"));
    }

    /// Tab stops at a tile once, Enter there picks its image, and so does a
    /// click, which moves the focus too.
    #[test]
    fn a_tile_takes_one_tab_stop() {
        let dir = scratch("tab");
        system::gtk_child("pages::wallpaper::tests::child_tab", &dir);
    }

    #[test]
    #[ignore = "run in a child process by a_tile_takes_one_tab_stop"]
    fn child_tab() {
        let (page, state) = new_page(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        let folder = system::hypr_dir();
        for name in ["a.png", "b.png"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        state.fill_grid(thumbnails::scan(std::slice::from_ref(&folder)));
        let items = find::<gtk::FlowBoxChild>(&state.grid);
        assert_eq!(items.len(), 2);
        for item in &items {
            // Tab moves only in a window that is shown.
            let stops = find::<gtk::Widget>(item).into_iter();
            let stops: Vec<_> = stops.filter(|w| w.is_focusable()).collect();
            assert_eq!(stops, [item.clone().upcast::<gtk::Widget>()]);
        }
        let saved = |name: &str| {
            let paper = std::fs::read_to_string(folder.join("hyprpaper.conf"));
            paper.unwrap().contains(folder.join(name).to_str().unwrap())
        };
        items[1].grab_focus();
        items[1].activate();
        assert!(wait(|| saved("b.png")));
        find::<gtk::Button>(&items[0])[0].emit_clicked();
        assert!(wait(|| saved("a.png")));
        let focus = GtkWindowExt::focus(&window);
        assert_eq!(focus.as_ref(), Some(items[0].upcast_ref()));
    }

    /// Removing a folder keeps the focus where the folder was.
    #[test]
    fn removing_a_folder_focuses_the_one_in_its_place() {
        let dir = scratch("folders");
        system::gtk_child("pages::wallpaper::tests::child_remove_folder", &dir);
    }

    #[test]
    #[ignore = "run in a child process by removing_a_folder_focuses_the_one_in_its_place"]
    fn child_remove_folder() {
        let page = build(&testing::ctx());
        let window = adw::Window::builder().content(&page).build(); // never shown
        let remove = |folder: &str| {
            let row: adw::ActionRow = row(&page, folder);
            let button = find::<gtk::Button>(&row).remove(0);
            button.grab_focus();
            button.emit_clicked();
            let focus = GtkWindowExt::focus(&window).unwrap();
            assert_eq!(focus.is::<gtk::Button>(), folder != "/no/a");
            let row = focus.ancestor(adw::ActionRow::static_type()).unwrap();
            row.downcast::<adw::ActionRow>().unwrap().title()
        };
        assert_eq!(remove("/no/b"), "/no/c");
        assert_eq!(remove("/no/c"), "/no/a");
        let pictures = system::display_path(&system::pictures_dir());
        assert_eq!(remove("/no/a"), pictures);
    }
}
