//! Telemetry from /proc and sysfs: CPU and memory use, CPU package
//! temperature, and the GPU's usage, temperature, VRAM and power. Sampled
//! only while the shell shows it.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde::Serialize;
use shell_bridge::emit;

use crate::Event;

const INTERVAL: Duration = Duration::from_secs(5);
/// From turning stats on to the first sample, which tells the CPU use
/// since then: long enough for that, and short enough to wait for.
const FIRST: Duration = Duration::from_millis(300);

const PROC: &str = "/proc";
const DRM: &str = "/sys/class/drm";
const HWMON: &str = "/sys/class/hwmon";

/// CPU hwmon drivers, best first, and package readings: Tdie where AMD
/// offsets Tctl, else Tctl, else Intel's package.
const CPU_SENSORS: [&str; 5] = ["k10temp", "zenpower", "coretemp", "k8temp", "cpu_thermal"];
const CPU_LABELS: [&str; 3] = ["Tdie", "Tctl", "Package id 0"];

/// CPU and memory in percent, the CPU temperature in °C; None where
/// unreadable.
#[derive(Debug, PartialEq, Serialize)]
pub struct Stats {
    cpu: Option<u64>,
    memory: Option<u64>,
    gpu: Option<Gpu>,
    temperature: Option<u64>,
}

/// VRAM in bytes, temperature in °C, power in W; None where unreadable.
#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Gpu {
    usage: Option<u64>,
    temperature: Option<u64>,
    vram_used: Option<u64>,
    vram_total: Option<u64>,
    power: Option<u64>,
}

/// Sends the stats while they are on. They start off.
#[derive(Default)]
pub struct Feed {
    sampler: RefCell<Sampler>,
    /// The next sample's; None while off.
    timer: RefCell<Option<glib::SourceId>>,
}

impl Feed {
    pub fn watch(self: &Rc<Self>, on: bool) {
        if on == self.timer.borrow().is_some() {
            return;
        }
        if let Some(timer) = self.timer.take() {
            timer.remove();
        } else {
            self.sampler.replace(Sampler::new(Path::new(PROC)));
            self.sample_after(FIRST);
        }
    }

    fn sample_after(self: &Rc<Self>, delay: Duration) {
        let feed = self.clone();
        let timer = glib::timeout_add_local_once(delay, move || {
            // Takes the place of this timer, which has fired.
            feed.sample_after(INTERVAL);
            let [proc, drm, hwmon] = [PROC, DRM, HWMON].map(Path::new);
            let stats = feed.sampler.borrow_mut().sample(proc, drm, hwmon);
            emit(&Event::Stats(&stats));
        });
        self.timer.replace(Some(timer));
    }
}

#[derive(Default)]
struct Sampler {
    /// (total, idle) jiffies at the last sample.
    previous: Option<(u64, u64)>,
    /// The CPU sensor's reading, while it reads.
    sensor: Option<PathBuf>,
}

impl Sampler {
    /// The first sample's CPU use is that since now.
    fn new(proc: &Path) -> Self {
        Sampler {
            previous: read_cpu_times(proc),
            sensor: None,
        }
    }

    fn sample(&mut self, proc: &Path, drm: &Path, hwmon: &Path) -> Stats {
        let times = read_cpu_times(proc);
        let since = self.previous.zip(times);
        self.previous = times;
        let meminfo = fs::read_to_string(proc.join("meminfo")).ok();
        Stats {
            cpu: since.map(|(previous, times)| cpu_usage(previous, times)),
            memory: meminfo.and_then(|meminfo| memory(&meminfo)),
            gpu: gpu_stats(drm),
            temperature: self.temperature(hwmon),
        }
    }

    /// The sensor is found by name, since hwmon numbers change when a driver
    /// reloads: one that does not read is looked up again. Its path names the
    /// device, so another sensor that gets the number is not read instead.
    fn temperature(&mut self, hwmon_root: &Path) -> Option<u64> {
        if self.sensor.is_none() {
            self.sensor = cpu_sensor(hwmon_root);
        }
        let temperature = self.sensor.as_deref().and_then(sysfs_int);
        if temperature.is_none() {
            self.sensor = None;
        }
        temperature.map(|value| rounded(value, 1000))
    }
}

/// `value / unit`, to the nearest whole.
fn rounded(value: u64, unit: u64) -> u64 {
    (value + unit / 2) / unit
}

fn read_cpu_times(proc: &Path) -> Option<(u64, u64)> {
    cpu_times(&fs::read_to_string(proc.join("stat")).ok()?)
}

/// (total, idle + iowait) jiffies from /proc/stat's first line.
fn cpu_times(stat: &str) -> Option<(u64, u64)> {
    // user nice system idle iowait irq softirq steal
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let fields = line
        .split_whitespace()
        .take(8)
        .map(|field| field.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    Some((fields.iter().sum(), fields.get(3)? + fields.get(4)?))
}

/// Busy share between two readings in percent; 0 when no time passed.
fn cpu_usage((last_total, last_idle): (u64, u64), (total, idle): (u64, u64)) -> u64 {
    let elapsed = total.saturating_sub(last_total);
    let busy = elapsed.saturating_sub(idle.saturating_sub(last_idle));
    if elapsed == 0 {
        0
    } else {
        rounded(100 * busy, elapsed)
    }
}

/// Memory in use in percent.
fn memory(meminfo: &str) -> Option<u64> {
    let field = |name: &str| -> Option<u64> {
        let mut lines = meminfo.lines();
        let value = lines.find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
        value.split_whitespace().next()?.parse().ok()
    };
    let (total, available) = (field("MemTotal")?, field("MemAvailable")?);
    (total > 0).then(|| rounded(100 * total.saturating_sub(available), total))
}

/// A non-negative integer from sysfs, or None when missing or malformed.
fn sysfs_int(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// What `dir` holds, in name order; nothing when it does not read.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let listing = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut entries: Vec<PathBuf> = listing.map(|entry| entry.path()).collect();
    entries.sort();
    entries
}

/// Telemetry for the boot GPU, else the first card with a usage reading.
/// None when every field is.
fn gpu_stats(drm: &Path) -> Option<Gpu> {
    // card1, but neither its connectors (card1-DP-1) nor render nodes.
    let is_card = |path: &PathBuf| {
        let number = path
            .file_name()
            .and_then(|name| name.to_str()?.strip_prefix("card"));
        number.is_some_and(|number| number.parse::<u32>().is_ok())
    };
    let cards = entries(drm).into_iter().filter(is_card);
    let devices: Vec<PathBuf> = cards.map(|card| card.join("device")).collect();
    // Slow to read, so only the shown GPU's is.
    let usage =
        |device: &Path| sysfs_int(&device.join("gpu_busy_percent")).filter(|usage| *usage <= 100);
    let device = devices
        .iter()
        .find(|device| sysfs_int(&device.join("boot_vga")) == Some(1))
        .or_else(|| devices.iter().find(|device| usage(device).is_some()))
        .or(devices.first())?;
    let sensors = entries(&device.join("hwmon"));
    let hwmon = |name: &str| {
        let mut readings = sensors.iter();
        readings.find_map(|sensor| sysfs_int(&sensor.join(name)))
    };
    // Microwatts; some amdgpu generations only expose the instantaneous reading.
    let power = hwmon("power1_average").or_else(|| hwmon("power1_input"));
    let gpu = Gpu {
        usage: usage(device),
        temperature: hwmon("temp1_input").map(|value| rounded(value, 1000)),
        vram_used: sysfs_int(&device.join("mem_info_vram_used")),
        vram_total: sysfs_int(&device.join("mem_info_vram_total")),
        power: power.map(|value| rounded(value, 1_000_000)),
    };
    (gpu != Gpu::default()).then_some(gpu)
}

/// The temp*_input of the CPU package sensor, or None: of the best driver
/// that has readings. The path is the device's own, not the numbered link.
fn cpu_sensor(hwmon_root: &Path) -> Option<PathBuf> {
    let mut found: Vec<(usize, PathBuf)> = entries(hwmon_root)
        .into_iter()
        .filter_map(|hwmon| {
            let name = fs::read_to_string(hwmon.join("name")).ok()?;
            let rank = CPU_SENSORS
                .iter()
                .position(|driver| *driver == name.trim())?;
            Some((rank, hwmon))
        })
        .collect();
    found.sort();
    found
        .iter()
        .find_map(|(_, hwmon)| package_input(&fs::canonicalize(hwmon).ok()?))
}

/// A driver's labelled package reading, else its lowest-numbered one.
fn package_input(hwmon: &Path) -> Option<PathBuf> {
    let mut inputs: Vec<(u32, String, PathBuf)> = entries(hwmon)
        .into_iter()
        .filter_map(|path| {
            let reading = path.file_name()?.to_str()?.strip_suffix("_input")?;
            let number = reading.strip_prefix("temp")?.parse().ok()?;
            let label = fs::read_to_string(hwmon.join(format!("{reading}_label")));
            Some((number, label.unwrap_or_default().trim().to_owned(), path))
        })
        .collect();
    inputs.sort();
    let labelled = |wanted: &&str| inputs.iter().find(|(_, label, _)| label == wanted);
    let (.., input) = CPU_LABELS.iter().find_map(labelled).or(inputs.first())?;
    Some(input.clone())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use serde_json::json;

    use super::*;

    /// A new, empty folder for a test, removed again when dropped.
    struct Scratch(PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("shell-bridge-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }

    /// Writes the "name=text, …" files into `dir`, as sysfs shows them.
    fn files(dir: &Path, files: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        for (name, text) in files.split(", ").filter_map(|file| file.split_once('=')) {
            fs::write(dir.join(name), format!("{text}\n")).unwrap();
        }
        dir.to_owned()
    }

    #[test]
    fn sysfs_int_reads_non_negative_integers() {
        let dir = scratch("sysfs-int");
        files(&dir, "answer=42, zero=0, negative=-1, word=x, empty=");
        let read = |name: &str| sysfs_int(&dir.join(name));
        assert_eq!((read("answer"), read("zero")), (Some(42), Some(0)));
        for name in ["negative", "word", "empty", "missing", "."] {
            assert_eq!(read(name), None, "{name}");
        }
    }

    #[test]
    fn display_gpu_wins_over_idle_integrated_gpu() {
        let drm = scratch("gpu-display");
        let integrated = files(&drm.join("card0/device"), "boot_vga=0, gpu_busy_percent=0");
        files(&integrated.join("hwmon/hwmon2"), "temp1_input=37000");
        files(&drm.join("card1/device"), "boot_vga=1, gpu_busy_percent=42");
        // Connectors and render nodes are no cards.
        files(
            &drm.join("card1-DP-1/device"),
            "boot_vga=1, gpu_busy_percent=99",
        );
        files(&drm.join("renderD128"), "");
        let gpu = gpu_stats(&drm).unwrap();
        assert_eq!(gpu.usage, Some(42));
        // The display GPU's other fields never fall back to the integrated one.
        assert_eq!(gpu.temperature, None);
    }

    #[test]
    fn without_a_boot_gpu_the_first_card_with_usage_wins() {
        let drm = scratch("gpu-usage");
        assert_eq!(gpu_stats(&drm), None);
        assert_eq!(gpu_stats(&drm.join("missing")), None);
        files(&drm.join("card0/device"), "boot_vga=0");
        files(&drm.join("card1/device"), "boot_vga=0, gpu_busy_percent=20");
        files(&drm.join("card2/device"), "boot_vga=0, gpu_busy_percent=30");
        assert_eq!(gpu_stats(&drm).unwrap().usage, Some(20));
    }

    #[test]
    fn unreadable_gpu_readings_are_null() {
        let drm = scratch("gpu-null");
        let device = files(&drm.join("card1/device"), "boot_vga=1, gpu_busy_percent=0");
        assert_eq!(gpu_stats(&drm).unwrap().usage, Some(0), "zero is a reading");
        for invalid in ["unavailable", "101", "-1"] {
            files(&device, &format!("gpu_busy_percent={invalid}"));
            assert_eq!(gpu_stats(&drm), None, "{invalid}");
        }
        files(
            &device.join("hwmon/hwmon2"),
            "temp1_input=41000, power1_input=51000000",
        );
        assert_eq!(
            serde_json::to_value(gpu_stats(&drm)).unwrap(),
            json!({
                "usage": null, "temperature": 41, "vramUsed": null,
                "vramTotal": null, "power": 51
            })
        );
    }

    #[test]
    fn gpu_units_and_rounding() {
        let drm = scratch("gpu-full");
        let device = files(
            &drm.join("card1/device"),
            "boot_vga=1, gpu_busy_percent=7, mem_info_vram_used=719822848, mem_info_vram_total=17095983104",
        );
        // What the first hwmon lacks comes from the next, and an average
        // anywhere beats an instantaneous reading.
        files(&device.join("hwmon/hwmon1"), "power1_input=1000000");
        let readings = "temp1_input=38400, power1_average=15600000, power1_input=99000000";
        files(&device.join("hwmon/hwmon2"), readings);
        assert_eq!(
            gpu_stats(&drm),
            Some(Gpu {
                usage: Some(7),
                temperature: Some(38),
                vram_used: Some(719822848),
                vram_total: Some(17095983104),
                power: Some(16),
            })
        );
    }

    #[test]
    fn cpu_package_reading_by_driver_name_and_label() {
        let root = scratch("cpu-label");
        files(
            &root.join("hwmon0"),
            "name=nvme, temp1_input=28850, temp1_label=Composite",
        );
        files(&root.join("hwmon1"), "name=acpitz, temp1_input=27800");
        assert_eq!(cpu_sensor(&root), None);
        assert_eq!(cpu_sensor(&root.join("missing")), None);
        // Intel's package among its cores.
        let core = "name=coretemp, temp2_input=45000, temp2_label=Core 0, temp10_input=47000, \
                    temp10_label=Core 8, temp1_input=52000, temp1_label=Package id 0";
        let core = files(&root.join("hwmon4"), core);
        assert_eq!(cpu_sensor(&root), Some(core.join("temp1_input")));
        // A better driver, though k10temp without readings is none.
        files(&root.join("hwmon7"), "name=k10temp");
        assert_eq!(cpu_sensor(&root), Some(core.join("temp1_input")));
        let zen = "name=zenpower, temp1_input=70000, temp1_label=Tctl, temp2_input=50000, temp2_label=Tdie";
        let zen = files(&root.join("hwmon3"), zen);
        assert_eq!(
            cpu_sensor(&root),
            Some(zen.join("temp2_input")),
            "Tdie over an offset Tctl"
        );
        let k10 = "name=k10temp, temp3_input=30750, temp3_label=Tccd1, temp1_input=41125, temp1_label=Tctl";
        let k10 = files(&root.join("hwmon8"), k10);
        assert_eq!(cpu_sensor(&root), Some(k10.join("temp1_input")));
    }

    /// As in sysfs, where the numbers are links to the devices' folders.
    #[test]
    fn a_sensor_that_takes_the_number_is_not_read_instead() {
        let root = scratch("cpu-renumbered");
        let link = root.join("hwmon5");
        let cpu = files(&root.join("cpu/hwmon5"), "name=k10temp, temp1_input=41000");
        symlink(&cpu, &link).unwrap();
        let sensor = cpu_sensor(&root).unwrap();
        assert_eq!(sysfs_int(&sensor), Some(41000));
        fs::remove_dir_all(&cpu).unwrap();
        fs::remove_file(&link).unwrap();
        let drive = files(&root.join("nvme/hwmon5"), "name=nvme, temp1_input=77000");
        symlink(&drive, &link).unwrap();
        assert_eq!(sysfs_int(&sensor), None);
    }

    /// Looked up once while it reads, so a better driver that comes later
    /// waits; one that is gone gives no reading once, then the next is found.
    #[test]
    fn a_sensor_is_kept_until_it_stops_reading() {
        let root = scratch("cpu-kept");
        let mut sampler = Sampler::default();
        assert_eq!(sampler.temperature(&root), None);
        let core = files(&root.join("hwmon4"), "name=coretemp, temp1_input=52400");
        assert_eq!(sampler.temperature(&root), Some(52));
        files(&root.join("hwmon5"), "name=k10temp, temp1_input=41000");
        assert_eq!(sampler.temperature(&root), Some(52));
        fs::write(core.join("temp1_input"), "53500\n").unwrap();
        assert_eq!(sampler.temperature(&root), Some(54));
        fs::remove_dir_all(&core).unwrap();
        assert_eq!(sampler.temperature(&root), None);
        assert_eq!(sampler.temperature(&root), Some(41));
    }

    #[test]
    fn unlabelled_driver_gives_its_lowest_numbered_reading() {
        let root = scratch("cpu-unlabelled");
        let pi = files(
            &root.join("hwmon0"),
            "name=cpu_thermal, temp10_input=41000, temp2_input=40000",
        );
        assert_eq!(cpu_sensor(&root), Some(pi.join("temp2_input")));
    }

    #[test]
    fn cpu_usage_maths() {
        let stat = "cpu  100 5 50 800 45 0 0 0 0 0\ncpu0 1 2 3 4 5 6 7 8 9 10\n";
        // Idle counts iowait.
        assert_eq!(cpu_times(stat), Some((1000, 845)));
        assert_eq!(cpu_usage((1000, 845), (1200, 945)), 50);
        assert_eq!(cpu_usage((0, 0), (300, 200)), 33);
        assert_eq!(cpu_usage((0, 0), (300, 100)), 67);
        // No time passed, or counters went back.
        assert_eq!(cpu_usage((1000, 845), (1000, 845)), 0);
        assert_eq!(cpu_usage((1000, 845), (900, 845)), 0);
        assert_eq!(cpu_usage((1000, 845), (1100, 0)), 100);
        for malformed in ["cpu 1 2 x 4 5", "cpu 1 2 3", ""] {
            assert_eq!(cpu_times(malformed), None, "{malformed:?}");
        }
    }

    #[test]
    fn memory_maths() {
        let meminfo = "MemTotal:       1000 kB\nMemFree:  10 kB\nMemAvailable:    625 kB\n";
        assert_eq!(memory(meminfo), Some(38));
        assert_eq!(memory("MemTotal: 1000 kB\n"), None);
        assert_eq!(memory("MemTotal: x kB\nMemAvailable: 1 kB\n"), None);
        assert_eq!(memory("MemTotal: 0 kB\nMemAvailable: 0 kB\n"), None);
        assert_eq!(memory("MemTotal: 10 kB\nMemAvailable: 20 kB\n"), Some(0));
    }

    /// One file that does not read costs its own value, not the others.
    #[test]
    fn what_does_not_read_is_null() {
        let proc = scratch("proc");
        let mut sampler = Sampler::new(&proc);
        let sample = |sampler: &mut Sampler| {
            let stats = sampler.sample(&proc, Path::new("/none"), Path::new("/none"));
            (stats.cpu, stats.memory)
        };
        assert_eq!(sample(&mut sampler), (None, None));
        let meminfo = "MemTotal: 1000 kB\nMemAvailable: 250 kB\n";
        fs::write(proc.join("meminfo"), meminfo).unwrap();
        fs::write(proc.join("stat"), "cpu 100 0 0 100 0\n").unwrap();
        // Nothing yet to tell the use since.
        assert_eq!(sample(&mut sampler), (None, Some(75)));
        fs::write(proc.join("stat"), "cpu 130 0 0 170 0\n").unwrap();
        fs::write(proc.join("meminfo"), "").unwrap();
        assert_eq!(sample(&mut sampler), (Some(30), None));
        fs::write(proc.join("stat"), "intr 1 2 3 4 5\n").unwrap();
        assert_eq!(sample(&mut sampler), (None, None));
    }

    #[test]
    fn samples_this_machine() {
        let mut sampler = Sampler::new(Path::new(PROC));
        let first = sampler.sample(Path::new(PROC), Path::new(DRM), Path::new(HWMON));
        assert!(first.cpu.unwrap() <= 100);
        assert!(first.memory.unwrap() <= 100);
        let value = serde_json::to_value(&first).unwrap();
        for key in ["cpu", "memory", "gpu", "temperature"] {
            assert!(value.get(key).is_some(), "{key}");
        }
    }
}
