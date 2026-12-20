# Hyprland

Hyprland is the compositor. Everything in this folder except the Markdown files installs to `~/.config/hypr/`.

| File | What it does |
| --- | --- |
| `hyprland.lua` | The main config, in Hyprland's Lua format. |
| `hypridle.conf` | Idle and sleep: no idle timers, and the screen locks before the system sleeps. `hypridle.service` runs it. |
| `hyprlock.conf` | The lock screen: blurred wallpaper, clock, and password field. |
| `hyprpaper.conf` | The wallpaper. |
| `scripts/altswitch.lua` | Alt+Tab. Keeps windows in most-recently-used order and drives Quickshell's switcher. `hyprland.lua` loads it. |
| `scripts/screenshot.sh` | Region screenshot: select with slurp, capture with grim, annotate in swappy, then copy and notify. Saves to `~/Screenshots/`. |
| `scripts/vibrance.sh` | Turns the vibrance shader on or off with hyprshade. |
| `shaders/vibrance.glsl` | The vibrance shader. |
| [KEYBINDS.md](KEYBINDS.md) | Every shortcut. It stays in the repo. |

hyprlock and hyprpaper both read `~/Pictures/macos.*`, which the installer copies from `desktop/appearance/wallpapers/`.

## What the settings app changes

The settings app ([desktop/settings](../settings/README.md)) never edits `hyprland.lua`. In `~/.config/hypr/` it writes:

- `generated.lua`: its Hyprland overrides (gaps, borders, blur, input, monitor modes, cursor), plus the night light and vibrance it restores at login. `hyprland.lua` loads it after the Input section, so these values win over the defaults here. The file is absent until the app first saves. If it raises an error, Hyprland shows a notification and still loads the rest of `hyprland.lua`. Delete it and run `hyprctl reload` to return to the repo defaults.
- `hyprpaper.conf` and `hyprlock.conf`: the wallpaper and lock screen background paths.
- `hypridle.conf`: the idle timers from its Power page.

Rerunning the installer restores the repo's `hyprpaper.conf`, `hyprlock.conf`, and `hypridle.conf`, and backs up the app's. It leaves `generated.lua` alone.

## hyprland.lua, section by section

- **Monitors:** one monitor, the VG259QM on DP-3, at 270 Hz from a modeline because its EDID hides that mode. VRR is off: the panel's brightness shifts with the refresh rate, so VRR made it flicker. Setting `sideMonitor` puts workspaces 11–20 on a second screen.
- **My programs:** the terminal (Alacritty), the screenshot script, the command that opens Quickshell panels, the helper that opens the default browser, file manager, or editor, and the settings app (by full path, `~/.local/bin/hyprland-settings`).
- **Autostart:** Hyprland starts xembedsniproxy (legacy tray icons), wl-gammarelay-rs (night light), the polkit agent, `hyprpm reload` (plugins), and the Tailscale tray, each through `uwsm app`. hyprpaper, hypridle, Quickshell, and Blueman start with the session instead.
- **Look and feel:** 5 px inner and 20 px outer gaps, 2 px gradient borders, the dwindle layout, and no shadows or animations. Blur uses the `frost` variant, so translucent windows and Quickshell look like frosted glass. Tearing is allowed for the cs2 rule.
- **Misc:** direct scanout is on for games only, because it blacked out fullscreen windows under wl-gammarelay-rs. The cursor is drawn in software, and XWayland apps are not scaled.
- **Plugins:** csgo-vulkan-fix, loaded through hyprpm, runs CS2 at 1280×960 and fixes its mouse input.
- **Input:** US layout, flat mouse acceleration, focus follows the mouse, and natural scrolling on touchpads.
- **Settings app overrides:** loads `generated.lua`; see above.
- **Keybindings:** Super is the main modifier. Every bind has a `Section: action` description in one of six sections: Apps, Panels, Windows, Workspaces, Display, and Session. The settings app's Keybinds page reads the descriptions, and [KEYBINDS.md](KEYBINDS.md) mirrors them.
- **Windows and workspaces:**
  - Workspaces 1–10 live on the main monitor; workspace 1 always exists.
  - `fix-xwayland-drags`: untitled XWayland popups never take focus, so drags work.
  - `xembedsniproxy-container`: the invisible window behind each legacy tray icon never takes focus by itself.
  - `cs2`: CS2 runs fullscreen, unblurred, and may tear.
  - `hyprland-settings`: the settings app opens floating and centered at 1000×700.
  - `maxshell-glass`: a layer rule that blurs every Quickshell surface (`maxshell-*` namespaces) and its popups, skipping fully transparent areas.
