# Quickshell

Layout, IPC calls, and checks are in `README.md`.

- Keep comments brief and use argument arrays for commands.
- Format QML with `/usr/lib/qt6/bin/qmlformat -i <file>`; `.qmlformat.ini` holds the style.
- Preserve monitor assignments, app defaults, and network services.
- The Keybinds tab reads `hyprctl binds -j`. Give every `hl.bind` a `description = "Section: action"`, and update the repository's `KEYBINDS.md` to match.

Tests live in the dotfiles repository, outside the installed config. Run the README checks there.
After QML changes, check the affected panels and `journalctl --user -u quickshell -b`.
