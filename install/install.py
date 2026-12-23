#!/usr/bin/env python3
"""Restore this desktop on an installed Arch Linux system."""
import argparse
import datetime
import filecmp
import fnmatch
import functools
import importlib.util
import json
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
# main() refuses other XDG_CONFIG_HOME and XDG_DATA_HOME values: Hyprland, GTK
# and Neovim follow them, but hyprland.lua and Quickshell name ~/.config paths.
CONFIG = TARGET_HOME / '.config'
DATA = TARGET_HOME / '.local/share'
STATE = xdg_dir('XDG_STATE_HOME', TARGET_HOME / '.local/state') / 'dotfiles'
HOME_FOLDERS = ['Desktop', 'Documents', 'Downloads', 'Music', 'Pictures', 'Screenshots', 'Videos']
BOOTSTRAP = ['base-devel', 'git', 'python']
PACKAGE_LIST = ROOT / 'install/packages.txt'
# Patched packages yay cannot provide, one folder each; built after packages.txt.
PKGBUILDS = ROOT / 'install/pkgbuilds'
# Outside a git checkout, files matching these .gitignore globs stay behind.
JUNK = ['*.log', '*.bak', '*.before-*', '*~', '__pycache__', '*.pyc', '*.pkg.tar*']
SESSION_UNITS = {
    'quickshell.service': CONFIG / 'systemd/user/quickshell.service',
    'hyprpaper.service': Path('/usr/lib/systemd/user/hyprpaper.service'),
    'cloud-sidebar.service': CONFIG / 'systemd/user/cloud-sidebar.service',
    'hypridle.service': Path('/usr/lib/systemd/user/hypridle.service'),
}
# Enabled only when the package is installed, so --config-only works without it.
OPTIONAL_UNITS = {'hypridle.service'}
WANTS = CONFIG / 'systemd/user/graphical-session.target.wants'
# `systemctl enable ly@tty2.service` links here. The installer never enables system services.
SYSTEM_WANTS = Path('/etc/systemd/system/multi-user.target.wants')
# Built from source, one cargo workspace at the repo root: the settings app
# (desktop/settings) and the helpers (desktop/helpers). Each installs to BIN.
BINARIES = ['hyprland-settings', 'desktop-bridge', 'nextcloud-status', 'obsidian-todos', 'cloud-sidebar']
BIN = TARGET_HOME / '.local/bin'
# The settings app rewrites these (Wallpaper and Power pages), and Neovim its plugin
# lock; the wallpapers are the user's to change. A rerun leaves existing ones alone.
USER_OWNED = [CONFIG / 'hypr/hyprpaper.conf', CONFIG / 'hypr/hyprlock.conf', CONFIG / 'hypr/hypridle.conf',
              CONFIG / 'nvim/lazy-lock.json', TARGET_HOME / 'Pictures']
# The settings app's launcher entry; its Exec= gets the binary's full path.
SETTINGS_ENTRY = DATA / 'applications/io.github.maxgreene123.Settings.desktop'

# Where each part of the repo installs. A directory copies everything inside it;
# a file copies to that exact path. Not listed: desktop/quickshell, which
# install/quickshell.py installs with its user service, and BINARIES.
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
    ('desktop/cloud-sidebar/cloud-sidebar.service', CONFIG / 'systemd/user/cloud-sidebar.service'),
    ('desktop/cloud-sidebar/io.github.maxgreene123.CloudSidebar.desktop',
     DATA / 'applications/io.github.maxgreene123.CloudSidebar.desktop'),
    ('desktop/cloud-sidebar/io.github.maxgreene123.CloudSidebar.HideNextcloud.desktop',
     DATA / 'applications/io.github.maxgreene123.CloudSidebar.HideNextcloud.desktop'),
    ('desktop/cloud-sidebar/onedrive-cloud.png', DATA / 'icons/hicolor/48x48/apps/onedrive-cloud.png'),
    ('desktop/settings/io.github.maxgreene123.Settings.desktop', SETTINGS_ENTRY),
    # App and tool settings
    ('configurations/nvim', CONFIG / 'nvim'),
    ('configurations/onedrive', CONFIG / 'onedrive'),
    ('configurations/alacritty/alacritty.toml', CONFIG / 'alacritty/alacritty.toml'),
    ('configurations/zsh/zshrc', TARGET_HOME / '.zshrc'),
]


def run(*args, **kwargs):
    print('+ ' + shlex.join(map(str, args)), flush=True)
    return subprocess.run(list(map(str, args)), check=True, **kwargs)


@functools.cache
def git_files():
    """Files git tracks in this repo; None if ROOT is not the top of a git checkout."""
    try:
        top = subprocess.run(['git', '-C', ROOT, 'rev-parse', '--show-toplevel'],
                             capture_output=True, check=False)
        listed = subprocess.run(['git', '-C', ROOT, 'ls-files', '-z'], capture_output=True, check=False)
    except FileNotFoundError:
        return None
    if top.returncode or listed.returncode or Path(os.fsdecode(top.stdout.rstrip(b'\n'))) != ROOT:
        return None
    return frozenset(ROOT / os.fsdecode(name) for name in listed.stdout.split(b'\0') if name)


def installable(path):
    # Documentation stays in the repo. So do ignored leftovers (backups, logs,
    # caches): a git checkout installs only tracked files, anything else skips JUNK.
    if not path.is_file() or path.suffix == '.md':
        return False
    tracked = git_files()
    if tracked is not None:
        return path in tracked
    return not any(fnmatch.fnmatch(part, pattern)
                   for part in path.relative_to(ROOT).parts for pattern in JUNK)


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
            raise RuntimeError(f'Missing from the repo or not tracked by git: {source.relative_to(ROOT)}')
    return files


def check_destination(path):
    for parent in path.parents:
        # A home folder such as ~/Pictures may be a link to another disk.
        if parent == TARGET_HOME or parent.parent == TARGET_HOME and parent.name in HOME_FOLDERS:
            break
        if parent.is_symlink():
            raise RuntimeError(f'Configuration parent is a symlink: {parent}. Resolve it before installing.')
    if path.is_dir() and not path.is_symlink():
        raise RuntimeError(f'Expected a file, found a directory: {path}')


def check_targets():
    """Raises before the first write if something in the way cannot be replaced."""
    targets = [destination for _, destination in files_to_install()]
    targets += [BIN / name for name in BINARIES] + [WANTS / name for name in SESSION_UNITS]
    for target in targets:
        check_destination(target)
    for name in HOME_FOLDERS:
        folder = TARGET_HOME / name
        if (folder.exists() or folder.is_symlink()) and not folder.is_dir():
            raise RuntimeError(f'Expected a folder: {folder}')


def save_existing(path, backup):
    if path.exists() or path.is_symlink():
        saved = backup / 'home' / path.relative_to(TARGET_HOME)
        saved.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(path, saved, follow_symlinks=False)
        # Replace links themselves, never write through them.
        if path.is_symlink() or not os.access(path, os.W_OK):
            path.unlink()
    path.parent.mkdir(parents=True, exist_ok=True)


def install_file(source, destination, backup, text=None):
    """Installs source, or `text` in its place, backing up what was there. An identical file stays;
    returns whether this one was not.

    Written in place: a program that watches the file itself, as Hyprland does, sees it."""
    data = source.read_bytes() if text is None else text.encode()
    if destination.is_file() and not destination.is_symlink():
        if source.stat().st_mode == destination.stat().st_mode and destination.read_bytes() == data:
            return False
    save_existing(destination, backup)
    destination.write_bytes(data)
    shutil.copystat(source, destination)
    return True


def install_program(source, destination, backup):
    """As install_file, but swaps the file in one step: a running program cannot be written to,
    and Quickshell may start a helper at any moment."""
    if destination.is_file() and not destination.is_symlink():
        if source.stat().st_mode == destination.stat().st_mode and filecmp.cmp(source, destination, shallow=False):
            return
    staged = destination.with_name(f'.{destination.name}.installing')
    save_existing(destination, backup)
    try:
        shutil.copy2(source, staged)
        staged.replace(destination)
    finally:
        staged.unlink(missing_ok=True)


def desktop_exec_quote(argument):
    # Desktop Entry spec: quote, backslash-escape " ` $ \, then escape every
    # backslash again for the string value type; % becomes %%.
    quoted = '"' + re.sub(r'(["`$\\])', r'\\\1', str(argument)) + '"'
    return quoted.replace('\\', '\\\\').replace('%', '%%')


def tailored(source, destination):
    """The text to install where it depends on this home; None for a plain copy."""
    if source.suffix == '.conf':
        # hyprlock.conf and hyprpaper.conf name wallpapers by absolute path.
        return source.read_text().replace('/home/maxgreene', str(TARGET_HOME))
    if destination == SETTINGS_ENTRY:
        # uwsm resolves Exec against the session PATH, which may lack ~/.local/bin.
        # Quoted, so a home path with a space stays one argument.
        exec_line = 'Exec=' + desktop_exec_quote(BIN / 'hyprland-settings')
        return re.sub(r'^Exec=hyprland-settings(?=\s|$)', lambda _: exec_line,
                      source.read_text(), flags=re.MULTILINE)
    return None


def rerun():
    """Whether these dotfiles are installed already: the programs go in last."""
    return (BIN / 'hyprland-settings').exists()


def user_owned(path):
    return any(path == owned or owned in path.parents for owned in USER_OWNED)


def install_files(backup, keep):
    """With `keep`, existing USER_OWNED files stay. Returns the files written."""
    written = []
    for source, destination in files_to_install():
        text = tailored(source, destination)
        if keep and user_owned(destination) and destination.exists():
            if destination.read_bytes() != (source.read_bytes() if text is None else text.encode()):
                print(f'Kept yours: {destination}. For the one in the repo, move it aside and rerun.')
            continue
        if install_file(source, destination, backup, text):
            written.append(destination)
    for name in HOME_FOLDERS:
        (TARGET_HOME / name).mkdir(exist_ok=True)
    return written


def reload_hyprland():
    """Has every running Hyprland of this user read its config again.

    It reloads by itself at the first file written, but drops what it hears of the others until
    that reload is done: it can end up with old and new files mixed."""
    if not shutil.which('hyprctl'):
        return

    def hyprctl(*args):
        return subprocess.run(['hyprctl', *args], stdout=subprocess.PIPE, text=True, check=False).stdout.strip()

    for instance in re.findall(r'^instance (\S+):$', hyprctl('instances'), re.MULTILINE):
        answer = hyprctl('--instance', instance, 'reload')
        errors = hyprctl('--instance', instance, 'configerrors')
        if answer != 'ok':
            print('The running Hyprland did not reload its config; run: hyprctl reload\n' + answer)
        elif errors:
            print('The running Hyprland reloaded its config, with errors:\n' + errors)
        else:
            print('The running Hyprland reloaded its config.')


def enable_session_units(backup):
    # Links instead of systemctl, so it works from a TTY.
    for name, target in SESSION_UNITS.items():
        if name in OPTIONAL_UNITS and not target.exists():
            print(f'Not enabling {name}: {target} is missing. Install its package and rerun.')
            continue
        link = WANTS / name
        if not (link.is_symlink() and Path(os.readlink(link)) == target):
            save_existing(link, backup)
            link.unlink(missing_ok=True)
            link.symlink_to(target)


def build_binaries():
    """Builds the workspace; returns where cargo put each of BINARIES."""
    if not shutil.which('cargo'):
        raise RuntimeError('Install rust (cargo) to build the settings app and helpers.')
    # Cargo names each file it built. Its output is not always ROOT/target/release
    # (CARGO_TARGET_DIR, a build target in a cargo config), and a file found
    # there by name could be a stale one.
    build = run('cargo', 'build', '--release', '--locked', '--workspace',
                '--message-format=json-render-diagnostics', cwd=ROOT, stdout=subprocess.PIPE, text=True)
    built = {}
    for line in build.stdout.splitlines():
        message = json.loads(line)
        if message.get('reason') == 'compiler-artifact' and message.get('executable'):
            built[message['target']['name']] = Path(message['executable'])
    missing = [name for name in BINARIES if name not in built]
    if missing:
        raise RuntimeError('cargo built no ' + ', '.join(missing) + '. Check BINARIES in install.py.')
    return built


def install_binaries(built, backup):
    for name in BINARIES:
        install_program(built[name], BIN / name, backup)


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
    missing = [name for name in packages if not installed(name)]
    if missing:
        run('yay', '-S', '--needed', *missing)


def local_pkgbuilds():
    return sorted(path.parent for path in PKGBUILDS.glob('*/PKGBUILD') if installable(path))


def srcinfo(folder):
    """Package names, full version and conflicts, as makepkg reads the PKGBUILD."""
    result = subprocess.run(['makepkg', '--printsrcinfo'], cwd=folder, stdout=subprocess.PIPE,
                            text=True, check=False)
    if result.returncode:
        raise RuntimeError(f'makepkg --printsrcinfo failed for pkgbuilds/{folder.name}; fix its PKGBUILD.')
    fields = {}
    for line in result.stdout.splitlines():
        key, separator, value = line.strip().partition(' = ')
        if separator:
            fields.setdefault(key, []).append(value)
    version = f"{fields['pkgver'][0]}-{fields['pkgrel'][0]}"
    # Like pacman -Q, leave out epoch 0, which makepkg still prints.
    if int(fields.get('epoch', ['0'])[0]):
        version = f"{fields['epoch'][0]}:{version}"
    conflicts = [re.split('[<>=]', name, maxsplit=1)[0] for name in fields.get('conflicts', [])]
    return fields['pkgname'], version, conflicts


def installed(name):
    # [name, version] of the installed package; pacman also answers for a package providing `name`.
    result = subprocess.run(['pacman', '-Q', name], stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, text=True, check=False)
    return result.stdout.split() if result.returncode == 0 else []


def install_local_packages():
    # makepkg runs in a temporary copy, so build files never land in the repo.
    for folder in local_pkgbuilds():
        with tempfile.TemporaryDirectory(prefix='dotfiles-pkgbuild-') as temporary:
            build = Path(temporary) / folder.name
            build.mkdir()
            for path in folder.iterdir():
                if installable(path):
                    shutil.copy2(path, build)
            names, version, conflicts = srcinfo(build)
            if all(installed(name) == [name, version] for name in names):
                print(f'{folder.name} {version} is installed; not rebuilding.')
                continue
            # --noconfirm answers no to pacman's "remove the conflicting package?".
            for conflict in conflicts:
                owner = installed(conflict)
                if owner and owner[0] not in names:
                    raise RuntimeError(f'{owner[0]} conflicts with {folder.name}. '
                                       f'Remove it (sudo pacman -R {owner[0]}) and rerun.')
            run('makepkg', '-si', '--needed', '--noconfirm', cwd=build)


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
    install_local_packages()


def install_ohmyzsh():
    ohmyzsh = TARGET_HOME / '.oh-my-zsh'
    if not (ohmyzsh / 'oh-my-zsh.sh').is_file():
        if ohmyzsh.exists() or ohmyzsh.is_symlink():
            raise RuntimeError(f'Incomplete Oh My Zsh installation: {ohmyzsh}. Move it aside and rerun.')
        run('git', 'clone', '--depth=1', 'https://github.com/ohmyzsh/ohmyzsh.git', ohmyzsh)


def theme_is_the_apps():
    """Whether the settings app has saved: its Appearance page owns the theme from then on."""
    return (CONFIG / 'hyprland-settings/settings.json').exists()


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
    from gi.repository import Gio, GLib

    # Gio.AppInfo.get_default_for_type falls back to any app for the type, so
    # "missing" means no entry in the user's mimeapps.list.
    mimeapps = GLib.KeyFile()
    try:
        mimeapps.load_from_file(str(CONFIG / 'mimeapps.list'), GLib.KeyFileFlags.NONE)
        chosen = set(mimeapps.get_keys('Default Applications')[0])
    except GLib.Error:
        chosen = set()
    roles = {
        'librewolf.desktop': ['x-scheme-handler/http', 'x-scheme-handler/https', 'text/html', 'application/xhtml+xml'],
        'org.gnome.Nautilus.desktop': ['inode/directory'],
        'dev.zed.Zed.desktop': ['text/plain'],
    }
    # Not Gio.DesktopAppInfo.new: deprecated, and it raises TypeError for a missing entry.
    apps = {app.get_id(): app for app in Gio.AppInfo.get_all()}
    for desktop_id, types in roles.items():
        app = apps.get(desktop_id)
        if app is None:
            raise RuntimeError(f'Missing desktop entry: {desktop_id}')
        for mime in types:
            if mime not in chosen:
                if not app.set_as_default_for_type(mime):
                    raise RuntimeError(f'Could not set a default for {mime}')


def rollback_quickshell():
    session = quickshell_installer()
    marker = session.STATE / 'last-install'
    if not marker.is_file():
        raise RuntimeError('No Quickshell installation backup found.')
    session.restore(Path(marker.read_text().strip()))
    marker.unlink()
    print('Previous Quickshell files restored.')


def print_plan(config_only):
    print('Restore target:', TARGET_HOME)
    print('Replaced files are backed up under:', STATE / 'installs')
    keep = rerun()
    if git_files() is None:
        print('Not a git checkout, or no git: installing every file except ' + ' '.join(JUNK))
    for source, destination in files_to_install():
        stays = keep and user_owned(destination) and destination.exists()
        print(f'  {source.relative_to(ROOT)} -> {destination}' + (' (yours stays)' if stays else ''))
    print('  Create missing ' + ', '.join(f'~/{name}' for name in HOME_FOLDERS))
    print(f'  Build the cargo workspace (cargo build --release --locked) -> {BIN}/: ' + ', '.join(BINARIES))
    print('  Quickshell configuration, user service, and D-Bus activation')
    print('  A running Hyprland and Quickshell reload if a file they loaded changed')
    print('  Link Neovim\'s TypeScript fallback to /usr/lib/node_modules/typescript')
    print('  Enable ' + ', '.join(name + (' (if installed)' if name in OPTIONAL_UNITS else '')
                                for name in SESSION_UNITS) + ' for graphical-session.target')
    if not config_only:
        print('  Upgrade Arch; bootstrap yay; install desktop dependencies from install/packages.txt:')
        print('  ' + ' '.join(read_packages()))
        for folder in local_pkgbuilds():
            print(f'  Unless installed at its version, build {folder.relative_to(ROOT)} '
                  'in a temporary copy: makepkg -si --needed --noconfirm')
        print('  Install Oh My Zsh, set ' + ('' if theme_is_the_apps() else 'desktop theme and ') + 'missing app defaults')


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
        rollback_quickshell()
        return 0
    print_plan(args.config_only)
    if args.dry_run:
        return 0
    if os.geteuid() == 0:
        parser.error('Run as your regular user, not root. The installer uses sudo for system changes.')
    if xdg_dir('XDG_CONFIG_HOME', CONFIG) != CONFIG or xdg_dir('XDG_DATA_HOME', DATA) != DATA:
        parser.error('These dotfiles require the standard ~/.config and ~/.local/share paths.')
    if not args.config_only and ('ID=arch\n' not in Path('/etc/os-release').read_text() or os.uname().machine != 'x86_64'):
        parser.error('The package list targets x86_64 Arch Linux.')
    if not args.config_only:
        install_packages()
        install_ohmyzsh()
    if not shutil.which('quickshell'):
        raise RuntimeError('Install quickshell before restoring configuration.')
    # Build and check first, so a failure leaves every installed file untouched.
    built = build_binaries()
    check_targets()
    keep = rerun()
    backup = STATE / 'installs' / datetime.datetime.now().strftime('%Y%m%d-%H%M%S-%f')
    backup.mkdir(parents=True, mode=0o700)
    session = quickshell_installer()
    try:
        written = install_files(backup, keep)
        if any(path.suffix == '.lua' and CONFIG / 'hypr' in path.parents for path in written):
            reload_hyprland()
        enable_session_units(backup)
        install_binaries(built, backup)
        neovim_typescript()
        session.install(git_files())
        if not args.config_only:
            if not theme_is_the_apps():
                desktop_preferences()
            default_apps()
    except BaseException:
        if (backup / 'home').is_dir():
            print('\nStopped midway. Files replaced so far are in', backup / 'home', file=sys.stderr)
        raise
    if (backup / 'home').is_dir():
        print('\nDotfiles installed. Replaced files:', backup / 'home')
    else:
        backup.rmdir()
        print('\nDotfiles installed. No file outside Quickshell needed replacing.')
    print('Quickshell backups:', session.STATE / 'installs')
    print('No service was restarted: those already running keep their old program until the next login.')
    print('First install: log out and launch Hyprland through UWSM.')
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
