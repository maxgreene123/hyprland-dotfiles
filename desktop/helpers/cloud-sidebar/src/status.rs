//! What the OneDrive entry says: the same rules as the Quickshell OneDrive
//! service, without the journal, over the unit state, the client's status
//! file and its config.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::cloudproviders::Status;

/// Unit states where sync is off.
pub const STOPPED: [&str; 3] = ["inactive", "deactivating", "failed"];

/// `$XDG_CONFIG_HOME/onedrive`. The XDG spec treats unset, empty and
/// relative values as unset.
pub fn config_dir() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| PathBuf::from(expand_user("~")).join(".config"))
        .join("onedrive")
}

/// The client's monitor-status.json; an empty object when it is missing or
/// not JSON.
pub fn read_status(config: &Path) -> Value {
    fs::read(config.join("monitor-status.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| Value::Object(Default::default()))
}

/// The sync folder from the client's config, `~/OneDrive` when unset.
pub fn sync_dir(config: &Path) -> String {
    sync_dir_in(&fs::read_to_string(config.join("config")).unwrap_or_default())
}

fn sync_dir_in(text: &str) -> String {
    // Read as text: \r\n and a lone \r end lines too.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    expand_user(sync_dir_value(&text).unwrap_or("~/OneDrive"))
}

/// The value the regex `^\s*sync_dir\s*=\s*"?([^"\n]+?)"?\s*$` (multiline)
/// captures first, backtracking included. Its `\s` spans lines.
fn sync_dir_value(text: &str) -> Option<&str> {
    let mut starts = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1));
    starts.find_map(|start| {
        let rest = text[start..]
            .trim_start_matches(is_space)
            .strip_prefix("sync_dir")?;
        value(rest.trim_start_matches(is_space).strip_prefix('=')?)
    })
}

/// `\s*"?([^"\n]+?)"?\s*$`: the blanks give characters back from the right,
/// the quote is taken first, and the group grows from one character.
fn value(rest: &str) -> Option<&str> {
    let blank = rest.len() - rest.trim_start_matches(is_space).len();
    let mut cuts: Vec<usize> = rest[..blank].char_indices().map(|(i, _)| i).collect();
    cuts.push(blank);
    cuts.into_iter().rev().find_map(|cut| {
        let after = &rest[cut..];
        after
            .strip_prefix('"')
            .into_iter()
            .chain([after])
            .find_map(group)
    })
}

/// `([^"\n]+?)"?\s*$`: the shortest group the rest of its line can follow.
fn group(text: &str) -> Option<&str> {
    for (i, c) in text.char_indices() {
        if c == '"' || c == '\n' {
            return None;
        }
        let tail = &text[i + c.len_utf8()..];
        if line_ends(tail.strip_prefix('"').unwrap_or(tail)) {
            return Some(&text[..i + c.len_utf8()]);
        }
    }
    None
}

/// `\s*$` (multiline): nothing but blanks before a newline or the end.
fn line_ends(text: &str) -> bool {
    text.chars()
        .find(|&c| c == '\n' || !is_space(c))
        .is_none_or(|c| c == '\n')
}

/// The regex's `\s`: Unicode white space and the separators U+001C–U+001F.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `~` and `~/…` to the home folder: `$HOME`, else the user database.
/// `~user` stays as it is.
fn expand_user(path: &str) -> String {
    let Some(rest) = path.strip_prefix('~') else {
        return path.to_owned();
    };
    if !rest.is_empty() && !rest.starts_with('/') {
        return path.to_owned();
    }
    let home = env::var_os("HOME").map_or_else(glib::home_dir, PathBuf::from);
    let expanded = format!("{}{rest}", home.to_string_lossy().trim_end_matches('/'));
    if expanded.is_empty() {
        "/".to_owned()
    } else {
        expanded
    }
}

/// The entry's status and its details for a unit state and status file.
pub fn describe(unit: &str, file: &Value, now: &glib::DateTime) -> (Status, String) {
    let text = |pointer| file.pointer(pointer).and_then(Value::as_str);
    let result = text("/sync/last_cycle/result");
    let process = text("/process/state");
    let (status, details) = if unit == "failed" {
        (
            Status::Error,
            "The service stopped. A config change may need Resync.",
        )
    } else if STOPPED.contains(&unit) {
        (Status::Idle, "Paused")
    } else if unit == "activating" {
        (Status::Syncing, "Starting…")
    } else if result == Some("partial_failure") {
        (Status::Error, "The last sync had failures.")
    } else if result == Some("service_unreachable")
        || text("/conditions/onedrive_reachability") == Some("unreachable")
    {
        (Status::Error, "OneDrive is unreachable.")
    } else if result == Some("time_unsafe") {
        (Status::Error, "The system clock is off.")
    } else if process == Some("degraded") {
        (Status::Error, "The client needs attention.")
    } else if unit == "active" && process == Some("idle") {
        return (Status::Idle, last_sync(file, now));
    } else {
        (Status::Syncing, "Syncing…")
    };
    (status, details.to_owned())
}

/// "Up to date", with the last sync's local time: the time alone when it
/// was today (by `now`, local), else the date as well.
fn last_sync(file: &Value, now: &glib::DateTime) -> String {
    file.pointer("/sync/last_successful_sync_at")
        .and_then(Value::as_str)
        // A time without an offset is local time.
        .and_then(|text| glib::DateTime::from_iso8601(text, Some(&glib::TimeZone::local())).ok())
        .and_then(|when| when.to_local().ok())
        .and_then(|when| {
            let format = if when.ymd() == now.ymd() {
                "Up to date, synced at %H:%M"
            } else {
                "Up to date, synced %b %-d %H:%M"
            };
            when.format(format).ok()
        })
        .map_or_else(|| "Up to date".to_owned(), String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    /// 23:00 local time on 21 December 2026.
    fn evening() -> glib::DateTime {
        glib::DateTime::from_local(2026, 12, 21, 23, 0, 0.0).unwrap()
    }

    fn synced_at(when: &str) -> Value {
        json!({
            "process": {"state": "idle"},
            "sync": {"last_cycle": {"result": "success"}, "last_successful_sync_at": when},
        })
    }

    /// A new, empty folder for a test: `$TMPDIR/cloud-sidebar-<name>-<pid>`.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("cloud-sidebar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unit_states_come_first() {
        let now = evening();
        // Problems in the file do not hide a stopped or starting unit.
        let troubled = json!({
            "process": {"state": "degraded"},
            "sync": {"last_cycle": {"result": "partial_failure"}},
            "conditions": {"onedrive_reachability": "unreachable"},
        });
        for file in [json!({}), troubled] {
            let failed = describe("failed", &file, &now);
            assert_eq!(
                failed,
                (
                    Status::Error,
                    "The service stopped. A config change may need Resync.".into()
                )
            );
            for unit in ["inactive", "deactivating"] {
                assert_eq!(describe(unit, &file, &now), (Status::Idle, "Paused".into()));
            }
            assert_eq!(
                describe("activating", &file, &now),
                (Status::Syncing, "Starting…".into())
            );
        }
    }

    #[test]
    fn file_problems_in_order() {
        let now = evening();
        let cases = [
            (
                json!({"sync": {"last_cycle": {"result": "partial_failure"}},
                       "conditions": {"onedrive_reachability": "unreachable"}}),
                "The last sync had failures.",
            ),
            (
                json!({"sync": {"last_cycle": {"result": "service_unreachable"}}}),
                "OneDrive is unreachable.",
            ),
            (
                json!({"sync": {"last_cycle": {"result": "success"}},
                       "conditions": {"onedrive_reachability": "unreachable"},
                       "process": {"state": "degraded"}}),
                "OneDrive is unreachable.",
            ),
            (
                json!({"sync": {"last_cycle": {"result": "time_unsafe"}},
                       "process": {"state": "degraded"}}),
                "The system clock is off.",
            ),
            (
                json!({"process": {"state": "degraded"}}),
                "The client needs attention.",
            ),
        ];
        // Any running or unknown unit state reports them.
        for unit in ["active", "reloading", ""] {
            for (file, details) in &cases {
                assert_eq!(
                    describe(unit, file, &now),
                    (Status::Error, (*details).into()),
                    "{unit} {file}"
                );
            }
        }
    }

    #[test]
    fn idle_only_when_active() {
        let now = evening();
        let file = synced_at("2026-12-21T09:05:00");
        assert_eq!(
            describe("active", &file, &now),
            (Status::Idle, "Up to date, synced at 09:05".into())
        );
        for unit in ["reloading", "", "maintenance"] {
            assert_eq!(
                describe(unit, &file, &now),
                (Status::Syncing, "Syncing…".into())
            );
        }
        for state in [json!("syncing"), json!(null), json!(1)] {
            let file = json!({"process": {"state": state}});
            assert_eq!(
                describe("active", &file, &now),
                (Status::Syncing, "Syncing…".into())
            );
        }
        assert_eq!(
            describe("active", &json!({}), &now),
            (Status::Syncing, "Syncing…".into())
        );
    }

    /// Fields of the wrong type count as missing; the file can be any JSON.
    #[test]
    fn odd_files_read_as_empty() {
        let now = evening();
        for file in [
            json!([]),
            json!("idle"),
            json!(null),
            json!({"process": "degraded", "sync": [1], "conditions": 0}),
            json!({"sync": {"last_cycle": {"result": 3}}, "process": {"state": ["idle"]}}),
        ] {
            assert_eq!(
                describe("active", &file, &now),
                (Status::Syncing, "Syncing…".into()),
                "{file}"
            );
        }
    }

    #[test]
    fn last_sync_names_the_day_only_when_not_today() {
        let now = evening();
        let detail = |when: &str| describe("active", &synced_at(when), &now).1;
        assert_eq!(detail("2026-12-21T09:05:00"), "Up to date, synced at 09:05");
        assert_eq!(
            detail("2026-12-21T00:00:59.9999999"),
            "Up to date, synced at 00:00"
        );
        assert_eq!(
            detail("2026-12-20T23:59:00"),
            "Up to date, synced Dec 20 23:59"
        );
        // No padding on the day.
        assert_eq!(
            detail("2026-12-05T07:30:00"),
            "Up to date, synced Dec 5 07:30"
        );
        assert_eq!(
            detail("2025-12-21T09:05:00"),
            "Up to date, synced Dec 21 09:05"
        );
        assert_eq!(
            detail("2026-01-02T13:45:00"),
            "Up to date, synced Jan 2 13:45"
        );
    }

    /// The client writes UTC with seven decimals; the entry shows local time.
    #[test]
    fn last_sync_is_in_local_time() {
        let instant = glib::DateTime::from_utc(2026, 12, 21, 14, 5, 0.0).unwrap();
        let local = instant.to_local().unwrap();
        let today = local.format("Up to date, synced at %H:%M").unwrap();
        let file = synced_at("2026-12-21T14:05:00.7440095Z");
        assert_eq!(last_sync(&file, &local), today);
        let offset = synced_at("2026-12-21T19:35:00+05:30");
        assert_eq!(last_sync(&offset, &local), today);
        let next_day = local.add_days(1).unwrap();
        let other = local.format("Up to date, synced %b %-d %H:%M").unwrap();
        assert_eq!(last_sync(&file, &next_day), other);
    }

    #[test]
    fn last_sync_without_a_time() {
        let now = evening();
        for file in [
            json!({}),
            json!({"sync": null}),
            json!({"sync": "2026-12-21T09:05:00"}),
            json!({"sync": {"last_successful_sync_at": 1_766_300_000}}),
            synced_at(""),
            synced_at("yesterday"),
            synced_at("2026-12-21T9:05:00"),
        ] {
            assert_eq!(last_sync(&file, &now), "Up to date", "{file}");
        }
    }

    #[test]
    fn sync_dir_forms() {
        let home = expand_user("~");
        let cases = [
            (
                "sync_dir = \"~/Documents/OneDrive\"\n",
                format!("{home}/Documents/OneDrive"),
            ),
            ("sync_dir = ~/My Files  \n", format!("{home}/My Files")),
            ("sync_dir=/srv/onedrive", "/srv/onedrive".to_owned()),
            ("  sync_dir\t=\t\"/srv/a b\"\r\n", "/srv/a b".to_owned()),
            ("sync_dir = \"~\"", home.clone()),
            ("sync_dir = ~other/OneDrive", "~other/OneDrive".to_owned()),
            ("sync_dir = relative/dir", "relative/dir".to_owned()),
            // The first line that matches wins; others are skipped.
            (
                "# sync_dir = \"/old\"\nsync_dir = \"bad\" # note\nsync_dir = \"/new\"\nsync_dir = \"/later\"\n",
                "/new".to_owned(),
            ),
            // The regex's corners: an empty value keeps its blank, and `\s`
            // reaches across lines.
            ("sync_dir = ", " ".to_owned()),
            ("sync_dir =\n\"/next/line\"", "/next/line".to_owned()),
            ("sync_dir = \"unclosed", "unclosed".to_owned()),
            ("x = 1\rsync_dir = /cr\r", "/cr".to_owned()),
            ("sync_dir = a\rb", "a".to_owned()),
        ];
        for (text, expected) in cases {
            assert_eq!(sync_dir_in(text), expected, "{text:?}");
        }
    }

    #[test]
    fn sync_dir_defaults_to_onedrive_in_home() {
        let default = format!("{}/OneDrive", expand_user("~"));
        for text in [
            "",
            "# sync_dir = \"/x\"",
            "sync_dir_extra = \"/x\"",
            "sync_dir = \"\"",
            "sync_dir = a\"b",
            "monitor_interval = \"300\"",
        ] {
            assert_eq!(sync_dir_in(text), default, "{text:?}");
        }
        let missing = scratch_dir("no-config");
        assert_eq!(sync_dir(&missing), default);
        fs::remove_dir_all(&missing).unwrap();
    }

    #[test]
    fn sync_dir_reads_the_config_file() {
        let dir = scratch_dir("config");
        fs::write(dir.join("config"), "sync_dir = \"/data/OneDrive\"\n").unwrap();
        assert_eq!(sync_dir(&dir), "/data/OneDrive");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn status_file_reading() {
        let dir = scratch_dir("status");
        let empty = Value::Object(Default::default());
        assert_eq!(read_status(&dir), empty);
        let file = dir.join("monitor-status.json");
        for bad in [
            "",
            "{",
            "{\"process\": {\"state\": \"idle\"}",
            "NaN",
            "\u{feff}{}",
        ] {
            fs::write(&file, bad).unwrap();
            assert_eq!(read_status(&dir), empty, "{bad:?}");
        }
        fs::write(&file, b"{\"a\": \"\xff\"}").unwrap();
        assert_eq!(read_status(&dir), empty);
        fs::write(&file, "{\"process\": {\"state\": \"idle\"}}").unwrap();
        assert_eq!(read_status(&dir), json!({"process": {"state": "idle"}}));
        fs::write(&file, "[1, 2]").unwrap();
        assert_eq!(read_status(&dir), json!([1, 2]));
        fs::remove_dir_all(&dir).unwrap();
    }
}
