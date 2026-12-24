//! Reading a file as text and replacing one atomically.

use std::ffi::OsString;
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Turns an I/O error on `path` into the message shown in the panel.
pub fn failed(path: &Path) -> impl Fn(io::Error) -> String {
    move |err| format!("{}: {err}", path.display())
}

/// The file's text; one that is not UTF-8 is an error, never guessed at.
pub fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(failed(path))
}

pub fn mode(path: &Path) -> io::Result<u32> {
    Ok(fs::metadata(path)?.permissions().mode() & 0o7777)
}

/// Replaces `path` through a synced temporary file beside it, so readers
/// never see half a file. The file keeps its mode; a new one gets 0600.
/// `check` runs last, when the new content is on disk and only has to take
/// the name: if it fails, `path` stays as it is.
pub fn write_atomic(
    path: &Path,
    content: &str,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mode = mode(path).unwrap_or(0o600);
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".tmp-{}", std::process::id()));
    let temporary = path.with_file_name(name);
    let write = || {
        let mut options = File::options();
        options.write(true).create_new(true).mode(0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(content.as_bytes())?;
        file.set_permissions(Permissions::from_mode(mode))?;
        file.sync_all()
    };
    let result = write()
        .map_err(failed(path))
        .and_then(|()| check())
        .and_then(|()| fs::rename(&temporary, path).map_err(failed(path)));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// A new, empty folder for a test: `$TMPDIR/obsidian-todos-<name>-<pid>`.
#[cfg(test)]
pub fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("obsidian-todos-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_keeps_mode_and_leaves_no_temporary_file() {
        let dir = scratch_dir("write");
        let file = dir.join("TODO.md");
        write_atomic(&file, "new\n", || Ok(())).unwrap();
        assert_eq!(mode(&file).unwrap(), 0o600);
        fs::set_permissions(&file, Permissions::from_mode(0o644)).unwrap();
        write_atomic(&file, "newer\r\n", || Ok(())).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"newer\r\n");
        assert_eq!(mode(&file).unwrap(), 0o644);
        // A failed write leaves nothing behind either.
        assert!(write_atomic(&dir.join("missing/TODO.md"), "x", || Ok(())).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// What another program saves until the very last moment is seen.
    #[test]
    fn the_check_comes_after_the_new_content_is_written() {
        let dir = scratch_dir("check");
        let file = dir.join("TODO.md");
        fs::write(&file, "old").unwrap();
        let refused = write_atomic(&file, "new", || {
            let temporary = dir.join(format!(".TODO.md.tmp-{}", std::process::id()));
            assert_eq!(fs::read_to_string(temporary).unwrap(), "new");
            fs::write(&file, "saved elsewhere").unwrap();
            Err("changed".into())
        });
        assert_eq!(refused.unwrap_err(), "changed");
        assert_eq!(fs::read_to_string(&file).unwrap(), "saved elsewhere");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_keeps_line_endings_and_names_the_failing_file() {
        let dir = scratch_dir("read");
        let file = dir.join("TODO.md");
        fs::write(&file, "a\r\nb\rc\n").unwrap();
        assert_eq!(read(&file).unwrap(), "a\r\nb\rc\n");
        fs::write(&file, b"ok\xff").unwrap();
        let not_text = format!("{}: stream did not contain valid UTF-8", file.display());
        assert_eq!(read(&file).unwrap_err(), not_text);
        let prefix = format!("{}: ", dir.join("none.md").display());
        assert!(read(&dir.join("none.md")).unwrap_err().starts_with(&prefix));
        fs::remove_dir_all(&dir).unwrap();
    }
}
