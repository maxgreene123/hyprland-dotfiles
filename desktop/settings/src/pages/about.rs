//! About: what this computer runs on, read from `/etc/os-release`,
//! `/proc`, DRM sysfs (named through `pci.ids`), `hyprctl version -j` and
//! `quickshell --version`, with a button that copies it all as text.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use adw::prelude::*;
use gtk::{gio, glib};

use super::{Ctx, Page};
use crate::{hypr, system, task, ui};

pub const PAGE: Page = Page {
    id: "about",
    title: "About",
    icon: "help-about-symbolic",
    keywords: &[
        "system information",
        "copy details",
        "version",
        "hardware",
        "specs",
        "cpu",
        "processor",
        "gpu",
        "graphics card",
        "memory",
        "ram",
        "disk space",
        "storage",
        "kernel",
        "operating system",
        "linux",
        "hyprland",
        "quickshell",
        "computer name",
        "device name",
        "hostname",
        "uptime",
        "up time",
    ],
    build,
};

const PCI_IDS: &str = "/usr/share/hwdata/pci.ids";

/// `(PRETTY_NAME or NAME, LOGO)` from os-release.
fn os_release(text: &str) -> (String, Option<String>) {
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches('"').to_owned())
            .filter(|v| !v.is_empty())
    };
    (
        value("PRETTY_NAME")
            .or_else(|| value("NAME"))
            .unwrap_or_else(|| "Linux".into()),
        value("LOGO"),
    )
}

/// `(model, cores, threads)` from /proc/cpuinfo.
fn cpu_info(text: &str) -> (String, usize, usize) {
    let mut model = String::new();
    let mut threads = 0;
    let mut cores = BTreeSet::new();
    let mut physical = String::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "processor" => threads += 1,
            "model name" if model.is_empty() => model = value.to_owned(),
            "physical id" => physical = value.to_owned(),
            "core id" => {
                cores.insert((physical.clone(), value.to_owned()));
            }
            _ => {}
        }
    }
    let cores = if cores.is_empty() {
        threads
    } else {
        cores.len()
    };
    (model, cores, threads)
}

fn cpu_label(model: &str, cores: usize, threads: usize) -> String {
    let (cores, threads) = (count(cores as u64, "core"), count(threads as u64, "thread"));
    format!("{model} ({cores}, {threads})")
}

/// The device name from `pci.ids` for `vendor`/`device` (hex, no `0x`).
fn pci_name(ids: &str, vendor: &str, device: &str) -> Option<String> {
    let mut in_vendor = false;
    for line in ids.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            in_vendor = line
                .get(..4)
                .is_some_and(|id| id.eq_ignore_ascii_case(vendor));
            continue;
        }
        if in_vendor && !line.starts_with("\t\t") {
            let entry = &line[1..];
            if entry
                .get(..4)
                .is_some_and(|id| id.eq_ignore_ascii_case(device))
            {
                return Some(entry[4..].trim().to_owned());
            }
        }
    }
    None
}

/// "Navi 48 [Radeon RX 9070 XT]" reads better as "Radeon RX 9070 XT
/// (Navi 48)".
fn gpu_label(vendor: &str, name: &str) -> String {
    let brand = match vendor {
        "1002" => "AMD ",
        "10de" => "NVIDIA ",
        "8086" => "Intel ",
        _ => "",
    };
    match (name.find('['), name.rfind(']')) {
        (Some(open), Some(close)) if open < close => {
            let code = name[..open].trim();
            let product = &name[open + 1..close];
            if code.is_empty() {
                format!("{brand}{product}")
            } else {
                format!("{brand}{product} ({code})")
            }
        }
        _ => format!("{brand}{name}"),
    }
}

/// "Quickshell 0.3.2 (revision …)" → "0.3.2".
fn quickshell_version(text: &str) -> Option<String> {
    let first = text.lines().next()?.trim();
    let rest = first.strip_prefix("Quickshell").unwrap_or(first).trim();
    let version = rest.split(" (").next()?.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

/// "1 core", "2 cores".
fn count(n: u64, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn uptime_text(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(count(days, "day"));
    }
    if hours > 0 {
        parts.push(count(hours, "hour"));
    }
    if days == 0 {
        parts.push(count(minutes, "minute"));
    }
    parts.join(", ")
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
}

fn sysfs(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name))
        .ok()
        .map(|s| s.trim().trim_start_matches("0x").to_lowercase())
}

/// `(vendor, device)` → name from `pci.ids`, `None` if it is not listed.
/// `pci.ids` is 1.3 MB and the page re-reads everything else on every
/// visit, so it is read only for ids not looked up before.
static PCI_NAMES: Mutex<BTreeMap<(String, String), Option<String>>> = Mutex::new(BTreeMap::new());

/// A label for every GPU under /sys/class/drm, the one that drives the
/// console first.
fn gpus() -> Vec<String> {
    let Ok(cards) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut names = PCI_NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let mut ids: Option<String> = None;
    let mut found: Vec<(bool, String)> = cards
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("card") && name[4..].chars().all(|c| c.is_ascii_digit())
        })
        .filter_map(|e| {
            let dev = e.path().join("device");
            let vendor = sysfs(&dev, "vendor")?;
            let device = sysfs(&dev, "device")?;
            let name = names
                .entry((vendor.clone(), device.clone()))
                .or_insert_with(|| {
                    let ids = ids.get_or_insert_with(|| {
                        std::fs::read_to_string(PCI_IDS).unwrap_or_default()
                    });
                    pci_name(ids, &vendor, &device)
                })
                .clone()
                .unwrap_or_else(|| format!("PCI device {vendor}:{device}"));
            let mut label = gpu_label(&vendor, &name);
            if let Some(vram) = sysfs(&dev, "mem_info_vram_total").and_then(|v| v.parse().ok()) {
                label.push_str(&format!(
                    ", {} video memory",
                    glib::format_size_full(vram, glib::FormatSizeFlags::IEC_UNITS)
                ));
            }
            Some((sysfs(&dev, "boot_vga").as_deref() == Some("1"), label))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.dedup();
    found.into_iter().map(|(_, label)| label).collect()
}

fn disk() -> Option<String> {
    let info = gio::File::for_path("/")
        .query_filesystem_info("filesystem::*", gio::Cancellable::NONE)
        .ok()?;
    let size = info.attribute_uint64("filesystem::size");
    let free = info.attribute_uint64("filesystem::free");
    // Not size - free: the blocks reserved for root are neither.
    let used = info.attribute_uint64("filesystem::used");
    if size == 0 {
        return None;
    }
    Some(format!(
        "{} used of {} ({} free)",
        glib::format_size(used),
        glib::format_size(size),
        glib::format_size(free)
    ))
}

/// Everything the page shows. Blocking.
struct Info {
    os: String,
    logo: Option<String>,
    rows: Vec<(String, String)>,
}

fn collect() -> Info {
    let (os, logo) = os_release(&read("/etc/os-release").unwrap_or_default());
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut add = |label: &str, value: Option<String>| {
        rows.push((label.into(), value.unwrap_or_else(|| "Unknown".into())));
    };
    add("Device name", read("/proc/sys/kernel/hostname"));
    add("Operating system", Some(os.clone()));
    add("Kernel", read("/proc/sys/kernel/osrelease"));
    add(
        "Hyprland",
        hypr::hyprctl_json::<serde_json::Value>(&["version"])
            .ok()
            .and_then(|v| v["version"].as_str().map(str::to_owned)),
    );
    add(
        "Quickshell",
        system::run("quickshell", &["--version"])
            .ok()
            .and_then(|t| quickshell_version(&t)),
    );
    let (model, cores, threads) = cpu_info(&read("/proc/cpuinfo").unwrap_or_default());
    add(
        "Processor",
        (!model.is_empty()).then(|| cpu_label(&model, cores, threads)),
    );
    let gpus = gpus();
    if gpus.is_empty() {
        add("Graphics", None);
    }
    for (index, gpu) in gpus.into_iter().enumerate() {
        let label = if index == 0 {
            "Graphics".to_owned()
        } else {
            format!("Graphics {}", index + 1)
        };
        add(&label, Some(gpu));
    }
    let memory = read("/proc/meminfo").and_then(|text| {
        let kib: u64 = text
            .lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))?
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()?;
        Some(glib::format_size_full(kib * 1024, glib::FormatSizeFlags::IEC_UNITS).to_string())
    });
    add("Memory", memory);
    add("Disk (/)", disk());
    let uptime = read("/proc/uptime").and_then(|t| {
        let seconds: f64 = t.split_whitespace().next()?.parse().ok()?;
        Some(uptime_text(seconds as u64))
    });
    add("Uptime", uptime);
    Info { os, logo, rows }
}

fn build(ctx: &Rc<Ctx>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let header = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    let logo = gtk::Image::builder()
        .icon_name("computer-symbolic")
        .pixel_size(96)
        .build();
    logo.add_css_class("icon-dropshadow");
    let os = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    os.add_css_class("title-1");
    header.append(&logo);
    header.append(&os);
    let header_group = adw::PreferencesGroup::new();
    header_group.add(&header);
    page.add(&header_group);

    let group = adw::PreferencesGroup::builder().title("System").build();
    let copy = ui::icon_button("edit-copy-symbolic", "Copy details", "Copy details");
    copy.set_sensitive(false);
    group.set_header_suffix(Some(&copy));
    page.add(&group);

    let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::default();
    let summary: Rc<RefCell<String>> = Rc::default();
    {
        let summary = summary.clone();
        let ctx = ctx.clone();
        copy.connect_clicked(move |button| {
            let text = summary.borrow().clone();
            button.clipboard().set_text(&text);
            ctx.toast("System details copied");
        });
    }
    // Re-read on every visit: uptime and disk use change.
    let visit = move || {
        let (group, rows, summary) = (group.clone(), rows.clone(), summary.clone());
        let (logo, os, copy) = (logo.clone(), os.clone(), copy.clone());
        task::read(
            || Ok(collect()),
            move |result: Result<Info, String>| {
                let Ok(info) = result else { return };
                os.set_label(&info.os);
                if let Some(name) = &info.logo {
                    logo.set_icon_name(Some(name));
                }
                for row in rows.take() {
                    group.remove(&row);
                }
                let mut text = String::new();
                let mut new_rows = Vec::new();
                for (label, value) in &info.rows {
                    let row = adw::ActionRow::builder().subtitle_selectable(true).build();
                    ui::set_plain_text(&row, label, value);
                    row.add_css_class("property");
                    group.add(&row);
                    new_rows.push(row);
                    text.push_str(&format!("{label}: {value}\n"));
                }
                rows.replace(new_rows);
                summary.replace(text);
                copy.set_sensitive(true);
            },
        );
    };
    ui::on_visit(&page, visit, || {});
    page.upcast()
}

#[cfg(test)]
mod tests {
    use gtk::gdk;

    use super::super::screen::{self, Screen};
    use super::super::testing::{find, settle, stub, wait};
    use super::*;

    #[test]
    fn reads_os_release() {
        let text =
            "NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\nLOGO=archlinux-logo\n";
        assert_eq!(
            os_release(text),
            ("Arch Linux".into(), Some("archlinux-logo".into()))
        );
        assert_eq!(os_release("NAME=Foo\n"), ("Foo".into(), None));
        assert_eq!(os_release("").0, "Linux");
    }

    #[test]
    fn counts_cores_and_threads() {
        let mut text = String::new();
        for thread in 0..12 {
            text.push_str(&format!(
                "processor\t: {thread}\nmodel name\t: AMD Ryzen 5 9600X 6-Core Processor\n\
                 physical id\t: 0\ncore id\t\t: {}\n\n",
                thread % 6
            ));
        }
        assert_eq!(
            cpu_info(&text),
            ("AMD Ryzen 5 9600X 6-Core Processor".into(), 6, 12)
        );
        assert_eq!(cpu_label("A", 6, 12), "A (6 cores, 12 threads)");
        assert_eq!(cpu_label("A", 1, 1), "A (1 core, 1 thread)");
    }

    #[test]
    fn names_gpus_from_pci_ids() {
        let ids = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\
                   \t13c0  Granite Ridge [Radeon 610M]\n\t\t1002 13c0  Subsystem\n\
                   \t7550  Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]\n\
                   1003  ULSI Systems\n\t7550  Not this one\n";
        let name = pci_name(ids, "1002", "7550").unwrap();
        assert_eq!(name, "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]");
        assert_eq!(
            gpu_label("1002", &name),
            "AMD Radeon RX 9070/9070 XT/9070 GRE (Navi 48)"
        );
        assert_eq!(
            pci_name(ids, "1002", "13C0").unwrap(),
            "Granite Ridge [Radeon 610M]"
        );
        assert_eq!(pci_name(ids, "1003", "7550").unwrap(), "Not this one");
        assert_eq!(pci_name(ids, "1002", "ffff"), None);
        assert_eq!(gpu_label("abcd", "Plain GPU"), "Plain GPU");
    }

    #[test]
    fn versions_and_uptime() {
        assert_eq!(
            quickshell_version("Quickshell 0.3.2 (revision , distributed by Arch Linux)\n")
                .as_deref(),
            Some("0.3.2")
        );
        assert_eq!(quickshell_version(""), None);
        assert_eq!(uptime_text(81_832), "22 hours, 43 minutes");
        assert_eq!(uptime_text(60), "1 minute");
        assert_eq!(uptime_text(3 * 86_400 + 3600 + 120), "3 days, 1 hour");
    }

    /// Each row, the button that copies them, and programs that do not
    /// answer, in the narrowest window.
    #[test]
    fn the_details_are_shown_and_copied() {
        let dir = system::scratch_dir("about");
        screen::commands(&dir);
        system::gtk_child("pages::about::tests::child_details", &dir);
    }

    #[test]
    #[ignore = "run in a child process by the_details_are_shown_and_copied"]
    fn child_details() {
        let Some(screen) = Screen::start() else {
            return;
        };
        let shown = screen.open("about", 360);
        let rows = || {
            let rows = find::<adw::ActionRow>(&shown.page).into_iter();
            let rows =
                rows.map(|row| (row.title().to_string(), row.subtitle().unwrap().to_string()));
            rows.collect::<Vec<_>>()
        };
        let value = |title: &str| rows().into_iter().find(|row| row.0 == title).unwrap().1;
        assert!(wait(|| !rows().is_empty()));
        let titles: Vec<_> = rows().into_iter().map(|row| row.0).collect();
        for title in [
            "Device name",
            "Operating system",
            "Kernel",
            "Processor",
            "Graphics",
            "Memory",
            "Disk (/)",
            "Uptime",
        ] {
            assert!(titles.iter().any(|t| t == title), "{title} in {titles:?}");
        }
        // Other systems have longer names than this one.
        let labels = find::<gtk::Label>(&shown.page).into_iter();
        let mut labels = labels.filter(|label| label.has_css_class("title-1"));
        let name = "Some Linux 43.20261224 (Workstation Edition Prerelease)";
        labels.next().unwrap().set_label(name);
        settle(std::time::Duration::from_millis(50));
        shown.assert_nothing_is_cut();
        assert_eq!(
            (value("Hyprland").as_str(), value("Quickshell").as_str()),
            ("0.57.2", "0.3.2")
        );
        shown.assert_nothing_is_cut();

        let buttons = find::<gtk::Button>(&shown.page).into_iter();
        let mut buttons = buttons.filter(|b| b.tooltip_text().is_some_and(|t| t == "Copy details"));
        let copy = buttons.next().unwrap();
        let copied = || {
            let text = Rc::new(RefCell::new(None));
            let read = text.clone();
            copy.clipboard()
                .read_text_async(gio::Cancellable::NONE, move |result| {
                    read.replace(Some(result.unwrap().unwrap().to_string()));
                });
            assert!(wait(|| text.borrow().is_some()));
            text.take().unwrap()
        };
        let as_text = || {
            rows()
                .iter()
                .map(|(title, value)| format!("{title}: {value}\n"))
                .collect::<String>()
        };
        screen.click(&copy);
        shown.close_toast("System details copied");
        assert_eq!(copied(), as_text());

        for name in ["hyprctl", "quickshell"] {
            stub(&system::home_dir(), name, "exit 1");
        }
        shown.leave();
        shown.enter();
        assert!(wait(
            || value("Quickshell") == "Unknown" && value("Hyprland") == "Unknown"
        ));
        copy.grab_focus();
        // Fast, five times: one message.
        for _ in 0..5 {
            screen.key(gdk::Key::Return);
        }
        shown.close_toast("System details copied");
        assert_eq!(shown.toast(), None);
        assert!(copy.is_focus());
        assert_eq!(copied(), as_text());
    }
}
