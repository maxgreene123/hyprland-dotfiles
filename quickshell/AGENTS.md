# Quickshell

Layout, IPC calls, and checks are in `README.md`.

- Keep comments brief and use argument arrays for commands.
- Format QML with `/usr/lib/qt6/bin/qmlformat -i <file>`; `.qmlformat.ini` holds the style.
- Preserve monitor assignments, app defaults, and network services.
- Keybinds are listed in three places: the repository's `hypr/hyprland.lua` and `KEYBINDS.md`, and `modules/panels/SettingsPage.qml` here. Change all three together.

Tests live in the dotfiles repository, outside the installed config. Run the README checks there.
After QML changes, check the affected panels and `journalctl --user -u quickshell -b`.
