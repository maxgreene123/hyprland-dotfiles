# Helpers

Rust programs behind Quickshell, the keybinds and Nautilus: the long-running ones, and the one that edits a file of yours. The installer builds them with the settings app (one cargo workspace, `Cargo.toml` at the repo root) and copies each binary to `~/.local/bin/`. Callers use the full path: the session `PATH` may lack that folder.

One-shot glue stays as scripts: `desktop/quickshell/scripts/` (calendar, XEmbed tray menus) and `desktop/hyprland/scripts/` (screenshot, vibrance).

| Crate | Binary | Role | Called by |
| --- | --- | --- | --- |
| `bridge/` | `desktop-bridge` | JSON lines for the shell. CPU, memory, GPU and CPU temperature (hwmon found by name: `k10temp`, `zenpower`, `coretemp`, `k8temp`, `cpu_thermal`), only while `stats.watch` is on: first after 0.3 s, the time CPU use is measured over, then every 5 s. Off at the start, and then no timer runs for them. iwd Wi-Fi state; of iwd it changes only the power, on request, and it never starts it. Requests on stdin: `{"id": 1, "op": "stats.watch", "enabled": true}`, and `wifi.power` likewise; each gets a reply with its `id`. `{"id": 2, "op": "icons.find", "names": ["obsidian"]}` gives the `file:` URL of each icon it finds, by name, with the time of the last change after a `#`: from the icon theme in use, those it inherits, hicolor, then the folders without a theme such as `/usr/share/pixmaps`; an SVG first, then the size nearest to 52 px. It reads the folders at each request and keeps nothing. `--launch-role <browser\|email\|files\|pdf\|editor>` starts the default app. | `desktop/quickshell/services/DesktopBridge.qml`, `AppIcons.qml` beside it, `hyprland.lua` binds |
| | `nextcloud-status` | The Nextcloud client's sync state as JSON lines, from its CloudProviders D-Bus export. Recent files, the newest 50 rows, only between `watch on` and `watch off` on stdin. | `desktop/quickshell/services/Nextcloud.qml` |
| `todos/` | `obsidian-todos` | `status`, `add`, `toggle`, `undo`, `open` on the checkboxes of a `TODO.md`; atomic writes, one undo step in `~/.local/state/dotfiles/todos/`. | `desktop/quickshell/services/ObsidianTodos.qml` |
| `cloud-sidebar/` | `cloud-sidebar` | User service: OneDrive and a renamed Nextcloud entry in the Nautilus sidebar, through libcloudproviders. Unit and desktop entries: [../cloud-sidebar/](../cloud-sidebar/). | `cloud-sidebar.service` |

Each stdout protocol is one JSON value per line. A helper that reads stdin exits when it closes, so it ends with the shell.

## Build and test

From the repo root:

```sh
cargo build --release --workspace   # target/release/<binary>; thin LTO, symbols stripped
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

The helpers need GLib, and `libcloudproviders` (headers and `.pc` file) for `cloud-sidebar`. `--workspace` builds the settings app too: GTK 4.18 and libadwaita 1.7. Helpers alone: `-p shell-bridge -p obsidian-todos -p cloud-sidebar` in place of `--workspace`. Their tests run them against fake services on a `dbus-daemon` of their own, never the desktop's.
