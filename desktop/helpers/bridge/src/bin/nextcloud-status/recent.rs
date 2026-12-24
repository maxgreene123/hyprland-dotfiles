//! The client's recent-files menu as rows for the panels.

use std::path::{Path, PathBuf};

use serde::Serialize;
use shell_bridge::dbus::{Props, prop};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    name: String,
    /// Relative to the synced folder when inside it.
    folder: String,
    /// Empty for a deleted file.
    path: String,
    kind: String,
    time: String,
    /// Identical neighbours merged into this row.
    count: u32,
}

/// The panel makes an item for each row at once.
const MOST_ROWS: usize = 50;

impl Row {
    /// All but the count.
    fn file(&self) -> [&str; 5] {
        [&self.name, &self.folder, &self.path, &self.kind, &self.time]
    }
}

/// Menu items, oldest first as the client lists them, to the newest
/// `MOST_ROWS` rows, newest first. Items that are no recent files are
/// skipped.
pub fn recent_files(items: &[Props], root: &str) -> Vec<Row> {
    let root = Path::new(root);
    let mut rows: Vec<Row> = Vec::new();
    for row in items.iter().rev().filter_map(|item| row(item, root)) {
        let full = rows.len() == MOST_ROWS;
        match rows.last_mut() {
            // Deleted files are named by their cut label alone, which can
            // leave neighbours identical.
            Some(last) if last.file() == row.file() => last.count += 1,
            _ if full => break,
            _ => rows.push(row),
        }
    }
    rows
}

fn row(item: &Props, root: &Path) -> Option<Row> {
    let label: String = prop(item, "label")?;
    let (label, kind, time) = parse_label(&label)?;
    let target: String = prop(item, "target").unwrap_or_default();
    // Without repeated or trailing slashes.
    let target: PathBuf = Path::new(&target).components().collect();
    // A deleted file has no target: only its label names it. The synced
    // folder itself is no file inside it.
    let relative = match target.strip_prefix(root) {
        _ if target.as_os_str().is_empty() => Path::new(label),
        Ok(inside) if inside.file_name().is_some() => inside,
        _ => &target,
    };
    let text = |path: &Path| path.to_string_lossy().into_owned();
    Some(Row {
        name: relative
            .file_name()
            .map(|name| text(name.as_ref()))
            .unwrap_or_default(),
        folder: relative.parent().map(text).unwrap_or_default(),
        path: text(&target),
        kind: kind.into(),
        time: time.into(),
        count: 1,
    })
}

/// "Folder/file.pdf (Downloaded, 23:32)" as label, kind and time. The
/// client cuts the path to 19 characters and "…". A kind has brackets only
/// in the new name of a file: "Moved to file (1).pdf".
fn parse_label(text: &str) -> Option<(&str, &str, &str)> {
    let (text, time) = text.strip_suffix(')')?.rsplit_once(", ")?;
    let plain = text.rsplit_once(" (");
    let (label, kind) = plain
        .filter(|(_, kind)| !kind.contains(['(', ')']))
        .or_else(|| {
            let (label, _) = text.split_once(" (Moved to ")?;
            Some((label, &text[label.len() + 2..]))
        })?;
    let (hours, minutes) = time.split_once(':')?;
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let valid = !kind.is_empty()
        && matches!(hours.len(), 1 | 2)
        && minutes.len() == 2
        && digits(hours)
        && digits(minutes);
    valid.then_some((label, kind, time))
}

#[cfg(test)]
mod tests {
    use glib::prelude::*;

    use super::*;

    const HOME: &str = "/tmp/Nextcloud";

    fn item(label: &str, target: &str) -> Props {
        let entries = [("label", label), ("target", target)];
        entries
            .map(|(key, value)| (key.to_owned(), value.to_variant()))
            .into()
    }

    /// A menu as the client sends it: oldest first, paths cut to 19
    /// characters and "…", deleted files without a target.
    fn menu() -> Vec<Props> {
        let mut items = vec![
            item("sixth.txt (Uploaded, 18:02)", &format!("{HOME}/sixth.txt")),
            item(
                "Archive/report.pdf (Moved to Archive/report.pdf, 19:30)",
                &format!("{HOME}/Archive/report.pdf"),
            ),
            item(
                "Documents/thesis.do… (Error, 20:44)",
                &format!("{HOME}/Documents/thesis.docx"),
            ),
            item("old-notes.txt (Deleted, 21:05)", ""),
        ];
        items.extend((0..9).map(|_| item("Onedrive-UGA/UGA Cl… (Deleted, 21:42)", "")));
        items.extend((0..2).map(|_| item("Onedrive-UGA/UGA Cl… (Deleted, 21:44)", "")));
        items.push(item(
            "Photos/beach.jpg (Downloaded, 22:10)",
            &format!("{HOME}/Photos/beach.jpg"),
        ));
        items.push(item(
            "Documents/Backup/Ob… (Downloaded, 22:55)",
            &format!("{HOME}//Documents/Backup/Obsidian Fall 2025-2026.zip"),
        ));
        items.push(item(
            "Documents/Budget 20… (Uploaded, 23:32)",
            &format!("{HOME}/Documents/Budget 2027 with a long name that elides.ods"),
        ));
        items
    }

    #[test]
    fn reads_the_clients_menu_newest_first() {
        let rows = recent_files(&menu(), HOME);
        let found: Vec<_> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.folder.as_str(), row.count))
            .collect();
        let expected = [
            (
                "Budget 2027 with a long name that elides.ods",
                "Documents",
                1,
            ),
            ("Obsidian Fall 2025-2026.zip", "Documents/Backup", 1),
            ("beach.jpg", "Photos", 1),
            ("UGA Cl…", "Onedrive-UGA", 2),
            ("UGA Cl…", "Onedrive-UGA", 9),
            ("old-notes.txt", "", 1),
            ("thesis.docx", "Documents", 1),
            ("report.pdf", "Archive", 1),
            ("sixth.txt", "", 1),
        ];
        assert_eq!(found, expected);
    }

    /// The client lists every deletion since it started.
    #[test]
    fn a_long_menu_gives_the_newest_rows() {
        let deleted = |number| item(&format!("Old/{number}.jpg (Deleted, 12:00)"), "");
        let mut items: Vec<Props> = (0..5000).map(deleted).collect();
        items.extend((0..9).map(|_| item("Photos/Summer 2019 … (Deleted, 12:01)", "")));
        let rows = recent_files(&items, HOME);
        assert_eq!(rows.len(), MOST_ROWS);
        assert_eq!((rows[0].count, rows[1].name.as_str()), (9, "4999.jpg"));
        // The last one still counts what merges into it.
        items.splice(..0, (0..5000).map(|_| deleted(0)));
        let rows = recent_files(&items[..5000 + MOST_ROWS], HOME);
        assert_eq!(rows.last().unwrap().count, 5001);
    }

    #[test]
    fn rows_carry_paths_kinds_and_times() {
        let rows = recent_files(&menu(), &format!("{HOME}/"));
        assert_eq!(rows[1].folder, "Documents/Backup");
        assert_eq!(
            rows[1].path,
            format!("{HOME}/Documents/Backup/Obsidian Fall 2025-2026.zip")
        );
        assert_eq!(rows[3].path, "");
        assert_eq!(rows[7].kind, "Moved to Archive/report.pdf");
        assert_eq!(
            serde_json::to_value(&rows[2]).unwrap(),
            serde_json::json!({
                "name": "beach.jpg", "folder": "Photos", "path": "/tmp/Nextcloud/Photos/beach.jpg",
                "kind": "Downloaded", "time": "22:10", "count": 1
            })
        );
    }

    #[test]
    fn paths_outside_the_folder_stay_absolute() {
        let folder = |target: &str, root: &str| {
            let rows = recent_files(&[item("x (Uploaded, 1:00)", target)], root);
            (rows[0].folder.clone(), rows[0].name.clone())
        };
        assert_eq!(
            folder("/elsewhere/x", HOME),
            ("/elsewhere".into(), "x".into())
        );
        assert_eq!(folder("/tmp/Nextcloud2/x", HOME).0, "/tmp/Nextcloud2");
        assert_eq!(folder(HOME, HOME), ("/tmp".into(), "Nextcloud".into()));
        // No synced folder path: every target stays absolute.
        assert_eq!(folder("/tmp/Nextcloud/a/x", "").0, "/tmp/Nextcloud/a");
        // Only "Folder/" is left of a deleted folder's label.
        let rows = recent_files(&[item("Photos/ (Deleted, 1:00)", "")], HOME);
        assert_eq!(
            (rows[0].folder.as_str(), rows[0].name.as_str()),
            ("", "Photos")
        );
    }

    #[test]
    fn items_that_are_no_recent_files_are_skipped() {
        let no_label: Props = [("target".to_owned(), "/x".to_variant())].into();
        let number_label: Props = [("label".to_owned(), 7.to_variant())].into();
        let number_target: Props = [
            ("label".to_owned(), "a (b, 1:00)".to_variant()),
            ("target".to_owned(), 7.to_variant()),
        ]
        .into();
        let items = [
            no_label,
            number_label,
            item("Open Nextcloud", ""),
            number_target,
        ];
        let rows = recent_files(&items, HOME);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].name.as_str(), rows[0].path.as_str()), ("a", ""));
    }

    #[test]
    fn labels() {
        let cases = [
            ("a (b, 1:00)", Some(("a", "b", "1:00"))),
            ("a (b, 12:00)", Some(("a", "b", "12:00"))),
            (
                "Doc (1).pdf (Uploaded, 12:00)",
                Some(("Doc (1).pdf", "Uploaded", "12:00")),
            ),
            ("a (b) (c, 1:00)", Some(("a (b)", "c", "1:00"))),
            ("a (b, c, 1:00)", Some(("a", "b, c", "1:00"))),
            (" (b, 1:00)", Some(("", "b", "1:00"))),
            // Only a new name can hold brackets.
            (
                "a.pdf (Moved to b/a (1).pdf, 19:30)",
                Some(("a.pdf", "Moved to b/a (1).pdf", "19:30")),
            ),
            (
                "a (2).pdf (Moved to a (Moved to b), 9:30)",
                Some(("a (2).pdf", "Moved to a (Moved to b)", "9:30")),
            ),
            (
                "a (Moved to b) (c, 1:00)",
                Some(("a (Moved to b)", "c", "1:00")),
            ),
            ("(b, 1:00)", None),
            ("a(b, 1:00)", None),
            ("a (, 1:00)", None),
            ("a (b,1:00)", None),
            ("a (b, 123:00)", None),
            ("a (b, 1:0)", None),
            ("a (b, :00)", None),
            ("a (b, 1:2:00)", None),
            ("a (b), c, 1:00)", None),
            ("a (b, 1:00) ", None),
            ("a (b, 1:00))", None),
            ("a (b, ١:٠٠)", None),
            ("Open Nextcloud", None),
            ("", None),
        ];
        for (text, parsed) in cases {
            assert_eq!(parse_label(text), parsed, "{text:?}");
        }
    }
}
