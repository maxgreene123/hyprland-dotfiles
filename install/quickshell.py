#!/usr/bin/env python3
"""Internal Quickshell installation and rollback support for install.py.

Never starts or stops services. A running shell reloads when its files change.
"""
import datetime
import filecmp
import json
import os
from pathlib import Path
import shutil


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
    """Makes the folder `destination` hold what `source` does.

    A running Quickshell watches its files and folders, and reloads when a file is written. So
    folders stay and changed files are written in place: a replaced folder takes the watches with
    it, and a file renamed into place is often missed. The shell would then keep its old code
    while panels it opens later load from the new files."""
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
            update(saved, path)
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
    staging = DEST.with_name(DEST.name + '.installing')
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
        update(staging, DEST)
        remove(staging)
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
