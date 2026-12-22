#!/usr/bin/env python3
"""Internal Quickshell installation and rollback support for install.py.

Never starts or stops services. A running shell reloads when its files change.
"""
import datetime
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


def restore(backup):
    for record in json.loads((backup / 'manifest.json').read_text()):
        path, saved = Path(record['path']), backup / record['saved']
        if path not in PATHS:
            raise RuntimeError('Backup contains an unexpected path.')
        remove(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        if record['kind'] == 'symlink':
            path.symlink_to(os.readlink(saved))
        elif record['kind'] == 'directory':
            shutil.copytree(saved, path, symlinks=True)
        elif record['kind'] == 'file':
            shutil.copy2(saved, path)


def install(tracked=None):
    backup = snapshot()
    staging = DEST.with_name(DEST.name + '.installing')
    # Left by an interrupted run: keep it with this run's backup.
    if staging.exists() or staging.is_symlink():
        shutil.move(staging, backup / 'stale-staging')
    try:
        shutil.copytree(ROOT, staging, ignore=ignore(tracked))
        remove(DEST)
        staging.rename(DEST)
        # Quickshell fills an empty .qmlls.ini with import paths for the QML language server.
        (DEST / '.qmlls.ini').touch()
        for name, target in [('quickshell.service', UNIT), ('org.freedesktop.Notifications.service', ACTIVATION)]:
            target.parent.mkdir(parents=True, exist_ok=True)
            # Replace a link itself: the snapshot holds the link, not what it points at.
            remove(target)
            shutil.copy2(DEST / 'integration' / name, target)
        (STATE / 'last-install').write_text(str(backup) + '\n')
        print(f'Installed in {DEST}. Backup: {backup}')
    # Ctrl-C included: between the remove and the rename there is no shell config.
    except BaseException:
        restore(backup)
        remove(staging)
        raise
