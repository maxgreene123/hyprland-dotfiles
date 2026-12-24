# Quickshell

Bar, launcher, panels, notifications.

## Bar

JetBrainsMono Nerd Font, bold, 13 px: same as Control Center tile titles.

- Left: `[MENU]`, workspaces 1–10, layout mark (`[]=` tiled, `><>` floating, `[M]` fullscreen). A side monitor on workspace 11–20 lists 11–20 instead. The monitor holding workspace 1 (main in `hyprland.lua`; the only one on a single-monitor setup) always lists 1–10.
- Middle: focused app name.
- Right: now playing (the player that plays, Spotify first, else the one that played last; one that quits within half a second never shows; click play/pause, scroll skips track), `[VOL]` (scroll: 5% per notch; "—" without an output), clock, Control Center button, OneDrive and Nextcloud sync status, tray.

CPU, GPU and temperatures live on the dashboard. Tray hides Blueman, NetworkManager and Nextcloud items; Nextcloud has its own button. Volume changes show an overlay for 1.8 s, except those made while the Control Center is open. Switching outputs shows none. Notification popups: top right of the screen focused when each arrived; of the focused screen once that one is unplugged. None beside an open Control Center, which lists them.

## Panels

| Open with | Panel |
| --- | --- |
| `[MENU]`, Super + R | App launcher. Best match first (name, then description and keywords, then the words of the search apart), then most used, then by name. |
| Control Center button, `[VOL]`, Super + N | Control Center (below). |
| Clock, Super + Shift + L | Dashboard (below). |
| OneDrive button, dashboard tile chevron | OneDrive (below). |
| Nextcloud button, dashboard tile chevron | Nextcloud (below). |
| Alt + Tab | Window switcher. |
| Tray icon, right click | The app's own menu (below). |

Super + Alt + S and the Control Center's Settings tile start the [settings app](../settings/README.md) (Wi-Fi, Bluetooth, default apps, keybinds, more). Dashboard's "Default apps" tile opens it at that page.

## Control Center

`modules/panels/ControlCenter.qml`. macOS-style rounded glass tiles, dropping from the right of the bar. Tiles size to content; notification list takes the remaining screen height. Both scroll when out of room. Escape or a click outside closes it.

| Tile | Does | Backend |
| --- | --- | --- |
| Wi-Fi | Click toggles the Wi-Fi device; shows connected network. Chevron opens `hyprland-settings` at Wi-Fi. | iwd on the system bus via `desktop-bridge`: reads state, sets device power; no agent, never starts iwd. |
| Bluetooth | Click toggles the adapter; shows connected device and battery. Chevron opens `hyprland-settings` at Bluetooth. | Quickshell Bluetooth module (BlueZ), through `services/BluetoothPower.qml`. |
| Do Not Disturb | Live do not disturb; see below. | `Notifs.dnd` |
| Keep awake | Holds an idle inhibitor while on. | `ShellState.inhibited` |
| Night light | 2500 K or 6500 K, like Super + Shift + N / M. | wl-gammarelay-rs over `busctl --user` |
| Vibrance | On or off, like Super + Shift + J / K. | `~/.config/hypr/scripts/vibrance.sh`; state from `hyprctl getoption decoration:screen_shader` (as `hyprshade current`) |
| Display | Brightness 20–100 %; colour temperature 6500–2500 K, right is warmer. No backlight control on this desktop. | wl-gammarelay-rs; `wl-gammarelay-rs watch` while open |
| Sound | Volume (scroll: 5% per notch), mute, output devices behind the chevron. | PipeWire (`services/Audio.qml`) |
| Now Playing | Art, title, artist, previous, play/pause, next. | MPRIS (`services/Players.qml`) |
| Screenshot, Lock, Settings | Region screenshot, hyprlock, `hyprland-settings`. | |
| Power | Suspend, log out, reboot, power off; each asks once more. Super + Shift + E opens it at "Log out now?", the focus on Cancel. | `systemctl`, `uwsm stop` |

Wi-Fi, Bluetooth, Vibrance: while a switch runs the tile reads "Turning on…" or "Turning off…" and ignores clicks, also after the Control Center closes and reopens. iwd and BlueZ refuse a second request meanwhile; two `vibrance.sh` runs would race. Wi-Fi reads "Failed" after iwd refused a switch, Bluetooth "Blocked" while rfkill blocks the adapter.

Rounded corners and tile tints (`Theme.tile*`, `Theme.accent`): every surface but the bar, which keeps its bracketed text. Windows stay clear around rounded frames, so Hyprland's blur follows the corners. Icons are JetBrainsMono Nerd Font glyphs, so they follow text colour.

Same look elsewhere:

- Launcher: centred glass frame, search pill, accent fill on the selected app. Each app has its own icon, also one installed while the shell runs; the theme's generic icon for an app without one.
- Notification popups: glass cards, round dismiss button, pill action buttons. Bell glyph when the app sends no icon; orange edge and bell when critical. A short screen shows whole cards only.
- Volume overlay: glass pill, speaker glyph, level bar (accent; grey while muted), percentage or "Muted". After the mic mute key: microphone glyph, "Microphone muted" or "Microphone on".
- Alt + Tab switcher: glass card, accent fill on the selected window. A short screen shows whole rows only.
- Tray menus: see [Tray menus](#tray-menus). XEmbed apps draw their own (`sni_menu.py`), not restyled.

## Dashboard

`modules/panels/Dashboard.qml`. Control Center glass tiles in three columns, centred under the bar. Frame sizes to content, scrolls on short screens. Escape or a click outside closes it.

| Column | Tiles |
| --- | --- |
| Left | Clock and date. Month calendar: chevrons change month, dots mark Nextcloud events. Upcoming: next five events. |
| Middle | Obsidian TODO (`TODO.md`, re-read when it changes): click a task to tick it, undo last change, open in Obsidian, add a task. Shows about five tasks, grows when the column has room, scrolls past that. Then OneDrive, then Nextcloud: status and up to five recent files each; chevron opens the panel. |
| Right | Meters: CPU, GPU load and power, memory, VRAM, CPU and GPU temperature. Orange from 90 % or 80 °C; GPU meters hide on a machine without a GPU reading. Read only while the dashboard is open, every 5 s; "—" for the first 0.3 s of each open. Then a large Now Playing card: art grows with free space up to 200 px; title, artist, album, controls. Then 2×2 shortcut tiles: launcher, Control Center, notifications, default apps. |

## OneDrive and Nextcloud

`modules/panels/OneDrivePage.qml`, `NextcloudPage.qml`. Same glass tiles, dropping from the right of the bar like the Control Center. Size to content, scroll when out of room. Escape or a click outside closes them.

| Tile | OneDrive | Nextcloud |
| --- | --- | --- |
| Header | Status, sync icon, Pause / Resume (stops or starts `onedrive.service`). Last sync, folder. | Status, sync icon, Pause / Resume, or Start when the client is not running: then "Starting…" until it has its folder, 20 s at most. Connection, folder. |
| Actions | Folder, Config (`~/.config/onedrive/config`), Resync, Sign in: last two in a terminal; Resync asks there first. The service starts again when they end or the terminal closes. | Folder, Nextcloud (client window), Settings, Website. All but Folder are off until the client is ready. |
| Files | Last 8 transfers from the journal. | Client's recent-files menu since it started; read only while this panel or the dashboard is open. |

A sync problem shows in full under the header. File rows: icon (upload, download, deleted, error), name, folder in grey, time. A click opens the folder (the sync root for a deleted file). Long names cut at the end; the folder gives way first. Dashboard tiles use the same rows, five at most.

The Nextcloud client cuts each recent-file path to 19 characters plus "…" and gives deleted files no path, so a deleted file shows only that cut name (`UGA Cl…` in `Onedrive-UGA`). Identical neighbouring rows merge into one with a count (`×9`).

## Tray menus

`modules/bar/TrayMenu.qml`, one per bar for all icons. Draws the menu an app exports over D-Bus (DBusMenu) in a glass frame 8 px under the bar, right edge at the tray icon's centre. Escape or a click outside closes it. A left click opens it too when the app says it has only a menu (Tailscale). Apps without a DBusMenu go through `sni_menu.py`.

- Header: tray icon, tooltip title (else title, else id); tooltip text or title below when it differs. Markup is stripped.
- Rows: icon or check mark, label, chevron for a submenu. A label's further lines go below it in grey. Long labels cut at 400 px of menu width; a menu taller than the screen scrolls.
- A submenu replaces the list; the row on top leads back. A click on an entry runs it and closes the menu.
- Keys: Up, Down and Tab move, Enter picks, Left goes back, Escape goes back or closes.

The app is asked for its menu at each open, so one that fills it only then works; past 200 ms without an answer the header shows, over "Waiting for the app's menu…". Two Quickshell 0.3.2 limits: a submenu gets the `opened` event but no `AboutToShow`, so one that fills only on that call stays empty; menu icons sent as JPEG (Tailscale's account picture) do not load, and each try logs two warnings.

## Settings from the settings app

`services/Settings.qml` reads `$XDG_CONFIG_HOME/hyprland-settings/settings.json`, else `~/.config/hyprland-settings/settings.json`, and follows changes live. Missing file, key or value: app default.

| Key | Used for |
| --- | --- |
| `appearance.glass.shell_opacity` | Glass fill alpha (`Theme.glassOpacity`). `appearance.glass.enabled: false` makes fills opaque. |
| `appearance.accent_color` | `Theme.accent` (`#rrggbb`, default `#7cafc2`): fills (on toggles, active buttons, today's date, selection). `Theme.accentText` (text, icons on it): `Theme.solid` or `Theme.text`, whichever has more WCAG 2 contrast; at least 4:1. `Theme.accentOnGlass`: strokes on the glass (focus edges, ticks, meters, active tile icon, output check, uncoloured event bar); the accent, or for a dark one the accent with HSL lightness raised just to 3:1 against `Theme.solid`. No hover or pressed accent shades. |
| `clock.format` | `12h` or `24h`: bar clock, dashboard clock, event, Nextcloud file and notification times. |
| `notifications.popup_timeout_ms` | Popup lifetime (5000). None goes while the pointer is on one; it counts from the start once the pointer has left. Critical popups stay until dismissed. |
| `notifications.max_popups` | Popups at once per screen (5). |
| `notifications.dnd` | Saved do not disturb. |
| `notifications.quiet_fullscreen` | Only critical popups while the focused monitor shows a fullscreen window (`false`); a maximised one does not count. The others stay unread in the list and do not pop up later. For games: any overlay ends tearing and direct scanout. |

Quickshell never writes the file. Do not disturb has a saved value and a live one (`Notifs.dnd`):

- At start, live equals saved.
- When saved changes (app's Notifications page), live follows. Saving other settings leaves it alone.
- The Do Not Disturb tile and `quickshell ipc call shell dnd <true|false>` change only live, until saved next changes or Quickshell restarts. `quickshell ipc call shell status` reports live.

## Setup

- Nextcloud events need an app password: `secret-tool store --label="Quickshell Nextcloud calendar" service quickshell-nextcloud-calendar`. Server and user come from `~/.config/Nextcloud/nextcloud.cfg`. Locked keyring: the lookup prompts to unlock; unanswered for 60 s, or dismissed, the Upcoming tile says the keyring is locked. Next dashboard open asks again. After a failed look the tile says so above the events it still has.
- TODO list edits `TODO.md` in the open Obsidian vault. Override with `OBSIDIAN_VAULT_ROOT` or `OBSIDIAN_TODO_FILE`.
- OneDrive needs `onedrive.service`; see the [main README](../../README.md).
- The XEmbed tray script needs `python-xlib` (in `install/packages.txt`).
- QML language server: the installer creates an empty `~/.config/quickshell/.qmlls.ini`; Quickshell fills in import paths on next load.

## Layout

- `shell.qml`: entry point and IPC: `quickshell ipc call shell <launcher|controls|notifications|onedrive|nextcloud|dashboard|logout|close|status|dnd>`. `logout` opens the Control Center at "Log out now?". Volume and media keys: `<volumeUp|volumeDown|mute|micMute|playPause|next|previous>`, bound in `hyprland.lua`. `notifications` opens the Control Center, which marks all read. `settings` starts the settings app, `connections` starts it at Wi-Fi; both kept for older binds and scripts. A second target, `altswitch` (`show`, `select`, `hide`), is for `altswitch.lua`.
- `config/Theme.qml`: colours, glass opacity, tile colours and radii, font, bar height. Every layer uses a `shell-*` namespace, blurred by Hyprland's `shell-glass` rule.
- `components/`: shared controls. Rounded glass ones: `GlassTile`, `ToggleTile`, `ActionTile`, `MeterTile`, `TileHeader`, `GlassButton`, `GlassSlider`, `GlassField`, `Glyph`, `NotificationCard`. Others: `Label`, `SyncIcon`, `RowBackground` (hover fill and focus edge of list rows).
- `modules/`: bar (its buttons are `BarButton` in `Bar.qml`), launcher, panels (`PanelHost` frames them; `ScrollPanel`: body that scrolls once the frame hits the screen; `OneDriveFiles`, `NextcloudFiles`: file lists of panels and dashboard tiles, rows in `SyncFileRow`), window switcher.
- `services/`: shared state and system integrations. `AppIcons.qml`: app icons by name, for the launcher, window switcher, notifications, tray and panels. Qt reads the list of icons in a theme's folder once and keeps every name it did not find, so a running shell misses the icons of an app installed since; for a name Qt does not know, `desktop-bridge` finds the file. Asked again when an app comes, changes or goes and when the launcher opens. An icon Qt has shown stays as it was until the shell restarts, also when an update brings a new picture. `Display.qml`: night light, brightness, vibrance. `BluetoothPower.qml`: adapter power and its pending state. `AppUsage.qml`: app starts for the launcher's order, halved every 30 days, in `~/.local/state/dotfiles/launcher.json`. `Respawn.qml`: restarts a helper that crashed or could not start after 2–3 s, doubling to 1 min while it keeps dying within 30 s; only while `active` (`wl-gammarelay-rs watch`: Control Center open). `Deadline.qml`: kills a helper that hangs, so the next run can start: calendar after 3 min, TODO and `vibrance.sh` after 15 s. `WatchedFile.qml`: a file read again on each change.
- `scripts/`: Python helpers, started by `Quickshell.shellPath("scripts/…")`: calendar, XEmbed tray menus.
- Rust helpers from [desktop/helpers/](../helpers/README.md), in `~/.local/bin`; `ShellState.helper(name)` gives the full path. `desktop-bridge`: metrics (CPU temperature from the CPU driver's hwmon, found by name: `k10temp`, `zenpower`, `coretemp`, `k8temp`, `cpu_thermal`), sampled only while the dashboard is open (`DesktopBridge.watching`); Wi-Fi state and power, icon files by name (`AppIcons.qml`), default-app launching. `nextcloud-status`: sync state. `obsidian-todos`: TODO edits.
- `integration/`: user service and notification D-Bus activation. The service's `MALLOC_CONF` keeps the allocator to two arenas: with one per thread the shell held about twice the memory. `ShellState.start` takes it out of the environment of what the shell starts.

## Debugging

A running shell cannot reload a file that gains an inline component (`component Name: …`): Quickshell 0.3.2 then says "Name is not a type" and keeps its old code until it is restarted, while a new start loads the file. So a new component goes in a file of its own. Now there are three: `BarButton` and `BarLabel` in `Bar.qml`, `MenuRow` in `TrayMenu.qml`.

Preview without reserving bar space or owning notifications: `SHELL_PREVIEW=1 quickshell -p .`

Logs: `journalctl --user -u quickshell -b`.
