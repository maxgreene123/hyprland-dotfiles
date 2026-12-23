#!/usr/bin/env python3
"""Internal Quickshell installation and rollback support for install.py.

Never starts or stops services. A running shell reloads when a file it has loaded changes.
"""
import contextlib
import datetime
import filecmp
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time


def xdg_dir(variable, default):
    # The XDG spec treats unset, empty and relative values as unset.
    value = os.environ.get(variable, '')
    return Path(value) if os.path.isabs(value) else default


ROOT = Path(__file__).resolve().parents[1] / 'desktop/quickshell'
# install.py refuses other XDG_CONFIG_HOME and XDG_DATA_HOME values.
CONFIG = Path.home() / '.config'
DATA = Path.home() / '.local/share'
STATE = xdg_dir('XDG_STATE_HOME', Path.home() / '.local/state') / 'dotfiles/quickshell'
DEST = CONFIG / 'quickshell'
UNIT = CONFIG / 'systemd/user/quickshell.service'
ACTIVATION = DATA / 'dbus-1/services/org.freedesktop.Notifications.service'
PATHS = [DEST, UNIT, ACTIVATION]
INTEGRATION = {'quickshell.service': UNIT, 'org.freedesktop.Notifications.service': ACTIVATION}
# Seconds a running shell gets to reload; it takes a fraction of one.
RELOAD_TIMEOUT = 10
# Docs, tests and leftovers stay in the repo.
SKIP = shutil.ignore_patterns('.git', '__pycache__', '*.pyc', '.qt', 'tests', '*.md', '.gitignore',
                              '.qmlformat.ini', '.qmlls.ini', '*.log', '*.bak', '*.before-*', '*~')


def ignore(tracked):
    """copytree callback: skips SKIP and, given the files git tracks, every untracked path."""
    keep = None if tracked is None else set(tracked).union(*(path.parents for path in tracked))

    def skipped(folder, names):
        skip = set(SKIP(folder, names))
        if keep is not None:
            skip.update(name for name in names if Path(folder, name) not in keep)
        return skip
    return skipped


def remove(path):
    if path.is_symlink() or path.is_file():
        path.unlink()
    elif path.is_dir():
        shutil.rmtree(path)


def same(new, old):
    if new.is_symlink() or old.is_symlink():
        return new.is_symlink() and old.is_symlink() and os.readlink(new) == os.readlink(old)
    return old.is_file() and new.stat().st_mode == old.stat().st_mode and filecmp.cmp(new, old, shallow=False)


def same_folder(new, old):
    """Whether the folder `old` holds exactly what `new` does."""
    if old.is_symlink() or not old.is_dir():
        return False
    entries = list(new.iterdir())
    return {entry.name for entry in entries} == {entry.name for entry in old.iterdir()} and all(
        (same_folder if entry.is_dir() and not entry.is_symlink() else same)(entry, old / entry.name)
        for entry in entries)


def update(source, destination):
    """Makes the folder `destination` hold what `source` does, in place: a running Quickshell
    watches its files and folders by inode, so a replaced one would take the watch with it."""
    if destination.is_symlink() or not destination.is_dir():
        remove(destination)
        shutil.copytree(source, destination, symlinks=True)
        return
    entries = sorted(source.iterdir())
    for entry in entries:
        target = destination / entry.name
        if entry.is_dir() and not entry.is_symlink():
            update(entry, target)
        elif not same(entry, target):
            if entry.is_symlink() or target.is_symlink() or not target.is_file():
                remove(target)
            shutil.copy2(entry, target, follow_symlinks=False)
    names = {entry.name for entry in entries}
    for old in list(destination.iterdir()):
        if old.name not in names:
            remove(old)


def staging_folder():
    """Next to DEST, so the two can be swapped."""
    return DEST.with_name(DEST.name + '.installing')


def watched(process):
    """Inodes of the files a process, given as its folder in /proc, watches; none once it is gone."""
    inodes = set()
    with contextlib.suppress(OSError):
        for info in (process / 'fdinfo').iterdir():
            with contextlib.suppress(OSError):  # closed meanwhile
                inodes.update(int(inode, 16) for inode in
                              re.findall(r'^inotify wd:\w+ ino:(\w+)', info.read_text(), re.MULTILINE))
    return inodes


def shells_watching(inodes):
    """Running Quickshells that watch one of these files, as folders in /proc."""
    shells = []
    for process in Path('/proc').glob('[0-9]*'):
        with contextlib.suppress(OSError):
            if (process / 'comm').read_text().strip() in ('quickshell', 'qs') and inodes & watched(process):
                shells.append(process)
    return shells


def load_failed(shell):
    """Whether its last reload ended in an error, by its own log. It then keeps the code it had."""
    log = subprocess.run(['quickshell', 'log', '--pid', shell.name, '--no-color'],
                         capture_output=True, text=True, check=False).stdout
    return re.findall('Configuration Loaded|Failed to load configuration', log)[-1:] == ['Failed to load configuration']


def put(staging):
    """Makes DEST hold what the folder `staging` does; `staging` goes.

    A running Quickshell reloads at the first write to a file it has loaded, and misses every
    write until that reload is done: file by file, it ends up with old and new ones mixed. So the
    whole folder is swapped in one step. The shell still watches the files of the old folder, by
    inode, but reads by path: a touch of an old one makes it reload, from the new folder."""
    names = [path.relative_to(staging) for path in staging.rglob('*') if path.is_file()]
    changed = [name for name in names if (DEST / name).is_file()
               and not filecmp.cmp(staging / name, DEST / name, shallow=False)]
    old = {(DEST / name).stat().st_ino for name in changed}
    shells = shells_watching(old)
    if not shells:
        update(staging, DEST)
        remove(staging)
        return

    def touch(folder):
        for name in changed:
            times = (folder / name).stat()
            os.utime(folder / name, ns=(times.st_atime_ns, times.st_mtime_ns))

    subprocess.run(['mv', '--exchange', '--no-target-directory', staging, DEST], check=True)
    touch(staging)
    # A reload ends with new watches, on the files now in DEST.
    end = time.monotonic() + RELOAD_TIMEOUT
    while (waiting := [shell for shell in shells if old & watched(shell)]) and time.monotonic() < end:
        time.sleep(0.05)
    # A shell already reloading during the swap has read old files: this makes it reload again.
    # Any other compares the content and does nothing.
    touch(DEST)
    remove(staging)
    if waiting:
        problem = f'did not reload in {RELOAD_TIMEOUT} seconds'
    elif not all(shell.exists() for shell in shells):
        # Gone, it watches nothing more: that is no reload.
        print('The running shell stopped while it reloaded. See: journalctl --user -u quickshell. '
              'If it is not back: systemctl --user restart quickshell')
        return
    elif any(load_failed(shell) for shell in shells):
        problem = 'could not load the new files'
    else:
        print(f'The running shell reloaded, from the files now in {DEST}.')
        return
    print(f'The running shell {problem}: it keeps its old code, but opens panels from the new files.\n'
          'See: journalctl --user -u quickshell. To start it from the new files: systemctl --user restart quickshell')


def snapshot():
    backup = STATE / 'installs' / datetime.datetime.now().strftime('%Y%m%d-%H%M%S-%f')
    backup.mkdir(parents=True)
    records = []
    for index, path in enumerate(PATHS):
        saved = backup / str(index)
        kind = 'missing'
        if path.is_symlink():
            kind = 'symlink'
            saved.symlink_to(os.readlink(path))
        elif path.is_dir():
            kind = 'directory'
            shutil.copytree(path, saved, symlinks=True)
        elif path.is_file():
            kind = 'file'
            shutil.copy2(path, saved)
        records.append({'path': str(path), 'kind': kind, 'saved': str(index)})
    (backup / 'manifest.json').write_text(json.dumps(records, indent=2) + '\n')
    return backup


def unfinished(backup):
    """In a snapshot while the install after it changes files; it stays when that one is killed."""
    return backup / 'unfinished'


def restore(backup):
    for record in json.loads((backup / 'manifest.json').read_text()):
        path, saved = Path(record['path']), backup / record['saved']
        if path not in PATHS:
            raise RuntimeError('Backup contains an unexpected path.')
        path.parent.mkdir(parents=True, exist_ok=True)
        if record['kind'] == 'directory':
            if path != DEST:
                update(saved, path)
            elif not same_folder(saved, DEST):
                staging = staging_folder()
                remove(staging)
                shutil.copytree(saved, staging, symlinks=True)
                put(staging)
            continue
        remove(path)
        if record['kind'] == 'symlink':
            path.symlink_to(os.readlink(saved))
        elif record['kind'] == 'file':
            shutil.copy2(saved, path)
    unfinished(backup).unlink(missing_ok=True)


def install(tracked=None):
    backup = snapshot()
    last = STATE / 'last-install'
    earlier = last.read_text() if last.exists() else None
    # After a killed install the folder can hold old and new files: its snapshot is the last whole
    # version, not this one.
    whole = Path(earlier.strip()) if earlier else backup
    if not unfinished(whole).exists():
        whole = backup
    staging = staging_folder()
    # Left by an interrupted run: keep it with this run's backup.
    stale = staging.exists() or staging.is_symlink()
    if stale:
        shutil.move(staging, backup / 'stale-staging')
    try:
        shutil.copytree(ROOT, staging, ignore=ignore(tracked))
        # Quickshell fills an empty .qmlls.ini with import paths for the QML language server,
        # or makes it a link to such a file. One already there stays.
        language_server = DEST / '.qmlls.ini'
        if os.path.lexists(language_server) and not DEST.is_symlink():
            shutil.copy2(language_server, staging, follow_symlinks=False)
        else:
            (staging / '.qmlls.ini').touch()
        if same_folder(staging, DEST) and all(
                same(staging / 'integration' / name, target) for name, target in INTEGRATION.items()):
            # The last snapshot stays the one to roll back to: this one has the same files.
            remove(staging)
            unfinished(whole).unlink(missing_ok=True)
            if not stale:
                remove(backup)
            print(f'{DEST} is up to date.')
            return
        # Before the first change: a run killed after it leaves the way back.
        unfinished(whole).touch()
        last.write_text(str(whole) + '\n')
        put(staging)
        for name, target in INTEGRATION.items():
            target.parent.mkdir(parents=True, exist_ok=True)
            # Replace a link itself: the snapshot holds the link, not what it points at.
            remove(target)
            shutil.copy2(DEST / 'integration' / name, target)
        unfinished(whole).unlink()
        print(f'Installed in {DEST}. Backup: {whole}')
    # Ctrl-C included: midway the folder holds old and new files.
    except BaseException:
        restore(whole)
        remove(staging)
        if earlier is None:
            last.unlink(missing_ok=True)
        else:
            last.write_text(earlier)
        raise
