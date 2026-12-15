# Desktop

The graphical session. Hyprland is the compositor: it draws and manages the windows. Quickshell is the shell around them: the bar, launcher, panels, notifications, and tray.

## How a session starts

1. ly logs me in and starts the **Hyprland (UWSM)** session.
2. UWSM loads [uwsm/env](uwsm/env), which adds Flatpak apps to the session, and runs Hyprland as a systemd unit.
3. Hyprland reads `~/.config/hypr/hyprland.lua` and starts its helpers with `uwsm app`: the XEmbed tray bridge, wl-gammarelay-rs, the polkit agent, the hyprpm plugins, and the Tailscale tray.
4. `graphical-session.target` starts the user services: Quickshell, hyprpaper, and cloud-sidebar. Blueman starts through XDG autostart.

## What each folder does

| Folder | Installs to | Role |
| --- | --- | --- |
| [hyprland/](hyprland/README.md) | `~/.config/hypr/` | The compositor: monitors, input, keybinds, window rules, lock screen, and wallpaper. |
| [quickshell/](quickshell/README.md) | `~/.config/quickshell/` | The shell: bar, launcher, panels, notifications, tray, and the Alt+Tab switcher. |
| `uwsm/` | `~/.config/uwsm/` | The session environment. |
| `xdg-desktop-portal/` | `~/.config/xdg-desktop-portal/` | Portals: Hyprland's first, then GTK's. GTK's portal also serves desktop settings. |
| `appearance/` | `~/.config/gtk-3.0/`, `~/.config/gtk-4.0/`, `~/.gtkrc-2.0`, `~/.local/share/icons/`, `~/Pictures/` | Adwaita dark with Papirus icons and the Adwaita cursor for GTK 2, 3, and 4, plus the wallpapers. |
| `applications/` | `~/.local/share/applications/` | Launcher entries that replace packaged ones. Cisco Secure Client runs under XWayland so its tray icon works. Nextcloud's entry drops the keys uwsm rejects; cloud-sidebar provides its sidebar entry instead. |
| `cloud-sidebar/` | `~/.local/bin/`, `~/.config/systemd/user/`, `~/.local/share/` | A user service that shows OneDrive and Nextcloud in the Nautilus sidebar through the CloudProviders D-Bus API. |

## How Hyprland and Quickshell work together

- **Workspaces and windows:** Quickshell follows Hyprland over its IPC socket. The bar's workspace buttons and the focused app name come from there.
- **Panels:** Hyprland keybinds open Quickshell panels with `quickshell ipc call shell <panel>`.
- **Alt+Tab:** [hyprland/scripts/altswitch.lua](hyprland/scripts/altswitch.lua) tracks windows inside Hyprland and drives Quickshell's switcher over IPC.
- **Keybinds tab:** Quickshell lists every bind from `hyprctl binds -j`, using each bind's description.
- **Notifications:** Quickshell owns `org.freedesktop.Notifications`. D-Bus can start it on demand, but only once the graphical session is up.
- **Tray:** apps that speak StatusNotifierItem show up directly. Legacy XEmbed icons, such as Cisco Secure Client's, go through xembedsniproxy, which Hyprland starts. Their right-click menus go through `quickshell/scripts/sni_menu.py`, and Cisco gets a menu of Quickshell's own.
