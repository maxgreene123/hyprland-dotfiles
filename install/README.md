# Installer

- `install.py`: restores the desktop on installed Arch Linux. Usage: [main README](../README.md#install).
- `quickshell.py`: installs Quickshell, its user service and D-Bus activation; keeps a snapshot for `--rollback-quickshell`.
- `packages.txt`: packages, grouped by what needs them. `#` starts a comment; `# AUR` marks what pacman alone cannot install (yay builds it).
- `pkgbuilds/`: patched packages yay cannot provide. Now one: `xembed-sni-proxy-hyprland`, the tray proxy ([Tray](../desktop/README.md#how-hyprland-and-quickshell-work-together)).

`install.py` refuses root, and refuses `XDG_CONFIG_HOME` or `XDG_DATA_HOME` other than `~/.config`, `~/.local/share`. A full install needs x86_64 Arch. No service is restarted: services already running keep their old program until the next login.

A running session takes over changed files, and the installer prints whether it did:

- **Hyprland:** when a `.lua` file in `~/.config/hypr/` changed, the installer runs `hyprctl reload` in each running Hyprland, then prints any config error. Hyprland also reloads by itself at the first file written, but drops changes that arrive during that reload. A reload turns Vibrance off: Super + Shift + J turns it on again.
- **Quickshell:** a changed file it has loaded makes it reload, once all files are in place ([Quickshell](#quickshell)).

## Where files go

`INSTALL_MAP` at the top of `install.py` maps repo paths to targets. A directory copies its contents; a file copies to that exact path. Not in the map: `desktop/quickshell/` (`quickshell.py` installs it whole) and the built binaries (below).

Only files git tracks install: `git add` new ones. Markdown never installs. Outside a git checkout (or without git), everything installs except `.gitignore` junk (`*.bak`, `*.before-*`, `*.log`, `*~`, Python caches, built packages). Installed `.conf` files get `/home/maxgreene` replaced with your home; other files must not contain it. A file already identical stays; a replaced one is backed up under `~/.local/state/dotfiles/installs/`, which the installer names if it stops midway. Changed files are written in place, for programs that watch the file itself; programs are swapped in one step. Missing home folders are created: `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Music`, `~/Pictures`, `~/Screenshots`, `~/Videos`.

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

- makes `~/.config/quickshell/` match `desktop/quickshell/`: same rule as above, minus `.gitignore`;
- creates an empty `.qmlls.ini` there for the QML language server;
- copies its `integration/` unit and activation file to `~/.config/systemd/user/quickshell.service` and `~/.local/share/dbus-1/services/org.freedesktop.Notifications.service`.

A running shell reloads at the first write to a file it has loaded, and misses every write until that reload is done. Written one by one, the files would leave it with old and new code mixed. So when a shell that has a changed file loaded is running, install and rollback swap the whole folder in one step (`mv --exchange`), then touch the changed files in the old folder, which the shell still watches: it reloads once, from the new folder. The installer waits up to 10 seconds for that, and says so if the shell did not reload, stopped, or could not load the files. Otherwise changed files are written in place, which keeps the shell's watches.

Everything is copied to `~/.config/quickshell.installing` first, so a full disk changes nothing. A failed install restores the snapshot and deletes that folder; one left by an interrupted run moves into the new snapshot. `--rollback-quickshell` restores the last snapshot without starting services. A rerun that changes nothing makes no new snapshot, so the rollback still leads back to the version before, also when the run before it was killed, even halfway through the copy.

Qt updates: Quickshell uses Qt private API; if Arch ships a new Qt before rebuilding `quickshell`, it may crash. After `-Syu` bumps Qt, check `journalctl --user -u quickshell -b | grep 'built against Qt'`. Hit: `git clone https://gitlab.archlinux.org/archlinux/packaging/packages/quickshell.git`, `makepkg -si` there; Arch's next `quickshell` release replaces it. `xembed-sni-proxy-hyprland` uses public Qt API only: no rebuild.

## Files a rerun keeps

Once `~/.local/bin/hyprland-settings` exists, a rerun leaves existing `USER_OWNED` files (top of `install.py`) alone: `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf` in `~/.config/hypr/`, which the settings app rewrites; Neovim's `lazy-lock.json`; wallpapers in `~/Pictures/`. It names each one that differs from the repo. For the repo's version, move yours aside and rerun.

The theme (GSettings) is set only until the settings app first saves. The installer never touches `~/.config/hypr/generated.lua` or `~/.config/hyprland-settings/settings.json`.
