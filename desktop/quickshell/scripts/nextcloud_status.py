#!/usr/bin/env python3
"""Print the Nextcloud client's sync state as JSON lines, read from its
CloudProviders D-Bus export. Follows the first synced folder.

D-Bus calls never block. Recent files are read only between "watch on" and
"watch off" lines on stdin, sent while a panel lists them. End of input exits."""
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
MENUS = 'org.gtk.Menus'
# "Folder/file.pdf (Downloaded, 23:32)"; the client cuts the path to 19 characters and "…".
RECENT = re.compile(r'^(.*) \(([^()]+), (\d{1,2}:\d{2})\)$')
# A call's result when the client took longer than TIMEOUT ms; it says nothing about its state.
SLOW = object()
TIMEOUT = 2000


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
        self.watching = False
        self.pending = 0
        # One reload waits on the client at a time; one asked for meanwhile runs after it.
        self.busy = False
        self.again = False
        self.recent = []
        self.paused = False
        # (account, menu groups) subscribed while watching: the client signals menu changes
        # only to subscribers.
        self.held = None
        self.buffer = b''
        self.last = None
        # The client owns its name before it exports its accounts, so reload on
        # any of its signals, not only when the name appears.
        bus.signal_subscribe(NAME, None, None, None, None, Gio.DBusSignalFlags.NONE,
                             lambda *_: self.schedule())
        Gio.bus_watch_name_on_connection(bus, NAME, Gio.BusNameWatcherFlags.NONE,
                                         self.appeared, self.vanished)

    def appeared(self, *_):
        self.running = True
        self.schedule()

    def vanished(self, *_):
        # Its subscriptions went with it.
        self.running = False
        self.held = None
        self.recent = []
        self.schedule()

    def read(self, fd, _condition):
        chunk = os.read(fd, 4096)
        if not chunk:
            self.loop.quit()
            return GLib.SOURCE_REMOVE
        *lines, self.buffer = (self.buffer + chunk).split(b'\n')
        for line in lines:
            if line.strip() in (b'watch on', b'watch off'):
                self.watch(line.strip() == b'watch on')
        return GLib.SOURCE_CONTINUE

    def watch(self, on):
        if on == self.watching:
            return
        self.watching = on
        if on:
            self.schedule(0)
        else:
            self.release()

    # Progress updates come in bursts; reload once after them.
    def schedule(self, delay=300):
        if self.pending:
            if delay:
                return
            GLib.source_remove(self.pending)
        self.pending = GLib.timeout_add(delay, self.reload)

    def call(self, path, interface, method, args, reply, done):
        """Calls the client; done gets the unpacked reply, None on an error, or SLOW."""
        def finished(bus, result):
            try:
                value = bus.call_finish(result).unpack()
            except GLib.Error as error:
                value = SLOW if error.matches(Gio.io_error_quark(), Gio.IOErrorEnum.TIMED_OUT) else None
            done(value)
        self.bus.call(NAME, path, interface, method, args,
                      GLib.VariantType(reply) if reply else None,
                      Gio.DBusCallFlags.NO_AUTO_START, TIMEOUT, None, finished)

    def reload(self):
        self.pending = 0
        if self.busy:
            self.again = True
            return GLib.SOURCE_REMOVE
        state = {'running': self.running, 'account': '', 'path': '', 'status': 0,
                 'details': '', 'paused': False, 'recent': []}
        if not self.running:
            self.emit(state)
            return GLib.SOURCE_REMOVE
        self.busy = True
        self.call(ROOT, 'org.freedesktop.DBus.ObjectManager', 'GetManagedObjects', None,
                  '(a{oa{sa{sv}}})', lambda reply: self.got_objects(state, reply))
        return GLib.SOURCE_REMOVE

    def got_objects(self, state, reply):
        if reply is SLOW:
            # Busy, not signed out: keep what was shown. Its next signal reloads.
            self.finish(None)
            return
        objects = reply[0] if reply else {}
        accounts = sorted(path for path, interfaces in objects.items() if ACCOUNT in interfaces)
        if not accounts:
            self.release()
            self.recent = []
            self.finish(state)
            return
        account = accounts[0]
        properties = objects[account][ACCOUNT]
        state.update(account=account, path=properties.get('Path', ''),
                     status=properties.get('Status', 0), details=properties.get('StatusDetails', ''))
        self.call(account, 'org.gtk.Actions', 'Describe', GLib.Variant('(s)', ('pause',)), '((bgav))',
                  lambda reply: self.got_paused(state, reply))

    def got_paused(self, state, reply):
        if reply is not SLOW:
            value = reply[0][2] if reply else []
            self.paused = bool(value and value[0])
        state['paused'] = self.paused
        if self.watching:
            self.read_recent(state)
        else:
            self.finish(state)

    # Start returns a menu group's contents and subscribes to it; End drops the subscription.
    def start(self, account, group, done):
        def got(reply):
            if reply is SLOW:
                # The client still subscribes us when it gets to the call; an End queued after it undoes that.
                self.end(account, [group])
            done({(g, menu): items for g, menu, items in reply[0]} if isinstance(reply, tuple) else None)
        self.call(account, MENUS, 'Start', GLib.Variant('(au)', ([group],)), '(a(uuaa{sv}))', got)

    def end(self, account, groups):
        if groups:
            self.call(account, MENUS, 'End', GLib.Variant('(au)', (groups,)), None, lambda _: None)

    def read_recent(self, state):
        """Reads the root menu, then the recent-files submenu it links to."""
        account = state['account']

        def got_root(menus):
            if menus is None:
                self.finish(state)
                return
            link = next((tuple(item[':submenu']) for items in menus.values()
                         for item in items if ':submenu' in item), None)
            if link is None or link[0] == 0:
                done([0], menus, link)
            else:
                self.start(account, link[0], lambda more: done([0, link[0]], more, link) if more is not None
                           else done([0], None, None))

        def done(groups, menus, link):
            self.hold(account, groups)
            if menus is not None:
                self.recent = recent_files(menus.get(link, []), state['path']) if link else []
            self.finish(state)

        self.start(account, 0, got_root)

    def hold(self, account, groups):
        """Keeps the groups just started while watching, then ends the ones held before."""
        previous, self.held = self.held, None
        if self.watching:
            self.held = (account, groups)
        else:
            self.end(account, groups)
        if previous:
            self.end(*previous)

    def release(self):
        if self.held:
            self.end(*self.held)
            self.held = None

    def finish(self, state):
        """Emits `state`, if any, and runs a reload asked for meanwhile."""
        if state is not None:
            state['recent'] = self.recent
            self.emit(state)
        self.busy = False
        if self.again:
            self.again = False
            self.schedule(0)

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
    watcher = Watcher(bus, loop)
    GLib.io_add_watch(sys.stdin.fileno(), GLib.PRIORITY_DEFAULT, GLib.IO_IN | GLib.IO_HUP, watcher.read)
    loop.run()
    return 0


if __name__ == '__main__':
    sys.exit(main())
