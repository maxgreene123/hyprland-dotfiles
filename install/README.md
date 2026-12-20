# Installer

- `install.py` restores the desktop on an installed Arch Linux system. The usage is in the [main README](../README.md#install).
- `quickshell.py` installs Quickshell and its user service, and keeps a snapshot for `--rollback-quickshell`.
- `packages.txt` lists the packages, grouped by what needs them.

## Where files go

`INSTALL_MAP` at the top of `install.py` lists every repo path and where it installs. A directory copies everything inside it, and a file copies to that exact path. `desktop/quickshell/` is not in the map, because `quickshell.py` installs it as a whole.

Markdown files never install, so every README and `KEYBINDS.md` stay in the repo. Editor backups and Python caches are skipped too. Files a run replaces are backed up under `~/.local/state/dotfiles/installs/`.

To add a config, put it in `desktop/` or `configurations/`, then add one line to `INSTALL_MAP`.

## The settings app

`install.py` builds `desktop/settings` with `cargo build --release --locked` before it replaces any file, then copies the binary to `~/.local/bin/hyprland-settings` (backing up the old one). Its launcher entry is in `INSTALL_MAP`. The build needs `rust`, `gtk4`, and `libadwaita`, which `packages.txt` lists; with `--config-only` they must already be installed.

## Session services

`SESSION_UNITS` lists the user services linked into `graphical-session.target.wants`. `hypridle.service` is linked only when `/usr/lib/systemd/user/hypridle.service` exists, so `--config-only` works without hypridle; install it and rerun to enable it.

## Files the settings app rewrites

The settings app rewrites `hyprpaper.conf`, `hyprlock.conf`, and `hypridle.conf` in `~/.config/hypr/`. A rerun restores the repo's versions and backs up the app's. It never touches `~/.config/hypr/generated.lua` or `~/.config/maxshell/settings.json`, so the app's other settings survive.
