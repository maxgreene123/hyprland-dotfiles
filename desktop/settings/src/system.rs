//! Paths, subprocesses and atomic file writes.
//!
//! Everything here is blocking: call it from `gio::spawn_blocking`, never
//! from a GTK signal handler directly.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use gtk::{gio, glib};

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Absolute directory from an environment variable, ignoring empty or
/// relative values as the XDG spec asks.
fn env_dir(name: &str) -> Option<PathBuf> {
    let value = PathBuf::from(std::env::var_os(name)?);
    value.is_absolute().then_some(value)
}

fn xdg_config_home() -> PathBuf {
    env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home_dir().join(".config"))
}

fn xdg_cache_home() -> PathBuf {
    env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home_dir().join(".cache"))
}

/// Holds `settings.json` (`$XDG_CONFIG_HOME/hyprland-settings`).
pub fn config_dir() -> PathBuf {
    xdg_config_home().join("hyprland-settings")
}

/// Holds `generated.lua`, `hyprpaper.conf`, `hyprlock.conf` and
/// `hypridle.conf` (`$XDG_CONFIG_HOME/hypr`).
pub fn hypr_dir() -> PathBuf {
    xdg_config_home().join("hypr")
}

/// Wallpaper thumbnails (`$XDG_CACHE_HOME/hyprland-settings/thumbnails`).
pub fn thumbnail_dir() -> PathBuf {
    xdg_cache_home().join("hyprland-settings/thumbnails")
}

/// The user's autostart folder (`$XDG_CONFIG_HOME/autostart`).
pub fn autostart_dir() -> PathBuf {
    xdg_config_home().join("autostart")
}

/// System autostart folders from `$XDG_CONFIG_DIRS` (default `/etc/xdg`),
/// most important first. Only ever read.
pub fn system_autostart_dirs() -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    dirs.split(':')
        .filter(|d| d.starts_with('/'))
        .map(|d| Path::new(d).join("autostart"))
        .collect()
}

/// `$XDG_DATA_HOME`, then `$XDG_DATA_DIRS`, as GLib (and so GTK and GIO)
/// read them.
pub fn data_dirs() -> Vec<PathBuf> {
    std::iter::once(glib::user_data_dir())
        .chain(glib::system_data_dirs())
        .collect()
}

/// A file with an execute bit (symlinks followed).
pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The first executable called `program` on `PATH`.
pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
}

/// The user's pictures folder, always listed on the Wallpaper page.
pub fn pictures_dir() -> PathBuf {
    home_dir().join("Pictures")
}

/// Shows `~` for paths in the home folder.
pub fn display_path(path: &Path) -> String {
    match path.strip_prefix(home_dir()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Runs a command, waits for it and returns its stdout. No shell is
/// involved. Its stdin is /dev/null (what `output()` gives), so nothing
/// waits for input on the terminal the app was started from.
pub fn run<S: AsRef<OsStr>>(program: &str, args: &[S]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("{program}: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr.trim().is_empty() {
            stdout.trim().to_owned()
        } else {
            stderr.trim().to_owned()
        };
        Err(format!("{program} failed: {detail}"))
    }
}

/// Starts a long-running command (a lock screen) without waiting for it;
/// GLib reaps it.
pub fn spawn(program: &str, args: &[&str]) -> Result<(), String> {
    let mut argv = vec![OsStr::new(program)];
    argv.extend(args.iter().map(OsStr::new));
    gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE)
        .map(|_| ())
        .map_err(|err| format!("{program}: {err}"))
}

/// Follows a symlink so an atomic rename replaces the real file rather
/// than the link.
fn resolve_link(path: &Path) -> PathBuf {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
        }
        _ => path.to_owned(),
    }
}

/// Writes through a temporary file in the same folder and renames it over
/// the target, so readers never see a half-written file. Each call has its
/// own temporary file, so concurrent writes to one path never mix. The
/// folder is synced after the rename, so the new name survives a crash.
pub fn atomic_write(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = resolve_link(path);
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or("file");
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.tmp-{}-{unique}", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(&path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result;
    }
    // Best effort: the new contents are already in place, and some file
    // systems cannot sync a folder.
    let _ = fs::File::open(dir).and_then(|dir| dir.sync_all());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_contents_and_leaves_no_temp_file() {
        let dir =
            std::env::temp_dir().join(format!("hyprland-settings-atomic-{}", std::process::id()));
        let file = dir.join("nested/out.txt");
        atomic_write(&file, b"one").unwrap();
        atomic_write(&file, b"two").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        let leftovers: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn concurrent_atomic_writes_never_mix() {
        let dir =
            std::env::temp_dir().join(format!("hyprland-settings-racing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("out.txt");
        let bodies: Vec<Vec<u8>> = (b'a'..=b'h').map(|c| vec![c; 256 * 1024]).collect();
        for _ in 0..5 {
            std::thread::scope(|scope| {
                for body in &bodies {
                    let file = &file;
                    scope.spawn(move || atomic_write(file, body).unwrap());
                }
            });
            let written = fs::read(&file).unwrap();
            assert!(bodies.contains(&written), "mixed or truncated write");
        }
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "temporary file left"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn children_get_dev_null_as_stdin() {
        let stdin = run("readlink", &["/proc/self/fd/0"]).unwrap();
        assert_eq!(stdin.trim(), "/dev/null");
    }

    #[test]
    fn which_finds_executables_on_path() {
        assert!(which("sh").is_some());
        assert!(which("hyprland-settings-no-such-program").is_none());
    }
}
