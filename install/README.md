# Installer

- `install.py` restores the desktop on an installed Arch Linux system. The usage is in the [main README](../README.md#install).
- `quickshell.py` installs Quickshell and its user service, and keeps a snapshot for `--rollback-quickshell`.
- `packages.txt` lists the packages, grouped by what needs them.

## Where files go

`INSTALL_MAP` at the top of `install.py` lists every repo path and where it installs. A directory copies everything inside it, and a file copies to that exact path. `desktop/quickshell/` is not in the map, because `quickshell.py` installs it as a whole.

Markdown files never install, so every README and `KEYBINDS.md` stay in the repo. Editor backups and Python caches are skipped too. Files a run replaces are backed up under `~/.local/state/dotfiles/installs/`.

To add a config, put it in `desktop/` or `configurations/`, then add one line to `INSTALL_MAP`.
