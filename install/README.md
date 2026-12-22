# Installer

- `install.py`: restores the desktop on installed Arch Linux. Usage: [main README](../README.md#install).
- `quickshell.py`: installs Quickshell, its user service and D-Bus activation; keeps a snapshot for `--rollback-quickshell`.
- `packages.txt`: packages, grouped by what needs them. `#` starts a comment.
- `pkgbuilds/`: patched packages yay cannot provide. Now one: `xembed-sni-proxy-hyprland`, the tray proxy ([Tray](../desktop/README.md#how-hyprland-and-quickshell-work-together)).

`install.py` refuses root, and refuses `XDG_CONFIG_HOME` or `XDG_DATA_HOME` other than `~/.config`, `~/.local/share`. A full install needs x86_64 Arch. No service is restarted: a running session reloads changed Hyprland and Quickshell files by itself, and services already running keep their old program until the next login.

## Where files go

`INSTALL_MAP` at the top of `install.py` maps repo paths to targets. A directory copies its contents; a file copies to that exact path. Not in the map: `desktop/quickshell/` (`quickshell.py` installs it whole) and the built binaries (below).

Only files git tracks install: `git add` new ones. Markdown never installs. Outside a git checkout (or without git), everything installs except `.gitignore` junk (`*.bak`, `*.before-*`, `*.log`, `*~`, Python caches, built packages). Installed `.conf` files get `/home/maxgreene` replaced with your home; other files must not contain it. A file already identical stays; a replaced one is backed up under `~/.local/state/dotfiles/installs/`.

New config: put it in `desktop/` or `configurations/`, add one line to `INSTALL_MAP`.

## Local packages

After `packages.txt`, each tracked `pkgbuilds/<name>/` whose package is not installed at its PKGBUILD version gets built: files copied to a temp dir, `makepkg -si --needed --noconfirm` there. makepkg asks for sudo itself. Never builds in the repo. Bump `pkgrel` to force a rebuild.

An installed package the PKGBUILD conflicts with (e.g. unpatched `xembed-sni-proxy-standalone-git` from older installs) stops the installer before the build: `sudo pacman -R` it, rerun. `--config-only` skips this step.

## Settings app and helpers

The repo root is one cargo workspace: `desktop/settings` and the crates in `desktop/helpers/`. `cargo build --release --locked --workspace` runs there before any file is replaced; a failed build changes nothing, and neither does a destination that cannot be replaced (a directory in a file's place, a symlinked config folder). Each name in `BINARIES` (top of `install.py`) goes from where cargo built it to `~/.local/bin/` (old one backed up): `hyprland-settings`, `desktop-bridge`, `nextcloud-status`, `obsidian-todos`, `cloud-sidebar`. New binary: add its name there.

The settings launcher entry's `Exec=` becomes the binary's full path, quoted, since the session `PATH` may lack `~/.local/bin`. Build needs `rust`, `gtk4`, `libadwaita`, `libcloudproviders` (in `packages.txt`) and `base-devel` (linker, `pkgconf`). With `--config-only`, those and `quickshell` must already be installed.

## Session services

`SESSION_UNITS` lists user units linked into `~/.config/systemd/user/graphical-session.target.wants/`: `quickshell.service`, `hyprpaper.service`, `cloud-sidebar.service`, `hypridle.service`. Links skip `systemctl`, so a TTY works. `hypridle.service` links only if `/usr/lib/systemd/user/hypridle.service` exists; install `hypridle` and rerun to enable it.

System services stay off. If no `ly@*.service` is in `/etc/systemd/system/multi-user.target.wants/`, the installer prints `sudo systemctl enable ly@tty2.service`.

## Quickshell

`quickshell.py` snapshots `~/.config/quickshell/`, the user unit and the D-Bus activation file to `~/.local/state/dotfiles/quickshell/installs/`. Then it:

- copies `desktop/quickshell/` to `~/.config/quickshell/`: same rule as above, minus `.gitignore`;
- creates an empty `.qmlls.ini` there for the QML language server;
- copies its `integration/` unit and activation file to `~/.config/systemd/user/quickshell.service` and `~/.local/share/dbus-1/services/org.freedesktop.Notifications.service`.

Copies go through `~/.config/quickshell.installing`. A failed install restores the snapshot and deletes that folder; one left by an interrupted run moves into the new snapshot. `--rollback-quickshell` restores the last snapshot without starting services.

Qt updates: Quickshell uses Qt private API; if Arch ships a new Qt before rebuilding `quickshell`, it may crash. After `-Syu` bumps Qt, check `journalctl --user -u quickshell -b | grep 'built against Qt'`. Hit: `git clone https://gitlab.archlinux.org/archlinux/packaging/packages/quickshell.git`, `makepkg -si` there; Arch's next `quickshell` release replaces it. `xembed-sni-proxy-hyprland` uses public Qt API only: no rebuild.

## Files the settings app rewrites

Rerun restores the repo's `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf`, backing up the app's. Never touches `~/.config/hypr/generated.lua` or `~/.config/hyprland-settings/settings.json`, so other app settings survive.
