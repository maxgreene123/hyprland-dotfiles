# Quickshell

- `shell.qml` starts bars, panels, notifications, and IPC.
- `config/Theme.qml` owns colors, font, and bar height.
- `services/` contains shared state and native integrations.
- `scripts/desktop_bridge.py` handles GIO defaults, iwd, and metrics.
- Keep comments brief and use argument arrays for commands.
- Format QML with `/usr/lib/qt6/bin/qmlformat -i <file>`; `.qmlformat.ini` holds the style.
- Preserve monitor assignments, app defaults, and network services.

Tests live in the dotfiles repository, outside the installed config.
Run `python3 tests/test_bridge.py` there after bridge changes.
Run notification tests on the private bus described in `README.md`.
Check affected panels and runtime logs after QML changes.
