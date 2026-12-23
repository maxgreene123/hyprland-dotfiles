# Hyprland dotfiles

Arch Linux desktop: Hyprland on UWSM, Quickshell bar and panels, GTK settings app, Adwaita dark, Papirus icons. Plus Neovim, Alacritty, Zsh and OneDrive configs.

## Layout

| Folder | Holds |
| --- | --- |
| [desktop/](desktop/README.md) | Graphical session: [Hyprland](desktop/hyprland/README.md), [Quickshell](desktop/quickshell/README.md), [settings app](desktop/settings/README.md), [Rust helpers](desktop/helpers/README.md), UWSM env, portals, theme, launcher fixes, Nautilus cloud sidebar. |
| [configurations/](configurations/README.md) | Neovim, OneDrive, Alacritty, Zsh. |
| [install/](install/README.md) | Installer, package list, patched PKGBUILDs. |

Shortcuts: [desktop/hyprland/KEYBINDS.md](desktop/hyprland/KEYBINDS.md). Markdown never installs to `~`.

## Install

Needs installed x86_64 Arch Linux. From a TTY, as a regular user with sudo:

```sh
sudo pacman -Syu --needed git python
git clone https://github.com/maxgreene123/hyprland-dotfiles.git ~/hyprland-dotfiles
cd ~/hyprland-dotfiles
python3 install/install.py
```

Installer upgrades Arch, bootstraps yay, installs [install/packages.txt](install/packages.txt), builds the patched tray proxy from [install/pkgbuilds/](install/README.md#local-packages) with makepkg, installs Oh My Zsh, builds the settings app and helpers with cargo, copies configs, then sets the GTK theme and missing default apps (LibreWolf, Nautilus, Zed). Replaced files are backed up to `~/.local/state/dotfiles/installs/`. A rerun keeps what you or the settings app changed: [Files a rerun keeps](install/README.md#files-a-rerun-keeps).

```sh
python3 install/install.py --dry-run              # print the plan, change nothing
python3 install/install.py --config-only          # configs only; packages must exist
python3 install/install.py --rollback-quickshell  # restore the last Quickshell snapshot
```

## After install

- Enable ly once: `sudo systemctl enable ly@tty2.service` (installer prints this if no `ly@` unit is enabled). Log in through **Hyprland (UWSM)**.
- Settings app: Super + Alt + S or the Control Center's Settings tile. Saves `~/.config/hyprland-settings/settings.json` and `~/.config/hypr/generated.lua`; rewrites `hyprpaper.conf`, `hyprlock.conf`, `hypridle.conf` in `~/.config/hypr/`. An installer rerun leaves all of them alone.
- Monitors: set up for one, `DP-3`. For others, edit `mainMonitor`, `sideMonitor` and the `hl.monitor` rule (its `desc:` output and mode) at the top of `desktop/hyprland/hyprland.lua` (installed as `~/.config/hypr/hyprland.lua`), plus the `monitor` line in `hyprpaper.conf`. Quickshell names no outputs: a bar lists 11–20 on any monitor showing one of them, except the one holding workspace 1.
- CS2 plugin, from inside Hyprland: `hyprpm update`, `hyprpm add https://github.com/hyprwm/hyprland-plugins`, `hyprpm enable csgo-vulkan-fix`.
- Zsh as login shell: `chsh -s /usr/bin/zsh`.
- OneDrive: sign in with `onedrive`, then `systemctl --user enable --now onedrive`.
- Neovim: first launch installs plugins pinned in `configurations/nvim/lazy-lock.json`.
