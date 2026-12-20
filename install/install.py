#!/usr/bin/env python3
"""Restore this desktop on an installed Arch Linux system."""
import argparse
import datetime
import importlib.util
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile


def xdg_dir(variable, default):
    # The XDG spec treats unset, empty and relative values as unset.
    value = os.environ.get(variable, '')
    return Path(value) if os.path.isabs(value) else default


ROOT = Path(__file__).resolve().parents[1]
TARGET_HOME = Path.home()
# main() refuses other XDG_CONFIG_HOME and XDG_DATA_HOME values: hyprland.lua
# and Quickshell name ~/.config paths, and quickshell.py follows both variables.
CONFIG = TARGET_HOME / '.config'
DATA = TARGET_HOME / '.local/share'
STATE = xdg_dir('XDG_STATE_HOME', TARGET_HOME / '.local/state') / 'dotfiles'
HOME_FOLDERS = ['Desktop', 'Documents', 'Downloads', 'Music', 'Pictures', 'Screenshots', 'Videos']
BOOTSTRAP = ['base-devel', 'git', 'python']
PACKAGE_LIST = ROOT / 'install/packages.txt'
SESSION_UNITS = {
    'quickshell.service': CONFIG / 'systemd/user/quickshell.service',
    'hyprpaper.service': Path('/usr/lib/systemd/user/hyprpaper.service'),
    'cloud-sidebar.service': CONFIG / 'systemd/user/cloud-sidebar.service',
    'hypridle.service': Path('/usr/lib/systemd/user/hypridle.service'),
}
# Enabled only when the package is installed, so --config-only works without it.
OPTIONAL_UNITS = {'hypridle.service'}
# `systemctl enable ly@tty2.service` links here. The installer never enables system services.
SYSTEM_WANTS = Path('/etc/systemd/system/multi-user.target.wants')
# The settings app is built from source; see desktop/settings/README.md.
SETTINGS_CRATE = ROOT / 'desktop/settings'
SETTINGS_BINARY = TARGET_HOME / '.local/bin/hyprland-settings'


def run(*args, **kwargs):
    print('+ ' + shlex.join(map(str, args)), flush=True)
    return subprocess.run(list(map(str, args)), check=True, **kwargs)


# Where each part of the repo installs. A directory copies everything inside it;
# a file copies to that exact path. desktop/quickshell is not listed here:
# install/quickshell.py installs it with its user service.
INSTALL_MAP = [
    # The desktop session
    ('desktop/hyprland', CONFIG / 'hypr'),
    ('desktop/uwsm', CONFIG / 'uwsm'),
    ('desktop/xdg-desktop-portal', CONFIG / 'xdg-desktop-portal'),
    ('desktop/appearance/gtk-3.0', CONFIG / 'gtk-3.0'),
    ('desktop/appearance/gtk-4.0', CONFIG / 'gtk-4.0'),
    ('desktop/appearance/gtkrc-2.0', TARGET_HOME / '.gtkrc-2.0'),
    ('desktop/appearance/icons', DATA / 'icons'),
    ('desktop/appearance/wallpapers', TARGET_HOME / 'Pictures'),
    ('desktop/applications', DATA / 'applications'),
    ('desktop/cloud-sidebar/cloud-sidebar', TARGET_HOME / '.local/bin/cloud-sidebar'),
    ('desktop/cloud-sidebar/cloud-sidebar.service', CONFIG / 'systemd/user/cloud-sidebar.service'),
    ('desktop/cloud-sidebar/io.github.maxgreene123.CloudSidebar.desktop',
     DATA / 'applications/io.github.maxgreene123.CloudSidebar.desktop'),
    ('desktop/cloud-sidebar/io.github.maxgreene123.CloudSidebar.HideNextcloud.desktop',
     DATA / 'applications/io.github.maxgreene123.CloudSidebar.HideNextcloud.desktop'),
    ('desktop/cloud-sidebar/onedrive-cloud.png', DATA / 'icons/hicolor/48x48/apps/onedrive-cloud.png'),
    ('desktop/settings/io.github.maxgreene123.Settings.desktop',
     DATA / 'applications/io.github.maxgreene123.Settings.desktop'),
    # App and tool settings
    ('configurations/nvim', CONFIG / 'nvim'),
    ('configurations/onedrive', CONFIG / 'onedrive'),
    ('configurations/alacritty/alacritty.toml', CONFIG / 'alacritty/alacritty.toml'),
    ('configurations/zsh/zshrc', TARGET_HOME / '.zshrc'),
]


def installable(path):
    # Documentation stays in the repo; editor and Python leftovers never install.
    return (path.is_file() and path.suffix != '.md' and not path.name.endswith('~')
            and path.suffix != '.pyc' and '__pycache__' not in path.parts)


def files_to_install():
    files = []
    for source, destination in INSTALL_MAP:
        source = ROOT / source
        if source.is_dir():
            files.extend((path, destination / path.relative_to(source))
                         for path in sorted(source.rglob('*')) if installable(path))
        elif installable(source):
            files.append((source, destination))
        else:
            raise RuntimeError(f'Missing from the repo: {source.relative_to(ROOT)}')
    return files


def check_destination(path):
    for parent in path.parents:
        if parent == TARGET_HOME:
            break
        if parent.is_symlink():
            raise RuntimeError(f'Configuration parent is a symlink: {parent}. Resolve it before installing.')
    if path.is_dir() and not path.is_symlink():
        raise RuntimeError(f'Expected a file, found a directory: {path}')


def save_existing(path, backup):
    check_destination(path)
    if path.exists() or path.is_symlink():
        saved = backup / 'home' / path.relative_to(TARGET_HOME)
        saved.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, saved, follow_symlinks=False)
        # Replace links themselves, never write through them.
        path.unlink()
    path.parent.mkdir(parents=True, exist_ok=True)


def install_files(backup):
    files = files_to_install()
    for _, destination in files:
        check_destination(destination)
    for source, destination in files:
        save_existing(destination, backup)
        shutil.copy2(source, destination)
        if source.suffix in {'.conf', '.sh'}:
            text = destination.read_text()
            if '/home/maxgreene' in text:
                destination.write_text(text.replace('/home/maxgreene', str(TARGET_HOME)))
    for name in HOME_FOLDERS:
        (TARGET_HOME / name).mkdir(exist_ok=True)
    # Enable without systemctl so it works from a TTY.
    wants = CONFIG / 'systemd/user/graphical-session.target.wants'
    for name, target in SESSION_UNITS.items():
        if name in OPTIONAL_UNITS and not target.exists():
            print(f'Not enabling {name}: {target} is missing. Install its package and rerun.')
            continue
        link = wants / name
        save_existing(link, backup)
        link.symlink_to(target)


def build_settings_app():
    if not shutil.which('cargo'):
        raise RuntimeError('Install rust (cargo) to build the settings app.')
    run('cargo', 'build', '--release', '--locked', cwd=SETTINGS_CRATE)
    return SETTINGS_CRATE / 'target/release/hyprland-settings'


def desktop_exec_quote(argument):
    # Desktop Entry spec: quote, backslash-escape " ` $ \, then escape every
    # backslash again for the string value type; % becomes %%.
    quoted = '"' + re.sub(r'(["`$\\])', r'\\\1', str(argument)) + '"'
    return quoted.replace('\\', '\\\\').replace('%', '%%')


def install_settings_app(binary, backup):
    save_existing(SETTINGS_BINARY, backup)
    shutil.copy2(binary, SETTINGS_BINARY)
    # uwsm resolves Exec against the session PATH, which may lack ~/.local/bin.
    # Quoted, so a home path with a space stays one argument.
    entry = DATA / 'applications/io.github.maxgreene123.Settings.desktop'
    exec_line = 'Exec=' + desktop_exec_quote(SETTINGS_BINARY)
    entry.write_text(re.sub(r'^Exec=hyprland-settings(?=\s|$)', lambda _: exec_line,
                            entry.read_text(), flags=re.MULTILINE))


def quickshell_installer():
    spec = importlib.util.spec_from_file_location('dotfiles_session', ROOT / 'install/quickshell.py')
    session = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(session)
    return session


def read_packages():
    packages = []
    for line in PACKAGE_LIST.read_text().splitlines():
        name = line.split('#', 1)[0].strip()
        if not name:
            continue
        if name.startswith('-') or any(c.isspace() for c in name):
            raise ValueError(f'Invalid package name: {name!r}')
        if name not in packages:
            packages.append(name)
    if not packages:
        raise ValueError('The desktop package list is empty.')
    return packages


def install_requested_packages(packages):
    missing = [name for name in packages if subprocess.run(
        ['pacman', '-Qq', name], stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, check=False).returncode != 0]
    if missing:
        run('yay', '-S', '--needed', *missing)


def neovim_typescript():
    # configurations/nvim/init.lua points ts_ls at this fallback TypeScript; use the system package.
    target = Path('/usr/lib/node_modules/typescript')
    link = DATA / 'nvim/typescript-runtime/node_modules/typescript'
    if not target.is_dir() or link.exists() or link.is_symlink():
        return
    link.parent.mkdir(parents=True, exist_ok=True)
    link.symlink_to(target)


def install_packages():
    packages = read_packages()
    run('sudo', 'pacman', '-Syu', '--needed', *BOOTSTRAP)
    if not shutil.which('yay'):
        with tempfile.TemporaryDirectory(prefix='dotfiles-yay-') as temporary:
            checkout = Path(temporary) / 'yay'
            run('git', 'clone', 'https://aur.archlinux.org/yay.git', checkout)
            run('makepkg', '-si', cwd=checkout)
    install_requested_packages(packages)
    ohmyzsh = TARGET_HOME / '.oh-my-zsh'
    if not (ohmyzsh / 'oh-my-zsh.sh').is_file():
        if ohmyzsh.exists() or ohmyzsh.is_symlink():
            raise RuntimeError(f'Incomplete Oh My Zsh installation: {ohmyzsh}. Move it aside and rerun.')
        run('git', 'clone', '--depth=1', 'https://github.com/ohmyzsh/ohmyzsh.git', ohmyzsh)


def desktop_preferences():
    # Store settings from a TTY without needing a running graphical session.
    settings = {
        'color-scheme': 'prefer-dark', 'gtk-theme': 'Adwaita-dark',
        'icon-theme': 'Papirus-Dark', 'cursor-theme': 'Adwaita', 'cursor-size': '24',
    }
    for key, value in settings.items():
        run('dbus-run-session', '--', 'gsettings', 'set', 'org.gnome.desktop.interface', key, value)


def default_apps():
    import gi
    gi.require_version('Gio', '2.0')
    from gi.repository import Gio

    roles = {
        'librewolf.desktop': ['x-scheme-handler/http', 'x-scheme-handler/https', 'text/html', 'application/xhtml+xml'],
        'org.gnome.Nautilus.desktop': ['inode/directory'],
        'dev.zed.Zed.desktop': ['text/plain'],
    }
    for desktop_id, types in roles.items():
        app = Gio.DesktopAppInfo.new(desktop_id)
        if app is None:
            raise RuntimeError(f'Missing desktop entry: {desktop_id}')
        for mime in types:
            if Gio.AppInfo.get_default_for_type(mime, False) is None:
                if not app.set_as_default_for_type(mime):
                    raise RuntimeError(f'Could not set a default for {mime}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--dry-run', action='store_true', help='Print the plan without writes, downloads, or package changes.')
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument('--rollback-quickshell', action='store_true', help='Restore the previous Quickshell files without starting services.')
    mode.add_argument('--config-only', action='store_true', help='Restore user files only; dependencies and Oh My Zsh must already exist.')
    args = parser.parse_args()
    if args.rollback_quickshell:
        if args.dry_run:
            print('Restore the last Quickshell installation without starting services.')
            return 0
        if os.geteuid() == 0:
            parser.error('Run as your regular user, not root.')
        session = quickshell_installer()
        marker = session.STATE / 'last-install'
        if not marker.is_file():
            raise RuntimeError('No Quickshell installation backup found.')
        session.restore(Path(marker.read_text().strip()))
        marker.unlink()
        print('Previous Quickshell files restored. Log out and back in to use them.')
        return 0
    print('Restore target:', TARGET_HOME)
    print('Replaced files are backed up under:', STATE / 'installs')
    for source, destination in files_to_install():
        print(f'  {source.relative_to(ROOT)} -> {destination}')
    print('  Create missing ' + ', '.join(f'~/{name}' for name in HOME_FOLDERS))
    print(f'  Build desktop/settings (cargo build --release --locked) -> {SETTINGS_BINARY}')
    print('  Quickshell configuration, user service, and D-Bus activation (start at next Hyprland login)')
    print('  Link Neovim\'s TypeScript fallback to /usr/lib/node_modules/typescript')
    print('  Enable ' + ', '.join(name + (' (if installed)' if name in OPTIONAL_UNITS else '')
                                for name in SESSION_UNITS) + ' for graphical-session.target')
    if not args.config_only:
        print('  Upgrade Arch; bootstrap yay; install desktop dependencies from install/packages.txt:')
        print('  ' + ' '.join(read_packages()))
        print('  Install Oh My Zsh, set desktop theme and missing app defaults')
    if args.dry_run:
        return 0
    if os.geteuid() == 0:
        parser.error('Run as your regular user, not root. The installer uses sudo for system changes.')
    if xdg_dir('XDG_CONFIG_HOME', CONFIG) != CONFIG or xdg_dir('XDG_DATA_HOME', DATA) != DATA:
        parser.error('These dotfiles require the standard ~/.config and ~/.local/share paths.')
    if not args.config_only and ('ID=arch\n' not in Path('/etc/os-release').read_text() or os.uname().machine != 'x86_64'):
        parser.error('The package list targets x86_64 Arch Linux.')
    backup = STATE / 'installs' / datetime.datetime.now().strftime('%Y%m%d-%H%M%S-%f')
    backup.mkdir(parents=True, mode=0o700)
    print('Backup:', backup, flush=True)
    if not args.config_only:
        install_packages()
    if not shutil.which('quickshell'):
        raise RuntimeError('Install quickshell before restoring configuration.')
    # Build first, so a failed build leaves every installed file untouched.
    settings_app = build_settings_app()
    install_files(backup)
    install_settings_app(settings_app, backup)
    neovim_typescript()
    quickshell_installer().install()
    if not args.config_only:
        desktop_preferences()
        default_apps()
    print('\nDotfiles installed. File backups:', backup / 'home')
    print('Quickshell backups:', STATE / 'quickshell/installs')
    print('Log out and launch Hyprland through UWSM. No running session or network services were restarted.')
    if not any(SYSTEM_WANTS.glob('ly@*.service')):
        print('To log in through ly, run: sudo systemctl enable ly@tty2.service')
    print('To make Zsh your login shell, run: chsh -s /usr/bin/zsh')
    print('Network profiles, account sign-ins, bootloader setup, and personal documents require separate restoration.')
    if not (TARGET_HOME / '.oh-my-zsh/oh-my-zsh.sh').is_file():
        print('Oh My Zsh is missing; run the full installer before using the restored .zshrc.')
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f'Install failed: {error}', file=sys.stderr)
        sys.exit(1)
