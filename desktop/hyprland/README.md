# Hyprland

Hyprland is the compositor. Everything in this folder except the Markdown files installs to `~/.config/hypr/`.

| File | What it does |
| --- | --- |
| `hyprland.lua` | The main config, in Hyprland's Lua format. |
| `hyprlock.conf` | The lock screen: blurred wallpaper, clock, and password field. |
| `hyprpaper.conf` | The wallpaper. |
| `scripts/altswitch.lua` | Alt+Tab. Keeps windows in most-recently-used order and drives Quickshell's switcher. `hyprland.lua` loads it. |
| `scripts/screenshot.sh` | Region screenshot: select with slurp, capture with grim, annotate in swappy, then copy and notify. Saves to `~/Screenshots/`. |
| `scripts/vibrance.sh` | Turns the vibrance shader on or off with hyprshade. |
| `shaders/vibrance.glsl` | The vibrance shader. |
| [KEYBINDS.md](KEYBINDS.md) | Every shortcut. It stays in the repo. |

hyprlock and hyprpaper both read `~/Pictures/macos.*`, which the installer copies from `desktop/appearance/wallpapers/`.

## hyprland.lua, section by section

- **Monitors:** one monitor, the VG259QM on DP-3, at 270 Hz from a modeline because its EDID hides that mode. VRR is off: the panel's brightness shifts with the refresh rate, so VRR made it flicker. Setting `sideMonitor` puts workspaces 11–20 on a second screen.
- **My programs:** the terminal (Alacritty), the screenshot script, the command that opens Quickshell panels, and the helper that opens the default browser, file manager, or editor.
- **Autostart:** Hyprland starts xembedsniproxy (legacy tray icons), wl-gammarelay-rs (night light), the polkit agent, `hyprpm reload` (plugins), and the Tailscale tray, each through `uwsm app`. hyprpaper, Quickshell, and Blueman start with the session instead.
- **Look and feel:** 5 px inner and 20 px outer gaps, 2 px gradient borders, the dwindle layout, and no shadows, blur, or animations. Tearing is allowed for the cs2 rule.
- **Misc:** direct scanout is on for games only, because it blacked out fullscreen windows under wl-gammarelay-rs. The cursor is drawn in software, and XWayland apps are not scaled.
- **Plugins:** csgo-vulkan-fix, loaded through hyprpm, runs CS2 at 1280×960 and fixes its mouse input.
- **Input:** US layout, flat mouse acceleration, focus follows the mouse, and natural scrolling on touchpads.
- **Keybindings:** Super is the main modifier. Every bind has a `Section: action` description in one of six sections: Apps, Panels, Windows, Workspaces, Display, and Session. Quickshell's Keybinds tab reads the descriptions, and [KEYBINDS.md](KEYBINDS.md) mirrors them.
- **Windows and workspaces:**
  - Workspaces 1–10 live on the main monitor; workspace 1 always exists.
  - `fix-xwayland-drags`: untitled XWayland popups never take focus, so drags work.
  - `xembedsniproxy-container`: the invisible window behind each legacy tray icon never takes focus by itself.
  - `cs2`: CS2 runs fullscreen and may tear.
