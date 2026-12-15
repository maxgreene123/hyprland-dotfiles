# Quickshell

The bar, launcher, panels, and notifications for this desktop.

## Panels

| Open with | Panel |
| --- | --- |
| `[MENU]`, Super + R | App launcher. |
| `[SET]`, Super + N | Quick controls and notifications, plus Wi-Fi and Bluetooth. |
| `[SET]` → Other, Super + Alt + S | Default apps, file types, and keybinds. |
| Clock, Super + Shift + L | Dashboard: calendar, Nextcloud events, TODO list, OneDrive, system stats, and media. |
| OneDrive cloud | OneDrive: status, pause, folder, config, resync, sign-in, and recent files. |
| Nextcloud logo | Nextcloud: status, pause, folder, the client's own window and settings, website, and recently changed files. |
| Alt + Tab | Window switcher. |
| Cisco tray icon, right click | Cisco Secure Client: VPN status, its window, connect, disconnect, and quit. Replaces Cisco's own tray menu, whose items do nothing. |

## Setup

- Nextcloud events need an app password: `secret-tool store --label="Quickshell Nextcloud calendar" service quickshell-nextcloud-calendar`.
- The TODO list edits `TODO.md` in the open Obsidian vault. Override with `OBSIDIAN_VAULT_ROOT` or `OBSIDIAN_TODO_FILE`.
- OneDrive needs `onedrive.service`; see the [main README](../../README.md).
- The Cisco and XEmbed tray scripts need `python-xlib`, installed explicitly or as a dependency.
- QML language server: create an empty `~/.config/quickshell/.qmlls.ini`. Quickshell fills in the import paths on its next load.

## Layout

- `shell.qml`: entry point and IPC: `quickshell ipc call shell <launcher|controls|notifications|connections|settings|onedrive|nextcloud|dashboard|close|status|dnd>`.
- `config/Theme.qml`: colors, font, and bar height.
- `components/`: shared controls.
- `modules/`: bar, launcher, panels, and window switcher.
- `services/`: shared state and system integrations.
- `scripts/`: Python helpers for default apps, Wi-Fi, metrics, TODOs, the calendar, and Nextcloud status.
- `integration/`: the user service and notification D-Bus activation.

## Debugging

Preview without taking the bar or notifications: `MAXSHELL_PREVIEW=1 quickshell -p .`
Logs: `journalctl --user -u quickshell -b`.
