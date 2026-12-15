# Hyprland dotfiles

My Arch Linux desktop: Hyprland with UWSM, a Quickshell bar and panels, Adwaita dark, and Papirus icons.

- [KEYBINDS.md](KEYBINDS.md): every shortcut.
- [quickshell/README.md](quickshell/README.md): the bar, panels, and widgets.

## Layout

- `hypr/`: Hyprland (`hyprland.lua`), lock screen, wallpaper, shaders, and scripts.
- `quickshell/`: bar, launcher, panels, notifications, and theme.
- `install/`: the installer and package list.
- `uwsm/`: session environment.
- `onedrive/`: OneDrive client settings.
- `gtk-3.0/`, `gtk-4.0/`, `gtkrc-2.0`, `icons/`, `xdg-desktop-portal/`: appearance and portals.
- `alacritty.toml`, `zshrc`: terminal and shell.
- `applications/`, `dbus-1/`, `systemd/`, `scripts/`, `Pictures/`: desktop entries, services, maintenance tools, and wallpapers.

## Install

On an installed x86_64 Arch Linux system, as a regular user with sudo, from a TTY:

```sh
sudo pacman -Syu --needed git python
git clone https://github.com/maxgreene123/hyprland-dotfiles.git ~/hyprland-dotfiles
cd ~/hyprland-dotfiles
python3 install/install.py
```

The installer upgrades Arch, sets up yay, installs [install/packages.txt](install/packages.txt), and copies the configs. It backs up replaced files to `~/.local/state/dotfiles/installs/`.

```sh
python3 install/install.py --dry-run              # preview
python3 install/install.py --config-only          # configs only
python3 install/install.py --rollback-quickshell  # restore the last Quickshell snapshot
```

## After installing

- Log in through **Hyprland (UWSM)**.
- Monitors: the active setup is home, `DP-3` alone. The school setup, `DP-2` plus `HDMI-A-1`, is commented out in `hypr/hyprland.lua`, `hypr/hyprlock.conf`, and `hypr/hyprpaper.conf`; swap the blocks to move. For other monitors, change `mainMonitor`, `sideMonitor`, and the `hl.monitor` modes at the top of `hypr/hyprland.lua`.
- Zsh as login shell: `chsh -s /usr/bin/zsh`.
- OneDrive: sign in with `onedrive`, then `systemctl --user enable --now onedrive`.
