# Quickshell

The bar, launcher, panels, and notifications for this desktop.
Adapted from [tripathiji1312/quickshell](https://github.com/tripathiji1312/quickshell); its MIT notice is in `LICENSE`.

## Panels

| Open with | Panel |
| --- | --- |
| `[MENU]`, Super + R | App launcher. |
| `[SET]`, Super + N | Quick controls and notifications, plus Wi-Fi and Bluetooth. |
| `[SET]` → Other, Super + Alt + S | Default apps, file types, and keybinds. |
| Clock, Super + Shift + L | Dashboard: calendar, Nextcloud events, TODO list, OneDrive, system stats, and media. |
| OneDrive cloud | OneDrive: status, pause, folder, config, resync, sign-in, and recent files. |
| Alt + Tab | Window switcher. |

All shortcuts: [KEYBINDS.md](../KEYBINDS.md).

The OneDrive cloud shows a check when synced, a wheel while syncing, an X on failure, and pause when stopped.

## Setup

- Nextcloud events need an app password: `secret-tool store --label="Quickshell Nextcloud calendar" service quickshell-nextcloud-calendar`.
- The TODO list edits `TODO.md` in the open Obsidian vault. Override with `OBSIDIAN_VAULT_ROOT` or `OBSIDIAN_TODO_FILE`.
- OneDrive needs `onedrive.service`; see the main README.
- Dashboard → iMessage needs [BlueFerry](https://github.com/erikwb/blueferry).

## Layout

- `shell.qml`: entry point and IPC: `quickshell ipc call shell <launcher|controls|notifications|connections|settings|onedrive|dashboard|close|status|dnd>`.
- `config/Theme.qml`: colors, font, and bar height.
- `components/`: shared controls.
- `modules/`: bar, launcher, panels, and window switcher.
- `services/`: shared state and system integrations.
- `scripts/`: Python helpers for default apps, Wi-Fi, metrics, TODOs, and the calendar.
- `integration/`: the user service and notification D-Bus activation.

QML is formatted with `qmlformat`; `.qmlformat.ini` holds the style.

## Credits

The window switcher is adapted from [omarchy-altswitch](https://github.com/Pablo-Merino/omarchy-altswitch) (`modules/switcher/LICENSE`). The TODO list is inspired by [obsidian-daily-qs](https://github.com/LucaNerlich/obsidian-daily-qs). OneDrive log parsing follows [omarchy-onedrive](https://github.com/baskb/omarchy-onedrive).

## Checks

From this directory:

```sh
python3 tests/test_bridge.py
python3 tests/test_session.py
python3 tests/test_todos.py
python3 tests/test_calendar.py
lua tests/test_altswitch.lua
QT_QPA_PLATFORMTHEME= QT_QPA_PLATFORM=offscreen dbus-run-session \
  --config-file=tests/session-bus.conf -- python3 tests/test_notifications.py
```

Preview without taking the bar or notifications: `MAXSHELL_PREVIEW=1 quickshell -p .`
Logs: `journalctl --user -u quickshell -b`.
