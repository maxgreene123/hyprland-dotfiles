//! Keyboard layouts, variants and options from xkeyboard-config's
//! `evdev.lst`, for the Mouse & Keyboard page.

use std::collections::BTreeMap;

pub const EVDEV_LST: &str = "/usr/share/X11/xkb/rules/evdev.lst";

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Xkb {
    /// Sorted by description.
    pub layouts: Vec<Item>,
    /// Layout name → its variants, in file order.
    pub variants: BTreeMap<String, Vec<Item>>,
    /// `group:option` entries (group headings left out), in file order.
    pub options: Vec<Item>,
}

impl Xkb {
    pub fn knows_option(&self, name: &str) -> bool {
        self.options.iter().any(|o| o.name == name)
    }
}

/// Parses `evdev.lst`: `! layout`, `! variant` (`name  layout: text`) and
/// `! option` sections of `  name  description` lines.
pub fn parse(text: &str) -> Xkb {
    let mut xkb = Xkb::default();
    let mut section = "";
    for line in text.lines() {
        if let Some(name) = line.strip_prefix('!') {
            section = match name.trim() {
                "layout" => "layout",
                "variant" => "variant",
                "option" => "option",
                _ => "",
            };
            continue;
        }
        let line = line.trim();
        let Some((name, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim();
        match section {
            "layout" => xkb.layouts.push(Item {
                name: name.into(),
                description: rest.into(),
            }),
            "variant" => {
                if let Some((layout, description)) = rest.split_once(':') {
                    xkb.variants
                        .entry(layout.trim().into())
                        .or_default()
                        .push(Item {
                            name: name.into(),
                            description: description.trim().into(),
                        });
                }
            }
            "option" if name.contains(':') => xkb.options.push(Item {
                name: name.into(),
                description: rest.into(),
            }),
            _ => {}
        }
    }
    xkb.layouts
        .sort_by_key(|item| item.description.to_lowercase());
    xkb
}

/// Reads and parses the system list. Blocking.
pub fn load() -> Result<Xkb, String> {
    let text = std::fs::read_to_string(EVDEV_LST).map_err(|e| format!("{EVDEV_LST}: {e}"))?;
    Ok(parse(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
! model
  pc105           Generic 105-key PC
! layout
  us              English (US)
  al              Albanian
  de              German
! variant
  intl            us: English (US, intl., with dead keys)
  dvorak          us: English (Dvorak)
  nodeadkeys      de: German (no dead keys)
! option
  grp                  Switching to another layout
  grp:alt_shift_toggle Alt+Shift
  caps                 Caps Lock behavior
  caps:escape          Make Caps Lock an additional Esc
";

    #[test]
    fn parses_sections() {
        let xkb = parse(SAMPLE);
        let layouts: Vec<_> = xkb.layouts.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(layouts, ["al", "us", "de"]);
        assert_eq!(xkb.layouts[1].description, "English (US)");
        let us: Vec<_> = xkb.variants["us"].iter().map(|v| v.name.as_str()).collect();
        assert_eq!(us, ["intl", "dvorak"]);
        assert_eq!(xkb.variants["de"][0].description, "German (no dead keys)");
        let options: Vec<_> = xkb.options.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(options, ["grp:alt_shift_toggle", "caps:escape"]);
        assert!(xkb.knows_option("caps:escape") && !xkb.knows_option("caps"));
    }

    /// Read-only: the installed list parses and has the usual entries.
    #[test]
    fn system_list_parses_when_installed() {
        let Ok(xkb) = load() else { return };
        assert!(xkb.layouts.iter().any(|l| l.name == "us"));
        assert!(xkb.knows_option("caps:escape"));
    }
}
