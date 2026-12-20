//! Paths, environment overrides, subprocesses and atomic file writes.
//!
//! Everything here is blocking: call it from `gio::spawn_blocking`, never
//! from a GTK signal handler directly.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use gtk::gio;

/// `MAXSHELL_DRY_RUN=1` logs mutating commands instead of running them.
pub fn dry_run() -> bool {
    std::env::var("MAXSHELL_DRY_RUN").is_ok_and(|v| v == "1" || v == "true")
}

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

/// Holds `settings.json`. Override: `MAXSHELL_CONFIG_DIR`.
pub fn config_dir() -> PathBuf {
    env_dir("MAXSHELL_CONFIG_DIR").unwrap_or_else(|| xdg_config_home().join("maxshell"))
}

/// Holds `generated.lua`, `hyprpaper.conf` and `hyprlock.conf`.
/// Override: `MAXSHELL_HYPR_DIR`.
pub fn hypr_dir() -> PathBuf {
    env_dir("MAXSHELL_HYPR_DIR").unwrap_or_else(|| xdg_config_home().join("hypr"))
}

/// Wallpaper thumbnails. Override: `MAXSHELL_CACHE_DIR` (thumbnails go in
/// its `thumbnails/` subfolder).
pub fn thumbnail_dir() -> PathBuf {
    env_dir("MAXSHELL_CACHE_DIR")
        .unwrap_or_else(|| xdg_cache_home().join("maxshell"))
        .join("thumbnails")
}

/// The user's autostart folder (`$XDG_CONFIG_HOME/autostart`).
/// Override: `MAXSHELL_AUTOSTART_DIR`.
pub fn autostart_dir() -> PathBuf {
    env_dir("MAXSHELL_AUTOSTART_DIR").unwrap_or_else(|| xdg_config_home().join("autostart"))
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

/// The first executable called `program` on `PATH`.
pub fn which(program: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| {
            fs::metadata(candidate)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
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

fn describe(program: &str, args: &[&str]) -> String {
    let mut line = program.to_owned();
    for arg in args {
        line.push(' ');
        if arg.contains(char::is_whitespace) || arg.is_empty() {
            line.push_str(&format!("{arg:?}"));
        } else {
            line.push_str(arg);
        }
    }
    line
}

/// Runs a read-only command and returns its stdout. No shell is involved.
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

/// Runs a command that changes the session. In dry-run mode it is only
/// logged to stderr and reported as successful with `dry_output`.
pub fn run_mutating(program: &str, args: &[&str], dry_output: &str) -> Result<String, String> {
    if dry_run() {
        eprintln!("[dry-run] {}", describe(program, args));
        return Ok(dry_output.to_owned());
    }
    run(program, args)
}

/// Starts a long-running command that changes the session (a lock
/// screen) without waiting for it; GLib reaps it. Dry run logs it instead.
pub fn spawn_mutating(program: &str, args: &[&str]) -> Result<(), String> {
    if dry_run() {
        eprintln!("[dry-run] {}", describe(program, args));
        return Ok(());
    }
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
/// the target, so readers never see a half-written file.
pub fn atomic_write(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let path = resolve_link(path);
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or("file");
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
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
    }
    result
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
    fn which_finds_executables_on_path() {
        assert!(which("sh").is_some());
        assert!(which("hyprland-settings-no-such-program").is_none());
    }

    #[test]
    fn describe_quotes_arguments_with_spaces() {
        assert_eq!(
            describe("hyprctl", &["eval", "a b"]),
            "hyprctl eval \"a b\""
        );
    }
}
