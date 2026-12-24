//! `add`, `toggle` and `undo`: one edit at a time per file, each undoable
//! once, and refused when the file changed underneath.

use std::fs::{self, DirBuilder, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::args::{Action, Args};
use crate::{files, tasks};

/// The file around the last edit, kept for one undo.
#[derive(Deserialize)]
struct Backup {
    before: String,
    after: String,
}

/// Applies the edit and returns the file's new text.
pub fn update(path: &Path, args: &Args, state: &Path) -> Result<String, String> {
    let mut folder = DirBuilder::new();
    folder.recursive(true).mode(0o700);
    folder.create(state).map_err(files::failed(state))?;
    let (backup, lock_path) = state_files(path, state);
    // Held until this function returns.
    let lock = File::options().append(true).create(true).open(&lock_path);
    let lock = lock.map_err(files::failed(&lock_path))?;
    lock.lock().map_err(files::failed(&lock_path))?;

    // Replacing it would only take the folder's permission.
    if files::mode(path).map_err(files::failed(path))? & 0o222 == 0 {
        return Err("TODO.md is read-only.".into());
    }
    let before = files::read(path)?;
    let after = match args.action {
        Action::Undo => undo(&backup, &before)?,
        Action::Add => add(&before, args.text.as_deref().unwrap_or_default())?,
        _ => toggle(&before, args)?,
    };
    if args.action != Action::Undo {
        let record = json!({"before": before, "after": after});
        files::write_atomic(&backup, &record.to_string(), || Ok(()))?;
    }
    files::write_atomic(path, &after, || unchanged(path, &before))?;
    if args.action == Action::Undo {
        fs::remove_file(&backup).map_err(files::failed(&backup))?;
    }
    Ok(after)
}

/// The file's backup and lock in `state`, named by the SHA-256 of its path:
/// a fixed-length name for any path, and the same one every run.
fn state_files(path: &Path, state: &Path) -> (PathBuf, PathBuf) {
    let digest = Sha256::digest(path.as_os_str().as_bytes());
    let key: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let file = |extension| state.join(format!("{key}.{extension}"));
    (file("json"), file("lock"))
}

/// Obsidian takes no part in the lock, so it may have saved meanwhile.
fn unchanged(path: &Path, before: &str) -> Result<(), String> {
    if files::read(path)? != before {
        return Err("TODO.md changed while saving. Retry after it refreshes.".into());
    }
    Ok(())
}

/// Appends the task on its own line, with the file's kind of line ending.
fn add(before: &str, text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.contains(['\n', '\r']) {
        return Err("Enter a task on one line.".into());
    }
    let crlf = before.contains("\r\n");
    let newline = if crlf { "\r\n" } else { "\n" };
    let ended = before.is_empty() || before.ends_with('\n');
    let gap = if ended { "" } else { newline };
    Ok(format!("{before}{gap}- [ ] {text}{newline}"))
}

/// Flips the box of the task the panel showed, if it is still that task.
fn toggle(before: &str, args: &Args) -> Result<String, String> {
    let shown = |task: &tasks::Task| {
        Some(task.line) == args.line
            && Some(&task.text) == args.expect_text.as_ref()
            && task.checked == args.checked
    };
    let task = tasks::parse(before).into_iter().find(shown);
    let task = task.ok_or("This task changed in Obsidian. Refresh before toggling it.")?;
    let mut after = before.to_owned();
    after.replace_range(task.mark..=task.mark, if task.checked { " " } else { "x" });
    Ok(after)
}

/// The text before the last edit, if the file is still as that edit left it.
fn undo(backup: &Path, current: &str) -> Result<String, String> {
    if !backup.exists() {
        return Err("No TODO edit to undo.".into());
    }
    let saved: Backup = serde_json::from_str(&files::read(backup)?)
        .map_err(|_| "The undo backup is unreadable.")?;
    if saved.after != current {
        return Err("TODO.md changed in Obsidian; undo would overwrite newer edits.".into());
    }
    Ok(saved.before)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use serde_json::Value;

    use super::*;

    fn note(name: &str, content: &str) -> PathBuf {
        let note = files::scratch_dir(name).join("TODO.md");
        fs::write(&note, content).unwrap();
        note
    }

    /// Runs the edit written as its command-line words; the state folder
    /// is beside the note.
    fn edit(note: &Path, words: &str) -> Result<String, String> {
        let words = format!("--file unused {words}");
        let args = crate::args::parse(words.split(' ').map(str::to_owned)).unwrap();
        update(note, &args, &note.with_file_name("state"))
    }

    #[test]
    fn add_toggle_undo_with_backup() {
        let note = note("cycle", "# T\n- [ ] a");
        let state = note.with_file_name("state");
        fs::set_permissions(&note, fs::Permissions::from_mode(0o640)).unwrap();
        let added = edit(&note, "add --text=bλ").unwrap();
        assert_eq!(added, "# T\n- [ ] a\n- [ ] bλ\n");
        assert_eq!(fs::read_to_string(&note).unwrap(), added);
        assert_eq!(files::mode(&note).unwrap(), 0o640);

        let (backup, lock) = state_files(&note, &state);
        let saved: Value = serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(saved, json!({"before": "# T\n- [ ] a", "after": added}));
        let modes = [&state, &backup].map(|path| files::mode(path).unwrap());
        assert_eq!(modes, [0o700, 0o600]);
        assert!(lock.exists());

        let toggled = edit(&note, "toggle --line=3 --expect-text=bλ --checked=false").unwrap();
        assert_eq!(toggled, "# T\n- [ ] a\n- [x] bλ\n");
        assert_eq!(fs::read_to_string(&note).unwrap(), toggled);
        // One step back only: the toggle, not the add before it.
        assert_eq!(edit(&note, "undo").unwrap(), added);
        assert_eq!(fs::read_to_string(&note).unwrap(), added);
        assert!(!backup.exists());
        assert_eq!(edit(&note, "undo").unwrap_err(), "No TODO edit to undo.");
        fs::remove_dir_all(note.parent().unwrap()).unwrap();
    }

    #[test]
    fn crlf_files_stay_crlf() {
        let note = note("crlf", "# T\r\n\t1) [X] done\r\n- [ ] open");
        let toggled = edit(&note, "toggle --line=2 --expect-text=done --checked=true").unwrap();
        assert_eq!(toggled, "# T\r\n\t1) [ ] done\r\n- [ ] open");
        let added = edit(&note, "add --text=new").unwrap();
        assert_eq!(added, "# T\r\n\t1) [ ] done\r\n- [ ] open\r\n- [ ] new\r\n");
        assert_eq!(fs::read(&note).unwrap(), added.as_bytes());
        assert_eq!(edit(&note, "undo").unwrap(), toggled);
        fs::remove_dir_all(note.parent().unwrap()).unwrap();
    }

    #[test]
    fn add_puts_one_trimmed_task_on_a_new_line() {
        assert_eq!(add("", "a").unwrap(), "- [ ] a\n");
        assert_eq!(add("x\n\n", " a b\t").unwrap(), "x\n\n- [ ] a b\n");
        assert_eq!(add("x", "-a").unwrap(), "x\n- [ ] -a\n");
        for text in ["", "  ", "a\nb", "a\rb"] {
            assert_eq!(add("x\n", text).unwrap_err(), "Enter a task on one line.");
        }
    }

    /// The folder would let it be replaced all the same.
    #[test]
    fn a_read_only_note_is_left_alone() {
        let note = note("read-only", "- [ ] a\n");
        edit(&note, "add --text=b").unwrap();
        fs::set_permissions(&note, fs::Permissions::from_mode(0o444)).unwrap();
        for words in [
            "add --text=c",
            "toggle --line=1 --expect-text=a --checked=false",
            "undo",
        ] {
            let refused = edit(&note, words).unwrap_err();
            assert_eq!(refused, "TODO.md is read-only.", "{words}");
        }
        assert_eq!(fs::read_to_string(&note).unwrap(), "- [ ] a\n- [ ] b\n");
        fs::remove_dir_all(note.parent().unwrap()).unwrap();
    }

    #[test]
    fn conflicts_are_refused() {
        let content = "- [X] done\n- [ ] open\n";
        let note = note("conflicts", content);
        // The other state, another text, no such line, no task named.
        for toggle in [
            "toggle --line=1 --expect-text=done --checked=false",
            "toggle --line=2 --expect-text=other --checked=false",
            "toggle --line=3 --expect-text=open --checked=false",
            "toggle --line=0 --expect-text=done --checked=true",
            "toggle",
        ] {
            let changed = "This task changed in Obsidian. Refresh before toggling it.";
            assert_eq!(edit(&note, toggle).unwrap_err(), changed, "{toggle}");
        }
        assert_eq!(edit(&note, "add").unwrap_err(), "Enter a task on one line.");
        assert_eq!(edit(&note, "undo").unwrap_err(), "No TODO edit to undo.");
        assert_eq!(fs::read_to_string(&note).unwrap(), content);

        edit(&note, "toggle --line=1 --expect-text=done --checked=true").unwrap();
        fs::write(&note, "- [ ] newer\n").unwrap();
        let newer = "TODO.md changed in Obsidian; undo would overwrite newer edits.";
        assert_eq!(edit(&note, "undo").unwrap_err(), newer);
        let saving = "TODO.md changed while saving. Retry after it refreshes.";
        assert_eq!(unchanged(&note, content).unwrap_err(), saving);
        let backup = state_files(&note, &note.with_file_name("state")).0;
        fs::write(backup, "{\"after\": 1}").unwrap();
        let unreadable = edit(&note, "undo").unwrap_err();
        assert_eq!(unreadable, "The undo backup is unreadable.");
        assert_eq!(fs::read_to_string(&note).unwrap(), "- [ ] newer\n");
        fs::remove_dir_all(note.parent().unwrap()).unwrap();
    }
}
