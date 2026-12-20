//! `~/.config/hypr/hypridle.conf` from the Power settings. hypridle has no
//! include mechanism, so the whole file is generated; with the defaults it
//! has the same body as the repo's `desktop/hyprland/hypridle.conf`.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::store::Power;
use crate::system;

const HEADER: &str = "\
# hypridle, started by hypridle.service. Written by hyprland-settings (Power
# page) from ~/.config/hyprland-settings/settings.json; rerunning the installer
# restores the repo default: no idle timers, and the screen locks before the
# system sleeps.
";

const DPMS_OFF: &str = "hyprctl dispatch 'hl.dsp.dpms({ action = \"disable\" })'";
const DPMS_ON: &str = "hyprctl dispatch 'hl.dsp.dpms({ action = \"enable\" })'";

/// "5 minutes", "1 hour", "90 seconds".
pub fn duration_text(seconds: u32) -> String {
    let (value, unit) = if seconds.is_multiple_of(3600) {
        (seconds / 3600, "hour")
    } else if seconds.is_multiple_of(60) {
        (seconds / 60, "minute")
    } else {
        (seconds, "second")
    };
    format!("{value} {unit}{}", if value == 1 { "" } else { "s" })
}

fn render(power: &Power) -> String {
    let clamp = |s: u32| s.min(86_400);
    let (lock, screen_off, suspend) = (
        clamp(power.lock_after),
        clamp(power.screen_off_after),
        clamp(power.suspend_after),
    );
    let mut out = String::from(HEADER);
    out.push_str("\ngeneral {\n");
    out.push_str("    # One hyprlock at a time, started like the Super + Ctrl + Q bind.\n");
    out.push_str("    lock_cmd = pidof hyprlock || uwsm app -- hyprlock\n");
    if power.lock_before_sleep {
        out.push_str("    before_sleep_cmd = loginctl lock-session\n");
    }
    if screen_off > 0 {
        // Wake the screen hypridle turned off when the system resumes.
        let _ = writeln!(out, "    after_sleep_cmd = {DPMS_ON}");
    }
    out.push_str("}\n");
    let mut listener = |seconds: u32, what: &str, lines: &[String]| {
        if seconds == 0 {
            return;
        }
        let _ = write!(
            out,
            "\n# {what} after {}.\nlistener {{\n    timeout = {seconds}\n",
            duration_text(seconds)
        );
        for line in lines {
            let _ = writeln!(out, "    {line}");
        }
        out.push_str("}\n");
    };
    listener(
        lock,
        "Lock the screen",
        &["on-timeout = loginctl lock-session".into()],
    );
    listener(
        screen_off,
        "Turn the screen off",
        &[
            format!("on-timeout = {DPMS_OFF}"),
            format!("on-resume = {DPMS_ON}"),
        ],
    );
    listener(
        suspend,
        "Suspend",
        &["on-timeout = systemctl suspend".into()],
    );
    out
}

fn path() -> PathBuf {
    system::hypr_dir().join("hypridle.conf")
}

/// Writes the file and, when hypridle is installed with its user unit,
/// restarts it so the timers apply. Returns whether a restart was queued.
/// Blocking.
///
/// `--no-block`: systemd queues the restart and does it, however long
/// the old hypridle takes to stop (up to the unit's stop timeout, 90 s by
/// default, past `system::run`'s 30 s). A missing or masked unit still
/// fails here. A restart queued while one runs still ends on the newest
/// file: systemd merges it before the start, or runs the job again.
pub fn write_and_restart(power: &Power) -> Result<bool, String> {
    let path = path();
    system::atomic_write(&path, render(power).as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !installed() || !unit_exists() {
        return Ok(false);
    }
    system::run(
        "systemctl",
        &["--user", "--no-block", "restart", "hypridle.service"],
    )?;
    Ok(true)
}

pub fn installed() -> bool {
    system::which("hypridle").is_some()
}

fn unit_exists() -> bool {
    system::run("systemctl", &["--user", "cat", "hypridle.service"]).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repo's default file, as the installer ships it.
    const REPO: &str = include_str!("../../hyprland/hypridle.conf");

    /// Everything after the leading comment block.
    fn body(text: &str) -> String {
        text.lines()
            .skip_while(|l| l.starts_with('#') || l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn defaults_match_the_repo_file() {
        let rendered = render(&Power::default());
        assert_eq!(body(&rendered), body(REPO));
        assert!(rendered.starts_with("# hypridle"));
        assert!(!rendered.contains("listener"));
    }

    #[test]
    fn timers_become_listeners() {
        let power = Power {
            lock_after: 300,
            screen_off_after: 600,
            suspend_after: 3600,
            lock_before_sleep: false,
        };
        let text = render(&power);
        assert!(!text.contains("before_sleep_cmd"));
        assert!(text.contains(
            "    after_sleep_cmd = hyprctl dispatch 'hl.dsp.dpms({ action = \"enable\" })'\n"
        ));
        assert!(text.contains(
            "\n# Lock the screen after 5 minutes.\nlistener {\n    timeout = 300\n    on-timeout = loginctl lock-session\n}\n"
        ));
        assert!(text.contains(
            "listener {\n    timeout = 600\n    on-timeout = hyprctl dispatch 'hl.dsp.dpms({ action = \"disable\" })'\n    on-resume = hyprctl dispatch 'hl.dsp.dpms({ action = \"enable\" })'\n}\n"
        ));
        assert!(text.contains(
            "# Suspend after 1 hour.\nlistener {\n    timeout = 3600\n    on-timeout = systemctl suspend\n}\n"
        ));
        assert_eq!(text.matches("listener {").count(), 3);
    }

    #[test]
    fn only_set_timers_are_written() {
        let power = Power {
            suspend_after: 1800,
            ..Power::default()
        };
        let text = render(&power);
        assert_eq!(text.matches("listener {").count(), 1);
        assert!(text.contains("before_sleep_cmd = loginctl lock-session"));
        assert!(!text.contains("dpms"));
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration_text(60), "1 minute");
        assert_eq!(duration_text(600), "10 minutes");
        assert_eq!(duration_text(7200), "2 hours");
        assert_eq!(duration_text(90), "90 seconds");
    }
}
