# Hyprland dotfiles

My Arch Linux desktop: Hyprland with UWSM, a Quickshell bar and panels, a GTK settings app, Adwaita dark, and Papirus icons, plus the Neovim, terminal, shell, and OneDrive settings I use on it.

## What's where

| Folder | What it holds |
| --- | --- |
| [desktop/](desktop/README.md) | The graphical session: [Hyprland](desktop/hyprland/README.md), [Quickshell](desktop/quickshell/README.md), the [settings app](desktop/settings/README.md), the UWSM session, portals, the theme, launcher fixes, and the Nautilus cloud sidebar. |
| [configurations/](configurations/README.md) | App and tool settings: Neovim, OneDrive, Alacritty, and Zsh. |
| [install/](install/README.md) | The installer and the package list. |

Every shortcut is in [desktop/hyprland/KEYBINDS.md](desktop/hyprland/KEYBINDS.md). The READMEs explain each folder; the installer never copies Markdown files to `~`.

## Install

On an installed x86_64 Arch Linux system, as a regular user with sudo, from a TTY:

```sh
sudo pacman -Syu --needed git python
git clone https://github.com/maxgreene123/hyprland-dotfiles.git ~/hyprland-dotfiles
cd ~/hyprland-dotfiles
python3 install/install.py
```

The installer upgrades Arch, sets up yay, installs [install/packages.txt](install/packages.txt), builds the settings app with cargo, and copies the configs. It backs up replaced files to `~/.local/state/dotfiles/installs/`.

```sh
python3 install/install.py --dry-run              # preview
python3 install/install.py --config-only          # configs only
python3 install/install.py --rollback-quickshell  # restore the last Quickshell snapshot
```

## After installing

- Log in through **Hyprland (UWSM)**.
- Settings: `[SET]` on the bar or Super + Alt + S opens the settings app. It saves to `~/.config/maxshell/settings.json` and `~/.config/hypr/generated.lua`, and rewrites `hyprpaper.conf`, `hyprlock.conf`, and `hypridle.conf` in `~/.config/hypr/`. Rerunning the installer resets those three to the repo's versions.
- Monitors: one, `DP-3`. If yours differ, change `mainMonitor`, `sideMonitor`, and the `hl.monitor` mode at the top of `desktop/hyprland/hyprland.lua` (installed as `~/.config/hypr/hyprland.lua`), and the `monitor` lines in `hyprlock.conf` and `hyprpaper.conf` next to it.
- Zsh as login shell: `chsh -s /usr/bin/zsh`.
- OneDrive: sign in with `onedrive`, then `systemctl --user enable --now onedrive`.
- Neovim: the first launch installs the plugins pinned in `configurations/nvim/lazy-lock.json`.
