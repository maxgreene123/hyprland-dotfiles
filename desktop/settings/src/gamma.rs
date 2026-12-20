//! Night light through wl-gammarelay-rs on the session bus, with `busctl`
//! like the keybinds in hyprland.lua. Checked with
//! `busctl --user introspect rs.wl-gammarelay /`: `Temperature` is `q`
//! (kelvin, 6500 = neutral) and `Brightness` is `d` (1 = full).
//!
//! Blocking: call from a worker thread.

use crate::hypr::lua_num;
use crate::system;

const SERVICE: &str = "rs.wl-gammarelay";
const INTERFACE: &str = "rs.wl.gammarelay";
/// What wl-gammarelay-rs starts with: no colour change, full brightness.
pub const NEUTRAL_KELVIN: u32 = 6500;

fn clamp(temperature: u32, brightness: f64) -> (u32, String) {
    let brightness = if brightness.is_finite() {
        brightness.clamp(0.1, 1.0)
    } else {
        1.0
    };
    (temperature.clamp(1000, 10000), lua_num(brightness))
}

/// `busctl` arguments for `verb` (`get-property`, `set-property`) on the
/// property `name`.
fn property_args(verb: &str, name: &str) -> Vec<String> {
    ["--user", "--", verb, SERVICE, "/", INTERFACE, name]
        .map(str::to_owned)
        .to_vec()
}

/// `busctl` arguments that set both properties, in order.
fn set_commands(temperature: u32, brightness: f64) -> [Vec<String>; 2] {
    let (kelvin, brightness) = clamp(temperature, brightness);
    let set = |name: &str, sig: &str, value: String| {
        let mut args = property_args("set-property", name);
        args.extend([sig.to_owned(), value]);
        args
    };
    [
        set("Temperature", "q", kelvin.to_string()),
        set("Brightness", "d", brightness),
    ]
}

/// Sets the live temperature and brightness.
pub fn apply(temperature: u32, brightness: f64) -> Result<(), String> {
    for args in set_commands(temperature, brightness) {
        system::run("busctl", &args)?;
    }
    Ok(())
}

/// Parses `busctl get-property` output such as `q 6500` or `d 0.85`.
fn parse_value(text: &str) -> Option<f64> {
    let (_, value) = text.trim().split_once(' ')?;
    value.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// The live `(temperature, brightness)`; an error when wl-gammarelay-rs is
/// not running.
pub fn read() -> Result<(u32, f64), String> {
    let get = |name: &str| -> Result<f64, String> {
        let out = system::run("busctl", &property_args("get-property", name))?;
        parse_value(&out).ok_or_else(|| format!("busctl {name}: unexpected {:?}", out.trim()))
    };
    Ok((get("Temperature")?.round() as u32, get("Brightness")?))
}

/// A shell line for the session-start block in generated.lua. It retries
/// for up to ten seconds because wl-gammarelay-rs starts in the same
/// moment. Only numbers are interpolated.
pub fn startup_shell(temperature: u32, brightness: f64) -> String {
    let [temp, bright] = set_commands(temperature, brightness);
    format!(
        "i=0; while [ $i -lt 40 ]; do busctl {} && busctl {} && break; i=$((i + 1)); sleep 0.25; done",
        temp.join(" "),
        bright.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_match_the_keybinds_and_clamp() {
        let [temp, bright] = set_commands(4500, 0.85);
        assert_eq!(
            temp.join(" "),
            "--user -- set-property rs.wl-gammarelay / rs.wl.gammarelay Temperature q 4500"
        );
        assert_eq!(
            bright.join(" "),
            "--user -- set-property rs.wl-gammarelay / rs.wl.gammarelay Brightness d 0.85"
        );
        let [temp, bright] = set_commands(50_000, f64::NAN);
        assert!(temp.last().unwrap() == "10000" && bright.last().unwrap() == "1");
        let [_, bright] = set_commands(3000, 0.0);
        assert_eq!(bright.last().unwrap(), "0.1");
    }

    #[test]
    fn parses_busctl_values() {
        assert_eq!(parse_value("q 6500\n"), Some(6500.0));
        assert_eq!(parse_value("d 0.85"), Some(0.85));
        assert_eq!(parse_value("garbage"), None);
    }
}
