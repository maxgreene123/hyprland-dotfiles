//! Paths, subprocesses and atomic file writes.
//!
//! Everything here is blocking: call it from `gio::spawn_blocking`, never
//! from a GTK signal handler directly.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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

/// The file's text, `None` when it does not exist.
pub fn read_if_present(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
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

/// `path` without symlinks, or as it is if that fails.
pub fn real_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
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

/// How long `run` waits. Longer than the 25 s default D-Bus call timeout
/// the D-Bus clients among the commands (`busctl`, `timedatectl show`,
/// `notify-send`) end with, so their own error shows instead. A hung
/// command (a stuck IPC socket, a unit that will not stop for `systemctl
/// restart`) is killed, so it no longer keeps a windowless app alive.
const TIMEOUT: Duration = Duration::from_secs(30);
/// How long `run_interactive` waits: a polkit password dialog waits for a
/// person, who may need a while to notice it and type.
const INTERACTIVE_TIMEOUT: Duration = Duration::from_secs(120);

/// Runs a command, waits for it and returns its stdout. No shell is
/// involved. Its stdin is /dev/null, so nothing waits for input on the
/// terminal the app was started from. After 30 s it is killed, with
/// everything it started (its own process group), and an error returned.
/// Once it has exited, its result counts: a process it left running that
/// holds its stdout or stderr is not waited for (beyond 100 ms) and not
/// killed.
pub fn run<S: AsRef<OsStr>>(program: &str, args: &[S]) -> Result<String, String> {
    run_for(program, args, None, TIMEOUT)
}

/// `run` with `dir` as the working directory.
pub fn run_in(dir: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    run_for(program, args, Some(dir), TIMEOUT)
}

/// `run` for commands that may ask for authorisation through polkit
/// (`timedatectl set-*`, `systemctl reboot`): killed after 2 minutes.
pub fn run_interactive<S: AsRef<OsStr>>(program: &str, args: &[S]) -> Result<String, String> {
    run_for(program, args, None, INTERACTIVE_TIMEOUT)
}

/// How long the pipes of a command that has exited may stay open (held by
/// a process it started, such as a daemon) before its output so far is
/// returned.
const LINGER: Duration = Duration::from_millis(100);
/// How often a running command is checked for its exit while its pipes
/// are open.
const POLL: Duration = Duration::from_millis(20);

/// What a pipe reader sends: a chunk of stdout (`true`) or stderr, or
/// `None` at the end.
type Chunk = (bool, Option<Vec<u8>>);

/// Reads a pipe in a thread, so a full pipe never blocks the child, and
/// sends each chunk as it comes. Once `run` has returned, chunks are
/// dropped but reading goes on, so a process still writing (one the
/// command started) gets no SIGPIPE.
fn drain(pipe: Option<impl Read + Send + 'static>, chunks: mpsc::Sender<Chunk>, is_stdout: bool) {
    let Some(mut pipe) = pipe else {
        let _ = chunks.send((is_stdout, None));
        return;
    };
    std::thread::spawn(move || {
        let mut buf = vec![0; 64 * 1024];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let _ = chunks.send((is_stdout, Some(buf[..n].to_vec())));
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = chunks.send((is_stdout, None));
    });
}

/// Kills a command that is still running and everything it started (its
/// process group). There is no `kill(2)` in std and no libc dependency,
/// so util-linux `kill` signals the group; the direct child is killed
/// through std as well, in case that fails. The child is not reaped yet,
/// so its pid (the group id) cannot have been reused.
fn kill_group(child: &mut std::process::Child) {
    let _ = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{}", child.id())])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

fn run_for<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    dir: Option<&Path>,
    timeout: Duration,
) -> Result<String, String> {
    use std::os::unix::process::CommandExt;
    let deadline = Instant::now() + timeout;
    let mut command = Command::new(program);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own process group, so a timeout also stops what it started.
        .process_group(0)
        .spawn()
        .map_err(|err| format!("{program}: {err}"))?;
    let (chunks, received) = mpsc::channel();
    drain(child.stdout.take(), chunks.clone(), true);
    drain(child.stderr.take(), chunks, false);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut open = 2;
    let mut exited = None;
    let mut nap = Duration::from_millis(1);
    let status = loop {
        if exited.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => exited = Some((status, Instant::now())),
                Ok(None) => {}
                Err(err) => {
                    kill_group(&mut child);
                    return Err(format!("{program}: {err}"));
                }
            }
        }
        let now = Instant::now();
        // Until when to wait: for the pipes of an exited command a moment
        // (a process it started may hold them), else up to the deadline.
        let until = match exited {
            Some((status, _)) if open == 0 => break status,
            Some((status, at)) if now >= at + LINGER => break status,
            Some((_, at)) => at + LINGER,
            None if now >= deadline => {
                kill_group(&mut child);
                return Err(format!(
                    "{program} did not finish within {} s",
                    timeout.as_secs()
                ));
            }
            None => deadline,
        };
        let left = until.saturating_duration_since(now);
        if open == 0 {
            // Pipes closed but still running: usually a moment before the
            // exit; longer naps for one that closed them and carries on.
            std::thread::sleep(nap.min(left));
            nap = (nap * 2).min(Duration::from_millis(50));
            continue;
        }
        match received.recv_timeout(POLL.min(left)) {
            Ok((true, Some(bytes))) => stdout.extend(bytes),
            Ok((false, Some(bytes))) => stderr.extend(bytes),
            Ok((_, None)) => open -= 1,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => open = 0,
        }
    };
    let stdout = String::from_utf8_lossy(&stdout).into_owned();
    if status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&stderr).into_owned();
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

/// Follows a symlink, also one whose target does not exist yet, so an
/// atomic rename replaces the real file rather than the link.
fn resolve_link(path: &Path) -> std::io::Result<PathBuf> {
    let mut path = path.to_owned();
    // The kernel gives up after 40 links as well.
    for _ in 0..40 {
        match fs::read_link(&path) {
            Ok(target) => path = path.parent().unwrap_or(Path::new("")).join(target),
            Err(_) => return Ok(path), // a file, or nothing yet
        }
    }
    Err(std::io::Error::other("too many levels of symbolic links"))
}

/// Writes through a temporary file in the same folder and renames it over
/// the target, so readers never see a half-written file. Each call has its
/// own temporary file, so concurrent writes to one path never mix; one left
/// by a killed app goes with the next write. The folder is synced after the
/// rename, so the new name survives a crash.
/// A symlink is written through: dotfiles linked from a repository (the
/// hypr configs, settings.json, mimeapps.list) stay links.
pub fn atomic_write(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    atomic_replace(&resolve_link(path)?, contents)
}

/// `atomic_write` that replaces a symlink at `path` with a regular file,
/// with the permissions of the link's target, and leaves that alone. For
/// per-user overrides of files that are not the user's to change (an
/// autostart entry linked to an app's own desktop file, maybe owned by
/// root).
pub fn atomic_replace(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(OsStr::to_str).unwrap_or("file");
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.tmp-{}-{unique}", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result;
    }
    remove_stale(dir, name);
    // Best effort: the new contents are already in place, and some file
    // systems cannot sync a folder.
    let _ = fs::File::open(dir).and_then(|dir| dir.sync_all());
    Ok(())
}

/// Removes the temporary files that `atomic_replace` left for the file
/// `name` in `dir` when the app was killed, or the power went, during a
/// write.
fn remove_stale(dir: &Path, name: &str) {
    let is_stale = |file: &str| {
        let rest = file.strip_prefix('.').and_then(|f| f.strip_prefix(name));
        let ids = rest.and_then(|r| r.strip_prefix(".tmp-")?.split_once('-'));
        ids.is_some_and(|(pid, n)| {
            pid.parse::<u32>().is_ok()
                && n.parse::<u64>().is_ok()
                && !Path::new("/proc").join(pid).exists()
        })
    };
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(is_stale) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A new, empty folder for a test: `$TMPDIR/hyprland-settings-<name>-<pid>`.
#[cfg(test)]
pub fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hyprland-settings-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
const GTK_CHILD: &str = "HYPRLAND_SETTINGS_TEST_CHILD";

/// Whether this process was started by `gtk_child`.
#[cfg(test)]
pub fn is_gtk_child() -> bool {
    std::env::var_os(GTK_CHILD).is_some()
}

/// Runs the ignored test `name`, which uses GTK, in a process of its own:
/// GTK stays on one thread, and settings, cache and GSettings point at the
/// scratch folder `dir` (also `$HOME`) and memory, so nothing real is
/// written. `$XDG_CONFIG_HOME` is `dir/config`, which is there. Programs in
/// `dir/bin` come first on its `PATH`. The system bus is the one a test
/// starts at `dir/system-bus`, else none. Removes `dir`, asserts that the
/// test passed and returns its stderr; `None` without a display.
#[cfg(test)]
pub fn gtk_child(name: &str, dir: &Path) -> Option<String> {
    let display = ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some());
    fs::create_dir_all(dir.join("config")).unwrap();
    let mut path = dir.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let output = display.then(|| {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--ignored", "--test-threads=1"])
            .env(GTK_CHILD, "1")
            .env("PATH", path)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("HOME", dir)
            .env("GSETTINGS_BACKEND", "memory")
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", dir.join("system-bus").display()),
            )
            .output()
            .unwrap()
    });
    let _ = fs::remove_dir_all(dir);
    let Some(output) = output else {
        eprintln!("skipped: no display");
        return None;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}{stderr}"
    );
    Some(stderr)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writers racing on one path (creating its folder): the file ends as
    /// one whole body, and no temporary file is left.
    #[test]
    fn concurrent_atomic_writes_never_mix() {
        let dir = scratch_dir("racing");
        let file = dir.join("nested/out.txt");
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
            fs::read_dir(dir.join("nested")).unwrap().count(),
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

    /// Whether a process is gone (or a zombie waiting for its new parent).
    fn gone(pid: &str) -> bool {
        fs::read_to_string(format!("/proc/{pid}/stat")).map_or(true, |stat| {
            stat.rsplit(") ").next().is_some_and(|s| s.starts_with('Z'))
        })
    }

    /// A hung command is killed at the deadline, and the processes it
    /// started die with it.
    #[test]
    fn a_timeout_kills_the_whole_process_group() {
        let dir = scratch_dir("pgid");
        let file = dir.join("pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", file.display());
        let started = Instant::now();
        let err = run_for("sh", &["-c", &script], None, Duration::from_millis(300)).unwrap_err();
        assert!(err.starts_with("sh did not finish within"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));
        let pid = fs::read_to_string(&file).unwrap().trim().to_owned();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !gone(&pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(&pid), "grandchild {pid} still running");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A command that exited while a process it started holds its pipes
    /// reports its own result, with its output, at once.
    #[test]
    fn an_exited_command_does_not_wait_for_what_it_started() {
        let started = Instant::now();
        let out = run_for(
            "sh",
            &["-c", "echo done; sleep 3 &"],
            None,
            Duration::from_secs(10),
        );
        assert_eq!(out.unwrap(), "done\n");
        let err = run_for(
            "sh",
            &["-c", "echo oops >&2; sleep 3 & exit 2"],
            None,
            Duration::from_secs(10),
        );
        assert_eq!(err.unwrap_err(), "sh failed: oops");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn atomic_replace_swaps_a_link_for_a_file() {
        let dir = scratch_dir("link");
        let target = dir.join("target");
        fs::write(&target, "original").unwrap();
        let through = dir.join("through");
        let replaced = dir.join("replaced");
        std::os::unix::fs::symlink(&target, &through).unwrap();
        std::os::unix::fs::symlink(&target, &replaced).unwrap();

        atomic_write(&through, b"written through").unwrap();
        assert!(fs::symlink_metadata(&through).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "written through");

        atomic_replace(&replaced, b"own copy").unwrap();
        assert!(fs::symlink_metadata(&replaced).unwrap().is_file());
        assert_eq!(fs::read_to_string(&replaced).unwrap(), "own copy");
        assert_eq!(fs::read_to_string(&target).unwrap(), "written through");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The temporary file of an app that was killed while it wrote goes with
    /// the next write; that of a running one, or of another file, stays.
    #[test]
    fn temporary_files_of_a_killed_app_are_removed() {
        let dir = scratch_dir("stale");
        let mut ended = Command::new("true").spawn().unwrap();
        ended.wait().unwrap();
        let (ended, running) = (ended.id(), std::process::id());
        let stale = format!(".a.json.tmp-{ended}-0");
        let kept = [
            format!(".a.json.tmp-{running}-9999999"),
            format!(".b.json.tmp-{ended}-0"),
            format!(".a.json.tmp-{ended}-0.mine"),
            ".a.json.tmp-notes".to_owned(),
        ];
        for name in kept.iter().chain([&stale]) {
            fs::write(dir.join(name), "half").unwrap();
        }
        atomic_write(&dir.join("a.json"), b"new").unwrap();
        assert!(!dir.join(&stale).exists());
        for name in &kept {
            assert!(dir.join(name).exists(), "{name}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A link whose target does not exist yet (a dotfiles repository that
    /// lacks the file) stays a link: the target is created.
    #[test]
    fn atomic_write_creates_the_target_of_a_dangling_link() {
        let dir = scratch_dir("dangling");
        fs::create_dir_all(dir.join("repo")).unwrap();
        fs::create_dir_all(dir.join("config")).unwrap();
        let link = dir.join("config/file");
        let link_to_link = dir.join("config/second");
        std::os::unix::fs::symlink("../repo/file", &link).unwrap();
        std::os::unix::fs::symlink("file", &link_to_link).unwrap();
        atomic_write(&link_to_link, b"new").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(fs::symlink_metadata(&link_to_link).unwrap().is_symlink());
        assert_eq!(fs::read(dir.join("repo/file")).unwrap(), b"new");

        // A loop has no target: an error, and the link stays.
        let looped = dir.join("config/loop");
        std::os::unix::fs::symlink("loop", &looped).unwrap();
        assert!(atomic_write(&looped, b"new").is_err());
        assert!(fs::symlink_metadata(&looped).unwrap().is_symlink());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn output_and_errors_come_back_whole() {
        // More than a pipe buffer (64 KiB) on each stream: no deadlock.
        let out = run("sh", &["-c", "seq 1 100000; seq 1 100000 >&2"]).unwrap();
        assert_eq!(out.lines().count(), 100_000);
        assert!(out.ends_with("100000\n"));
        assert_eq!(
            run("sh", &["-c", "echo out; echo oops >&2; exit 3"]).unwrap_err(),
            "sh failed: oops"
        );
        assert_eq!(
            run("sh", &["-c", "echo only stdout; exit 1"]).unwrap_err(),
            "sh failed: only stdout"
        );
        assert!(run("hyprland-settings-no-such-program", &[""; 0]).is_err());
    }
}
