#!/usr/bin/env python3
"""System metrics and Wi-Fi state for Quickshell as JSON lines, and the default-app launcher.

hyprland-settings owns Wi-Fi connections and default apps; the bridge only reads iwd and
switches the Wi-Fi device on or off for the Control Center. Hyprland keybinds call --launch-role.
"""
import argparse
import json
import os
from pathlib import Path
import sys

import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

# Keep bar telemetry lightweight; iwd signals give immediate Wi-Fi updates.
STATS_INTERVAL_SECONDS = 5
WIFI_RECONCILE_SECONDS = 60
IWD = 'net.connman.iwd'

ROLES = {
    'browser': ['x-scheme-handler/http', 'x-scheme-handler/https', 'text/html', 'application/xhtml+xml'],
    'email': ['x-scheme-handler/mailto'],
    'files': ['inode/directory'],
    'pdf': ['application/pdf'],
    'editor': ['text/plain'],
}


def launch_role(role):
    app = Gio.AppInfo.get_default_for_type(ROLES[role][0], False)
    if not app:
        raise ValueError('No default application selected for ' + role)
    command = ['uwsm', 'app', '--', app.get_id()]
    if role == 'files':
        command.append(str(Path.home()))
    os.execvp(command[0], command)


def sysfs_int(path):
    """A non-negative integer from sysfs, or None when missing or malformed."""
    try:
        value = int(path.read_text())
    except (OSError, ValueError):
        return None
    return value if value >= 0 else None


def gpu_stats(drm_root=Path('/sys/class/drm')):
    """Telemetry for the boot GPU, else the first card with a usage reading.

    Fields are None when unreadable; the record is None when every field is.
    VRAM is in bytes, temperature in °C, power in W.
    """
    cards = []
    for card in sorted(drm_root.glob('card[0-9]*')):
        if not card.name[4:].isdigit():
            continue
        device = card / 'device'
        usage = sysfs_int(device / 'gpu_busy_percent')
        if usage is not None and usage > 100:
            usage = None
        cards.append((sysfs_int(device / 'boot_vga') == 1, usage is not None, device, usage))
    if not cards:
        return None
    _, _, device, usage = max(cards, key=lambda item: item[:2])

    def hwmon(name):
        for path in sorted(device.glob('hwmon/hwmon*')):
            value = sysfs_int(path / name)
            if value is not None:
                return value
        return None

    temperature = hwmon('temp1_input')
    # Microwatts; some amdgpu generations only expose the instantaneous reading.
    power = hwmon('power1_average')
    if power is None:
        power = hwmon('power1_input')
    record = {
        'usage': usage,
        'temperature': None if temperature is None else round(temperature / 1000),
        'vramUsed': sysfs_int(device / 'mem_info_vram_used'),
        'vramTotal': sysfs_int(device / 'mem_info_vram_total'),
        'power': None if power is None else round(power / 1000000),
    }
    return record if any(value is not None for value in record.values()) else None


# CPU hwmon drivers, best first, and package readings: Tdie where AMD offsets Tctl, else
# Tctl, else Intel's package.
CPU_SENSORS = ('k10temp', 'zenpower', 'coretemp', 'k8temp', 'cpu_thermal')
CPU_LABELS = ('Tdie', 'Tctl', 'Package id 0')
# Bridge.cpu_input before the first scan; None after one finds no sensor.
UNSCANNED = object()


def cpu_sensor(hwmon_root=Path('/sys/class/hwmon')):
    """The temp*_input of the CPU package sensor, or None.

    Found by driver name, since hwmon numbers change between boots: a labelled package
    reading, else the driver's first.
    """
    found = []
    for hwmon in hwmon_root.glob('hwmon*'):
        try:
            name = (hwmon / 'name').read_text().strip()
        except OSError:
            continue
        if name in CPU_SENSORS:
            found.append((CPU_SENSORS.index(name), str(hwmon.resolve()), hwmon))
    for *_, hwmon in sorted(found):
        inputs = sorted(hwmon.glob('temp*_input'),
                        key=lambda path: int(path.name[4:-6]) if path.name[4:-6].isdigit() else 0)
        labels = {}
        for path in inputs:
            try:
                labels.setdefault(path.with_name(path.name[:-6] + '_label').read_text().strip(), path)
            except OSError:
                pass
        best = next((labels[label] for label in CPU_LABELS if label in labels), None)
        if best or inputs:
            return best or inputs[0]
    return None


WIFI_OFF = {'available': False, 'powered': False, 'state': 'off', 'network': None}


def wifi_summary(objects):
    """(device path, record) for the first station-mode iwd device in GetManagedObjects.

    The record is WIFI_OFF when iwd has no device.
    """
    devices = sorted((path, interfaces) for path, interfaces in objects.items() if IWD + '.Device' in interfaces)
    if not devices:
        return None, dict(WIFI_OFF)
    path, interfaces = next((d for d in devices if d[1][IWD + '.Device'].get('Mode', 'station') == 'station'), devices[0])
    powered = bool(interfaces[IWD + '.Device'].get('Powered', False))
    # iwd drops the Station interface while the device is off.
    station = interfaces.get(IWD + '.Station', {})
    network = objects.get(station.get('ConnectedNetwork', ''), {}).get(IWD + '.Network', {}).get('Name')
    return path, {'available': True, 'powered': powered,
                  'state': station.get('State', 'disconnected') if powered else 'off',
                  'network': network if powered else None}


class Wifi:
    """Read-only iwd state plus device power. No agent, and iwd is never started."""

    def __init__(self, emit, bus=None):
        self.emit = emit
        self.bus = bus or Gio.bus_get_sync(Gio.BusType.SYSTEM, None)
        self.device = None
        self.record = None
        self.source = 0
        # Any iwd signal, and iwd starting or stopping, triggers one coalesced re-read.
        self.bus.signal_subscribe(IWD, None, None, None, None, Gio.DBusSignalFlags.NONE, self.changed)
        self.bus.signal_subscribe('org.freedesktop.DBus', 'org.freedesktop.DBus', 'NameOwnerChanged',
            '/org/freedesktop/DBus', IWD, Gio.DBusSignalFlags.NONE, self.changed)
        self.refresh()

    def changed(self, *args):
        if not self.source:
            self.source = GLib.timeout_add(350, self.coalesced)

    def coalesced(self):
        self.source = 0
        self.refresh()
        return GLib.SOURCE_REMOVE

    def refresh(self, then=None):
        """Re-reads iwd; `then` runs after the event, if any."""
        self.bus.call(IWD, '/', 'org.freedesktop.DBus.ObjectManager', 'GetManagedObjects', None,
            GLib.VariantType.new('(a{oa{sa{sv}}})'), Gio.DBusCallFlags.NO_AUTO_START, 4000, None,
            self.refreshed, then)

    def refreshed(self, bus, result, then=None):
        try:
            objects = bus.call_finish(result).unpack()[0]
        except GLib.Error:
            # Not running, or not installed.
            objects = {}
        self.device, record = wifi_summary(objects)
        if record != self.record:
            self.record = record
            self.emit('wifi', record)
        if then:
            then()

    def set_power(self, enabled, done):
        if not isinstance(enabled, bool):
            raise ValueError('enabled must be true or false.')
        if not self.device:
            raise ValueError('No Wi-Fi device.')

        def finished(bus, result, data):
            try:
                bus.call_finish(result)
                error = None
            except GLib.Error as failure:
                error = failure.message
            # The new state goes out before the reply, which ends the shell's wait.
            self.refresh(lambda: done(error))

        self.bus.call(IWD, self.device, 'org.freedesktop.DBus.Properties', 'Set',
            GLib.Variant('(ssv)', (IWD + '.Device', 'Powered', GLib.Variant('b', enabled))), None,
            Gio.DBusCallFlags.NO_AUTO_START, 15000, None, finished, None)


class Bridge:
    def __init__(self):
        self.previous_cpu = None
        self.cpu_input = UNSCANNED
        self.buffer = b''
        self.wifi = None
        self.loop = GLib.MainLoop()
        try:
            self.wifi = Wifi(self.event)
        except GLib.Error:
            self.event('wifi', dict(WIFI_OFF))
        GLib.io_add_watch(sys.stdin.fileno(), GLib.IO_IN | GLib.IO_HUP, self.read)
        GLib.timeout_add_seconds(STATS_INTERVAL_SECONDS, self.stats)
        GLib.timeout_add_seconds(WIFI_RECONCILE_SECONDS, self.refresh_wifi)
        self.stats()
        self.event('ready', {})

    @staticmethod
    def output(message):
        print(json.dumps(message, ensure_ascii=False), flush=True)

    def event(self, name, data):
        self.output({'event': name, 'data': data})

    def reply(self, request, result=None, error=None):
        self.output({'id': request.get('id'), 'ok': error is None, 'result': result, 'error': error})

    def read(self, fd, condition):
        # One JSON request per line. End of input means Quickshell is gone, so exit with it.
        chunk = os.read(fd, 65536)
        if not chunk:
            self.loop.quit()
            return False
        self.buffer += chunk
        while b'\n' in self.buffer:
            line, self.buffer = self.buffer.split(b'\n', 1)
            request = {}
            try:
                packet = json.loads(line)
                if not isinstance(packet, dict):
                    raise ValueError('Request must be a JSON object.')
                request = packet
                self.handle(request)
            except Exception as error:
                self.reply(request, error=str(error))
        return True

    def handle(self, request):
        op = request.get('op')
        if op != 'wifi.power':
            raise ValueError('Unsupported operation: ' + str(op))
        if not self.wifi:
            raise ValueError('The system bus is unavailable.')
        self.wifi.set_power(request.get('enabled'), lambda error: self.reply(request, error=error))

    def refresh_wifi(self):
        # Catches anything a missed signal left stale.
        if self.wifi:
            self.wifi.changed()
        return True

    def stats(self):
        try:
            cpu = [int(n) for n in Path('/proc/stat').read_text().splitlines()[0].split()[1:9]]
            current = (sum(cpu), cpu[3] + cpu[4])
            usage = 0
            if self.previous_cpu:
                total = current[0] - self.previous_cpu[0]
                usage = 100 * (1 - (current[1] - self.previous_cpu[1]) / total) if total > 0 else 0
            self.previous_cpu = current
            mem = {line.split(':')[0]: int(line.split()[1]) for line in Path('/proc/meminfo').read_text().splitlines()}
            # An unreadable sensor is None; raising here would drop the bar's memory reading too.
            if self.cpu_input is UNSCANNED:
                self.cpu_input = cpu_sensor()
            value = sysfs_int(self.cpu_input) if self.cpu_input else None
            if value is None and self.cpu_input:
                # Gone, as after a driver reload: look again next time.
                self.cpu_input = UNSCANNED
            temperature = None if value is None else round(value / 1000)
            self.event('stats', {'cpu': round(usage), 'memory': round(100 * (1 - mem['MemAvailable'] / mem['MemTotal'])),
                'gpu': gpu_stats(), 'temperature': temperature})
        except (OSError, ValueError, KeyError):
            pass
        return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--launch-role', choices=ROLES)
    args = parser.parse_args()
    if args.launch_role:
        launch_role(args.launch_role)
    else:
        Bridge().loop.run()

if __name__ == '__main__':
    main()
