#!/usr/bin/env python3
"""Print the Nextcloud client's sync state as JSON lines, read from its
CloudProviders D-Bus export. Follows the first synced folder."""
import json
import os
import re
import sys

import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

NAME = 'com.nextcloudgmbh.Nextcloud'
ROOT = '/com/nextcloudgmbh/Nextcloud'
ACCOUNT = 'org.freedesktop.CloudProviders.Account'
# "Folder/file.pdf (Downloaded, 23:32)"; the client cuts the path to 19 characters and "…".
RECENT = re.compile(r'^(.*) \(([^()]+), (\d{1,2}:\d{2})\)$')


def recent_files(items, root):
    """Recent-files menu items, oldest first as the client lists them, to rows newest first:
    name, folder relative to `root`, full path, kind, time, and count. Deleted files have no
    path, so only the cut label names them; neighbours left identical by the cut merge."""
    root = os.path.normpath(root) if root else ''
    files = []
    for item in reversed(items):
        match = RECENT.match(item.get('label', ''))
        if not match:
            continue
        label, kind, time = match.groups()
        target = os.path.normpath(item['target']) if item.get('target') else ''
        if not target:
            relative = label.rstrip('/')
        elif root and target.startswith(root + '/'):
            relative = target[len(root) + 1:]
        else:
            relative = target
        folder, name = os.path.split(relative)
        row = {'name': name, 'folder': folder, 'path': target, 'kind': kind, 'time': time}
        if files and all(files[-1][key] == value for key, value in row.items()):
            files[-1]['count'] += 1
        else:
            files.append(dict(row, count=1))
    return files


class Watcher:
    def __init__(self, bus, loop):
        self.bus = bus
        self.loop = loop
        self.running = False
        self.pending = 0
        self.last = None
        # The client owns its name before it exports its accounts, so reload on
        # any of its signals, not only when the name appears.
        bus.signal_subscribe(NAME, None, None, None, None, Gio.DBusSignalFlags.NONE,
                             lambda *_: self.schedule())
        Gio.bus_watch_name_on_connection(bus, NAME, Gio.BusNameWatcherFlags.NONE,
                                         self.appeared, self.vanished)
        # The recent-files menu only signals subscribers; this catches what it misses.
        GLib.timeout_add_seconds(30, lambda: self.schedule() or True)

    def appeared(self, *_):
        self.running = True
        self.schedule()

    def vanished(self, *_):
        self.running = False
        self.schedule()

    # Progress updates come in bursts; reload once after them.
    def schedule(self):
        if not self.pending:
            self.pending = GLib.timeout_add(300, self.reload)

    def call(self, path, interface, method, args, reply):
        return self.bus.call_sync(NAME, path, interface, method, args,
                                  GLib.VariantType(reply) if reply else None,
                                  Gio.DBusCallFlags.NO_AUTO_START, 2000, None).unpack()

    def reload(self):
        self.pending = 0
        state = {'running': self.running, 'account': '', 'path': '', 'status': 0,
                 'details': '', 'paused': False, 'recent': []}
        if self.running:
            try:
                objects = self.call(ROOT, 'org.freedesktop.DBus.ObjectManager', 'GetManagedObjects',
                                    None, '(a{oa{sa{sv}}})')[0]
            except GLib.Error:
                objects = {}
            accounts = sorted(path for path, interfaces in objects.items() if ACCOUNT in interfaces)
            if accounts:
                path = accounts[0]
                properties = objects[path][ACCOUNT]
                state.update(account=path,
                             path=properties.get('Path', ''),
                             status=properties.get('Status', 0),
                             details=properties.get('StatusDetails', ''),
                             paused=self.paused(path),
                             recent=self.recent(path, properties.get('Path', '')))
        self.emit(state)
        return GLib.SOURCE_REMOVE

    def paused(self, path):
        try:
            _enabled, _signature, value = self.call(path, 'org.gtk.Actions', 'Describe',
                                                    GLib.Variant('(s)', ('pause',)), '((bgav))')[0]
        except GLib.Error:
            return False
        return bool(value and value[0])

    # Start returns a menu group's contents; End drops the subscription it opens.
    def menus(self, path, group):
        args = GLib.Variant('(au)', ([group],))
        reply = self.call(path, 'org.gtk.Menus', 'Start', args, '(a(uuaa{sv}))')[0]
        try:
            self.call(path, 'org.gtk.Menus', 'End', args, None)
        except GLib.Error:
            pass
        return {(group, menu): items for group, menu, items in reply}

    def recent(self, path, root):
        try:
            menus = self.menus(path, 0)
            link = next((tuple(item[':submenu']) for items in menus.values()
                         for item in items if ':submenu' in item), None)
            if link is None:
                return []
            if link[0] != 0:
                menus = self.menus(path, link[0])
        except GLib.Error:
            return []
        return recent_files(menus.get(link, []), root)

    def emit(self, state):
        line = json.dumps(state)
        if line == self.last:
            return
        self.last = line
        try:
            print(line, flush=True)
        except BrokenPipeError:
            self.loop.quit()


def main():
    loop = GLib.MainLoop()
    try:
        bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
    except GLib.Error as error:
        print(f'Cannot reach the session bus: {error.message}', file=sys.stderr)
        return 1
    Watcher(bus, loop)
    loop.run()
    return 0


if __name__ == '__main__':
    sys.exit(main())
