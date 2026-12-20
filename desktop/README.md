# Desktop

The graphical session. Hyprland is the compositor: it draws and manages the windows. Quickshell is the shell around them: the bar, launcher, panels, notifications, and tray. The settings app (`hyprland-settings`) is a normal window for everything you can change.

## How a session starts

1. ly logs me in and starts the **Hyprland (UWSM)** session.
2. UWSM loads [uwsm/env](uwsm/env), which adds Flatpak apps and `~/.local/bin` to the session, and runs Hyprland as a systemd unit.
3. Hyprland reads `~/.config/hypr/hyprland.lua` and starts its helpers with `uwsm app`: the XEmbed tray bridge, wl-gammarelay-rs, the polkit agent, the hyprpm plugins, and the Tailscale tray.
4. `graphical-session.target` starts the user services: Quickshell, hyprpaper, hypridle, and cloud-sidebar. Blueman starts through XDG autostart.

## What each folder does

| Folder | Installs to | Role |
| --- | --- | --- |
| [hyprland/](hyprland/README.md) | `~/.config/hypr/` | The compositor: monitors, input, keybinds, window rules, lock screen, idle, and wallpaper. |
| [quickshell/](quickshell/README.md) | `~/.config/quickshell/` | The shell: bar, launcher, Control Center, notifications, dashboard, tray, and the Alt+Tab switcher. |
| [settings/](settings/README.md) | `~/.local/bin/hyprland-settings`, `~/.local/share/applications/` | The settings app, in Rust with GTK 4 and libadwaita: Wi-Fi, Bluetooth, wallpaper, appearance, display, sound, input, power, notifications, default apps, keybinds, and more. The installer builds it with cargo. |
| `uwsm/` | `~/.config/uwsm/` | The session environment. |
| `xdg-desktop-portal/` | `~/.config/xdg-desktop-portal/` | Portals: Hyprland's first, then GTK's. GTK's portal also serves desktop settings. |
| `appearance/` | `~/.config/gtk-3.0/`, `~/.config/gtk-4.0/`, `~/.gtkrc-2.0`, `~/.local/share/icons/`, `~/Pictures/` | Adwaita dark with Papirus icons and the Adwaita cursor for GTK 2, 3, and 4, plus the wallpapers. |
| `applications/` | `~/.local/share/applications/` | Launcher entries that replace packaged ones. Cisco Secure Client runs under XWayland so its tray icon works. Nextcloud's entry drops the keys uwsm rejects; cloud-sidebar provides its sidebar entry instead. |
| `cloud-sidebar/` | `~/.local/bin/`, `~/.config/systemd/user/`, `~/.local/share/` | A user service that shows OneDrive and Nextcloud in the Nautilus sidebar through the CloudProviders D-Bus API. |

## How Hyprland and Quickshell work together

- **Workspaces and windows:** Quickshell follows Hyprland over its IPC socket. The bar's workspace buttons and the focused app name come from there.
- **Panels:** Hyprland keybinds open Quickshell panels with `quickshell ipc call shell <panel>`. Super + Alt + S and the Control Center's Settings tile start the settings app instead.
- **Alt+Tab:** [hyprland/scripts/altswitch.lua](hyprland/scripts/altswitch.lua) tracks windows inside Hyprland and drives Quickshell's switcher over IPC.
- **Keybinds page:** the settings app lists every bind from `hyprctl binds -j`, using each bind's description.
- **Settings:** the settings app saves everything in `~/.config/maxshell/settings.json`. Quickshell reads the glass opacity, clock format, and notification options from it and follows changes live. For Hyprland, the app writes `~/.config/hypr/generated.lua`, which `hyprland.lua` loads, and applies the same values live with `hyprctl eval`. It also rewrites `hyprpaper.conf`, `hyprlock.conf`, and `hypridle.conf` in `~/.config/hypr/`. Rerunning the installer restores the repo's versions of those three files (and backs up the app's); it never touches `generated.lua` or `settings.json`.
- **Notifications:** Quickshell owns `org.freedesktop.Notifications`. D-Bus can start it on demand, but only once the graphical session is up.
- **Tray:** apps that speak StatusNotifierItem show up directly. Legacy XEmbed icons, such as Cisco Secure Client's, go through xembedsniproxy, which Hyprland starts. Their right-click menus go through `quickshell/scripts/sni_menu.py`, and Cisco gets a menu of Quickshell's own.
