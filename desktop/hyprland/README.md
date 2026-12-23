# Hyprland

Compositor config. Everything here except Markdown installs to `~/.config/hypr/`.

| File | Role |
| --- | --- |
| `hyprland.lua` | Main config, Hyprland Lua format. |
| `hypridle.conf` | Idle: no timers; locks before sleep. Run by `hypridle.service`. |
| `hyprlock.conf` | Lock screen on every monitor: blurred wallpaper, clock, password field. |
| `hyprpaper.conf` | Wallpaper. |
| `scripts/altswitch.lua` | Alt+Tab: windows in most-recently-used order; drives Quickshell's switcher. Loaded by `hyprland.lua`. |
| `scripts/screenshot.sh` | Region screenshot: slurp selects, grim captures, swappy annotates, then copy and notify. Saves to `~/Screenshots/`, also when swappy closes without saving. A notification says when a step failed. |
| `scripts/vibrance.sh` | `on` / `off` for the vibrance shader, via hyprshade. A notification says when it failed. |
| `shaders/vibrance.glsl` | Vibrance shader. |
| [KEYBINDS.md](KEYBINDS.md) | Every shortcut. Stays in the repo. |

hyprlock reads `~/Pictures/macos.jpg`, hyprpaper `~/Pictures/macos.png`; the installer copies both from `desktop/appearance/wallpapers/`.

## What the settings app writes

The [settings app](../settings/README.md) never edits `hyprland.lua`. In `~/.config/hypr/` it writes:

- `generated.lua`: overrides for gaps, borders, rounding, shadows, blur, animations, input, trackpad workspace swipes, monitor modes; plus cursor, night light and vibrance set at login. Loaded after the Input section, so its values win. Absent until the app first saves. An error in it shows a notification; the rest of `hyprland.lua` still loads. Delete it and run `hyprctl reload` for repo defaults.
- `hyprpaper.conf`, `hyprlock.conf`: wallpaper path and fit, lock screen path.
- `hypridle.conf`: idle timers from the Power page.

An installer rerun leaves all four alone. For the repo's version of a `.conf`, move yours aside first.

## hyprland.lua, section by section

- **Monitors:** one, the VG259QM on `DP-3`, at 270 Hz from a modeline: its EDID hides that mode. The rule names the monitor by description (`desc:…`), so a mode picked in the settings app, which writes a rule for `DP-3`, replaces the modeline instead of building on it. VRR off: panel brightness shifts with refresh rate, so VRR flickered. Set `sideMonitor` to put workspaces 11–20 on a second screen.
- **My programs:** terminal (Alacritty), screenshot and vibrance scripts, the Quickshell IPC command (panels, log out, volume and media keys), `desktop-bridge --launch-role` ([desktop/helpers/](../helpers/README.md)) for the default browser, file manager or editor, and the settings app; both by full path in `~/.local/bin`.
- **Autostart:** xembedsniproxy (legacy tray icons), wl-gammarelay-rs (night light), polkit agent and Tailscale tray, each via `uwsm app`; plus `hyprpm reload` (plugins). hyprpaper, hypridle, Quickshell and Blueman start with the session instead.
- **Look and feel:** gaps 5 px inner, 20 px outer; 2 px gradient borders; rounding 1; dwindle layout; no shadows or animations. Blur variant `frost` makes translucent windows and Quickshell look like frosted glass. Tearing allowed for the `cs2` rule.
- **Misc:** direct scanout for games only; full scanout blacked out fullscreen windows under wl-gammarelay-rs. Software cursor. XWayland apps not scaled.
- **Plugins:** csgo-vulkan-fix via hyprpm: CS2 at 1280×960, fixed mouse input. Runs guarded, like `generated.lua`: an error, such as after a plugin update, shows a notification and the keybinds still load.
- **Input:** US layout, flat mouse acceleration, focus follows mouse, natural scrolling on touchpads.
- **Settings app overrides:** loads `generated.lua` (above).
- **Keybindings:** Super is the main modifier. Every bind has a `Section: action` description, in seven sections: Apps, Panels, Windows, Workspaces, Session, Display, Media. The settings app's Keybinds page reads them; [KEYBINDS.md](KEYBINDS.md) mirrors them.
- **Windows and workspaces:**
  - Workspaces 1–10 on the main monitor. Workspace 1 always exists; with a side monitor, 11 too.
  - `fix-xwayland-drags`: untitled floating XWayland windows never take focus, so drags work.
  - `xembedsniproxy-container`: invisible window behind each legacy tray icon never takes focus by itself. Matches only the patched xembedsniproxy, which the installer builds from [install/pkgbuilds/](../../install/pkgbuilds/xembed-sni-proxy-hyprland/PKGBUILD); see Tray in [desktop/README.md](../README.md#how-hyprland-and-quickshell-work-together).
  - `cs2`: fullscreen, unblurred, may tear.
  - `shell-glass`: layer rule blurring every Quickshell surface (`shell-*` namespaces) and its popups; skips near-transparent areas (`ignore_alpha = 0.1`).
