# Desktop

Graphical session. Hyprland: compositor, draws and manages windows. Quickshell: shell around them (bar, launcher, panels, notifications, tray). `hyprland-settings`: normal window for everything you can change.

## Session start

1. ly (`ly@tty2.service`) logs in and starts **Hyprland (UWSM)**. Its PAM file unlocks gnome-keyring.
2. UWSM loads [uwsm/env](uwsm/env): Flatpak entries, `~/.local/bin` on `PATH`, `XCURSOR_THEME=Adwaita`, `XCURSOR_SIZE=24`, `QT_QPA_PLATFORMTHEME=gtk3`. Then runs Hyprland as a systemd unit.
3. Hyprland reads `~/.config/hypr/hyprland.lua`. Starts xembedsniproxy, wl-gammarelay-rs, the polkit agent and the Tailscale tray via `uwsm app`; runs `hyprpm reload`.
4. `graphical-session.target` starts user services: Quickshell, hyprpaper, hypridle, cloud-sidebar. Blueman starts from XDG autostart. Portals start on demand over D-Bus, so autostart apps may start first.

## Folders

| Folder | Installs to | Role |
| --- | --- | --- |
| [hyprland/](hyprland/README.md) | `~/.config/hypr/` | Compositor: monitors, input, keybinds, window rules, lock screen, idle, wallpaper. |
| [quickshell/](quickshell/README.md) | `~/.config/quickshell/` | Shell: bar, launcher, Control Center, dashboard, notifications, tray, Alt+Tab switcher. |
| [settings/](settings/README.md) | `~/.local/bin/hyprland-settings`, `~/.local/share/applications/` | Settings app: Rust, GTK 4, libadwaita. Installer builds it with cargo. |
| [helpers/](helpers/README.md) | `~/.local/bin/` | Rust helpers: system metrics and Wi-Fi for the shell, Nextcloud sync state, TODO edits, cloud-sidebar. Installer builds them with cargo. |
| `uwsm/` | `~/.config/uwsm/` | Session environment. |
| `xdg-desktop-portal/` | `~/.config/xdg-desktop-portal/` | Portals: Hyprland first, then GTK. GTK also serves desktop settings; gnome-keyring serves Secret. |
| `appearance/` | `~/.config/gtk-3.0/`, `~/.config/gtk-4.0/`, `~/.gtkrc-2.0`, `~/.local/share/icons/`, `~/Pictures/` | Adwaita dark, Papirus icons, Adwaita cursor for GTK 3, 4; wallpapers. `.gtkrc-2.0` only reaches Steam's bundled GTK 2, which has no Adwaita theme. |
| `applications/` | `~/.local/share/applications/` | Launcher entries replacing packaged ones. Cisco Secure Client runs under XWayland so its tray icon works. Nextcloud's entry drops keys uwsm rejects; cloud-sidebar provides its sidebar entry. |
| `cloud-sidebar/` | `~/.config/systemd/user/`, `~/.local/share/` | Unit, desktop entries and icon of the cloud-sidebar service: OneDrive and Nextcloud in the Nautilus sidebar via the CloudProviders D-Bus API. Its code: [helpers/cloud-sidebar/](helpers/README.md). |

## How Hyprland and Quickshell work together

- **Workspaces, windows:** Quickshell follows Hyprland's IPC socket for the bar's workspace buttons and focused app name.
- **Panels:** keybinds run `quickshell ipc call shell <panel>`. Super + Alt + S and the Control Center's Settings tile start the settings app instead.
- **Alt+Tab:** [hyprland/scripts/altswitch.lua](hyprland/scripts/altswitch.lua) tracks windows inside Hyprland and drives Quickshell's switcher over IPC.
- **Keybinds page:** settings app lists every bind from `hyprctl binds -j` that has a description.
- **Settings:** app saves everything to `~/.config/hyprland-settings/settings.json`. Quickshell reads glass opacity, accent colour, clock format and notification options from it, live. For Hyprland, the app writes `~/.config/hypr/generated.lua` (loaded by `hyprland.lua`) and applies the same values live with `hyprctl eval`. It also rewrites `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf` in `~/.config/hypr/`. Installer rerun restores those three, backing up the app's; never touches `generated.lua` or `settings.json`.
- **Notifications:** Quickshell owns `org.freedesktop.Notifications`. D-Bus starts it on demand, only once the graphical session is up.
- **Tray:** StatusNotifierItem apps show directly. Legacy XEmbed icons (e.g. Cisco Secure Client) go through xembedsniproxy; their right-click menus through `quickshell/scripts/sni_menu.py`. Cisco gets a Quickshell menu instead.
  - xembedsniproxy comes from `xembed-sni-proxy-hyprland`: AUR `xembed-sni-proxy-standalone-git` pinned to one commit, plus a patch. Container window behind each icon gets a transparent background and WM_CLASS `xembedsniproxy`. PKGBUILD and patches: [install/pkgbuilds/xembed-sni-proxy-hyprland/](../install/pkgbuilds/xembed-sni-proxy-hyprland/PKGBUILD). Installer builds it with makepkg.
  - Unpatched build: icons and menus still work, but a click leaves a black square, the `xembedsniproxy-container` rule matches nothing, and a menu takes clicks only while its app's own window has focus.
