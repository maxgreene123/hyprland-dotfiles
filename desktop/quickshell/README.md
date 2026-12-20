# Quickshell

The bar, launcher, panels, and notifications for this desktop.

## Panels

| Open with | Panel |
| --- | --- |
| `[MENU]`, Super + R | App launcher. |
| Sliders icon, `[VOL]`, Super + N | Control Center: toggles, display and sound sliders, now playing, actions, and the notification list. See below. |
| Clock, `[MEM]`, Super + Shift + L | Dashboard: clock, calendar, Nextcloud events, TODO list, system meters, now playing, OneDrive, Nextcloud, and shortcuts. See below. |
| OneDrive cloud | OneDrive: status, pause, folder, config, resync, sign-in, and recent files. |
| Nextcloud logo | Nextcloud: status, pause, folder, the client's own window and settings, website, and recently changed files. |
| Alt + Tab | Window switcher. |
| Cisco tray icon, right click | Cisco Secure Client: VPN status, its window, connect, disconnect, and quit. Replaces Cisco's own tray menu, whose items do nothing. |

Scroll on `[VOL]` to change the volume. CPU, GPU, and temperatures are on the dashboard. The bar's text uses the font of the Control Center's tile titles: JetBrainsMono Nerd Font Bold at 13 px.

Super + Alt + S and the Control Center's Settings tile start the settings app ([desktop/settings](../settings/README.md)), which has Wi-Fi, Bluetooth, default apps, keybinds, and the rest. The dashboard's "Default apps" tile opens it at that page.

## Control Center

A macOS-style panel of rounded glass tiles that drops from the right of the bar (`modules/panels/ControlCenter.qml`). The tiles size to their content and the notification list takes the rest of the screen height; both scroll when they run out of room. Escape or a click outside closes it.

| Tile | What it does | Backend |
| --- | --- | --- |
| Wi-Fi | Click switches the Wi-Fi device on or off; shows the connected network. The chevron opens `hyprland-settings` at Wi-Fi. | iwd over the system bus, through `desktop_bridge.py`: read-only, no agent, never starts iwd. |
| Bluetooth | Click switches the adapter on or off; shows the connected device and its battery. The chevron opens `hyprland-settings` at Bluetooth. | Quickshell's Bluetooth module (BlueZ). |
| Do Not Disturb | Live do not disturb, as described below. | `Notifs.dnd` |
| Keep awake | Holds an idle inhibitor while on. | `ShellState.inhibited` |
| Night light | 2500 K or 6500 K, like Super + Shift + N / M. | wl-gammarelay-rs over `busctl --user` |
| Vibrance | On or off, like Super + Shift + J / K. | `~/.config/hypr/scripts/vibrance.sh`; state from `hyprshade current` |
| Display | Brightness (20 to 100 %) and colour temperature (6500 K to 2500 K, right is warmer). There is no backlight control on this desktop. | wl-gammarelay-rs, followed with `wl-gammarelay-rs watch` while the panel is open |
| Sound | Volume, mute, and the output device list behind the chevron. | PipeWire (`services/Audio.qml`) |
| Now playing | Art, title, artist, previous, play or pause, next. | MPRIS (`services/Players.qml`) |
| Screenshot, Lock, Settings | Region screenshot, hyprlock, `hyprland-settings`. | |
| Power | Suspend, log out, reboot, power off; each asks once more. | `systemctl`, `uwsm stop` |

Rounded corners and the tile tints (`Theme.tile*`, `Theme.accent`) belong to the Control Center and the dashboard; the launcher, OneDrive, and Nextcloud panels stay flat. Icons are JetBrainsMono Nerd Font glyphs, which follow the text colour.

## Dashboard

The Control Center's rounded glass tiles in three columns, centred under the bar (`modules/panels/Dashboard.qml`). The frame sizes to its content and scrolls when the screen is too short. Escape or a click outside closes it.

| Column | Tiles |
| --- | --- |
| Left | Clock and date; the month calendar, whose chevrons change the month and whose dots mark Nextcloud events; the next five events. |
| Middle | `TODO.md`: click a task to tick it, undo the last change, open the note in Obsidian, or add a task. A long list scrolls inside the tile. |
| Right | Meters for CPU, GPU load and power, memory, VRAM, and CPU and GPU temperature, which turn orange from 90 % or 80 °C; the GPU ones hide without a GPU reading. Then now playing (the Control Center's tile, with the album), OneDrive and Nextcloud, each with its status and recent files (the chevron opens its panel), and tiles for the launcher, the Control Center, notifications, and default apps. |

## Settings from the settings app

`services/Settings.qml` reads `~/.config/maxshell/settings.json` and follows changes live. It honours `$XDG_CONFIG_HOME`, and `$MAXSHELL_CONFIG_DIR` replaces the folder, as in the app. A missing file, key, or value means the same default as the app.

| Key | Used for |
| --- | --- |
| `appearance.glass.shell_opacity` | Alpha of the glass fills (`Theme.glassOpacity`); `appearance.glass.enabled: false` makes them opaque. |
| `clock.format` | `12h` or `24h` for the bar clock, the dashboard clock, and notification times. |
| `notifications.popup_timeout_ms` | How long a popup stays (5000). Critical ones stay until dismissed. |
| `notifications.max_popups` | Popups shown at once per screen (5). |
| `notifications.dnd` | Do not disturb, as saved by the app. |

Quickshell never writes the file. Do not disturb has a saved value and a live one (`Notifs.dnd`):

- At start, the live value is the saved one.
- When the saved value changes (the app's Notifications page), the live value follows it. Saving other settings leaves it alone.
- The Control Center's Do Not Disturb tile and `quickshell ipc call shell dnd <true|false>` change only the live value, until the saved value next changes or Quickshell restarts. `quickshell ipc call shell status` reports the live value.

## Setup

- Nextcloud events need an app password: `secret-tool store --label="Quickshell Nextcloud calendar" service quickshell-nextcloud-calendar`.
- The TODO list edits `TODO.md` in the open Obsidian vault. Override with `OBSIDIAN_VAULT_ROOT` or `OBSIDIAN_TODO_FILE`.
- OneDrive needs `onedrive.service`; see the [main README](../../README.md).
- The Cisco and XEmbed tray scripts need `python-xlib`, installed explicitly or as a dependency.
- QML language server: create an empty `~/.config/quickshell/.qmlls.ini`. Quickshell fills in the import paths on its next load.

## Layout

- `shell.qml`: entry point and IPC: `quickshell ipc call shell <launcher|controls|notifications|onedrive|nextcloud|dashboard|close|status|dnd>`. `settings` starts the settings app and `connections` starts it at Wi-Fi; both stay for older binds and scripts.
- `config/Theme.qml`: colors, glass opacity, the tile colours and radii of the Control Center and dashboard, font, and bar height. Every layer uses a `maxshell-*` namespace, which Hyprland's `maxshell-glass` rule blurs.
- `components/`: shared controls. `GlassTile`, `ToggleTile`, `ActionTile`, `MeterTile`, `TileHeader`, `GlassButton`, `GlassSlider`, `GlassField`, and `Glyph` are the rounded ones of the Control Center and dashboard.
- `modules/`: bar, launcher, panels, and window switcher.
- `services/`: shared state and system integrations; `Display.qml` is night light, brightness, and vibrance.
- `scripts/`: Python helpers for metrics, Wi-Fi state and power, and opening default apps (`desktop_bridge.py`), TODOs, the calendar, Nextcloud status, and tray menus.
- `integration/`: the user service and notification D-Bus activation.

## Debugging

Preview without taking the bar or notifications: `MAXSHELL_PREVIEW=1 quickshell -p .`
Logs: `journalctl --user -u quickshell -b`.
