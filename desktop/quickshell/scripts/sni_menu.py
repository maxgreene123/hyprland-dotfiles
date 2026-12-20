#!/usr/bin/env python3
"""Pops the context menu of a StatusNotifierItem that exports no DBusMenu.

XEmbed icons proxied by xembedsniproxy have no Menu property, so the shell
cannot build a DBusMenu for them. Calling ContextMenu makes the proxy forward
a right click to the embedded window and the app pops its own menu.

That menu is an override-redirect X11 popup, and Hyprland sends pointer input
over such popups to the focused window, so the menu only takes clicks while an
XWayland window has focus. While it is open, the proxy's invisible container
window (WM_CLASS xembedsniproxy, built from install/pkgbuilds/xembed-sni-proxy-hyprland)
is focused and held with stay_focused, which also sends clicks outside the
menu to X so they close it. Without python-xlib or that build, the menu still
opens but needs the app's own window focused.
"""

import json
import os
import re
import signal
import subprocess
import sys
import time

IFACE = "org.kde.StatusNotifierItem"
CONTAINER_CLASS = "xembedsniproxy"
MENU_TYPES = (
    "_NET_WM_WINDOW_TYPE_POPUP_MENU",
    "_NET_WM_WINDOW_TYPE_DROPDOWN_MENU",
    "_NET_WM_WINDOW_TYPE_MENU",
)
MENU_WAIT = 1.5  # seconds for the app to map its menu
MENU_LIMIT = 60  # seconds before a forgotten menu is closed with Escape
# Seconds a tray item gets to answer; busctl waits 25 by default, so a frozen app
# ahead of the wanted one would stall the menu that long.
BUS_TIMEOUT = 1


def busctl(*args):
    return ["busctl", "--user", f"--timeout={BUS_TIMEOUT}", *args]


def run_json(argv):
    result = subprocess.run(argv, capture_output=True, text=True)
    if result.returncode != 0:
        return None
    return json.loads(result.stdout)


def get_property(service, path, interface, name):
    """A property's value, or None on an error or timeout.

    Properties.Get through `busctl call`: `busctl get-property` ignores --timeout.
    """
    payload = run_json(busctl("--json=short", "call", service, path,
                              "org.freedesktop.DBus.Properties", "Get", "ss", interface, name))
    return payload["data"][0]["data"] if payload else None


def registered_items():
    return get_property("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
                        "org.kde.StatusNotifierWatcher", "RegisteredStatusNotifierItems") or []


def item_property(service, path, name):
    return get_property(service, path, IFACE, name)


def item_id(service, path):
    return item_property(service, path, "Id")


def proxied(service):
    result = subprocess.run(busctl("status", service), capture_output=True, text=True)
    return "Comm=xembedsniproxy" in result.stdout.splitlines()


def hyprland_cursor():
    result = subprocess.run(["hyprctl", "cursorpos"], capture_output=True, text=True)
    if result.returncode != 0:
        return None
    parts = result.stdout.strip().split(",")
    if len(parts) != 2:
        return None
    try:
        return int(parts[0]), int(parts[1])
    except ValueError:
        return None


def hyprland_monitors():
    payload = run_json(["hyprctl", "-j", "monitors"])
    return payload or []


def hyprland_clients():
    payload = run_json(["hyprctl", "-j", "clients"])
    return payload or []


def dispatch(expression):
    subprocess.run(["hyprctl", "dispatch", expression], capture_output=True)


def set_prop(address, prop, value):
    # A missing address makes this a no-op, never a change to the focused window.
    dispatch(f'hl.dsp.window.set_prop({{ window = "address:{address}", prop = "{prop}", value = "{value}" }})')


def focus(address):
    """Focuses a window without warping the cursor to it."""
    option = run_json(["hyprctl", "-j", "getoption", "cursor:no_warps"]) or {}
    restore = "true" if option.get("bool") else "false"
    subprocess.run([
        "hyprctl", "eval",
        "hl.config({ cursor = { no_warps = true } }) "
        f'hl.dispatch(hl.dsp.focus({{ window = "address:{address}" }})) '
        f"hl.config({{ cursor = {{ no_warps = {restore} }} }})",
    ], capture_output=True)


def active_address():
    return (run_json(["hyprctl", "-j", "activewindow"]) or {}).get("address")


def xwayland_origins():
    """Maps each output name to its top left corner in X screen coordinates."""
    result = subprocess.run(["xrandr"], capture_output=True, text=True,
                            env={"DISPLAY": os.environ.get("DISPLAY", ":0"), "PATH": "/usr/bin"})
    origins = {}
    for line in result.stdout.splitlines():
        match = re.match(r"^(\S+) connected (?:primary )?(\d+)x(\d+)\+(\d+)\+(\d+)", line)
        if match:
            origins[match.group(1)] = (int(match.group(4)), int(match.group(5)))
    return origins


def cursor_position():
    """GTK places the menu in X screen coordinates, which differ from Hyprland's layout.

    Hyprland lays monitors out in logical pixels, while XWayland addresses them in
    physical pixels, so each point needs its monitor's scale and both origins applied.
    """
    cursor = hyprland_cursor()
    if cursor is None:
        return "0", "0"
    origins = xwayland_origins()
    for monitor in hyprland_monitors():
        width = monitor["width"] / monitor["scale"]
        height = monitor["height"] / monitor["scale"]
        if not (monitor["x"] <= cursor[0] < monitor["x"] + width):
            continue
        if not (monitor["y"] <= cursor[1] < monitor["y"] + height):
            continue
        origin = origins.get(monitor["name"], (monitor["x"], monitor["y"]))
        x = (cursor[0] - monitor["x"]) * monitor["scale"] + origin[0]
        y = (cursor[1] - monitor["y"]) * monitor["scale"] + origin[1]
        return str(round(x)), str(round(y))
    return str(cursor[0]), str(cursor[1])


def split_entry(entry):
    service, sep, rest = entry.partition("/")
    return service, (sep + rest) if sep else "/StatusNotifierItem"


class XMenus:
    """Finds and watches the app's menu and the proxy's container through Xlib."""

    def __init__(self):
        from Xlib import X, XK, display, error
        from Xlib.ext import xtest

        self.X, self.XK, self.error, self.xtest = X, XK, error, xtest
        self.display = display.Display(os.environ.get("DISPLAY", ":0"))
        self.root = self.display.screen().root
        self.type_atom = self.display.intern_atom("_NET_WM_WINDOW_TYPE")
        self.menu_atoms = {self.display.intern_atom(name) for name in MENU_TYPES}

    def window(self, wid):
        return self.display.create_resource_object("window", wid)

    def open_menus(self):
        """Returns the ids of the viewable override-redirect menu windows."""
        menus = set()
        for window in self.root.query_tree().children:
            try:
                attributes = window.get_attributes()
                if not attributes.override_redirect or attributes.map_state != self.X.IsViewable:
                    continue
                types = window.get_full_property(self.type_atom, self.X.AnyPropertyType)
            except self.error.XError:
                continue
            if types and self.menu_atoms.intersection(types.value):
                menus.add(window.id)
        return menus

    def viewable(self, wid):
        try:
            return self.window(wid).get_attributes().map_state == self.X.IsViewable
        except self.error.XError:
            return False

    def container(self, embedded):
        """Returns the container window that holds the embedded icon, if it is the patched one."""
        try:
            parent = self.window(embedded).query_tree().parent
            wm_class = parent.get_wm_class()
        except self.error.XError:
            return None
        return parent if wm_class and wm_class[1] == CONTAINER_CLASS else None

    def nudge(self, container):
        """Moves the container so the proxy's next move reaches Hyprland.

        Hyprland reassigns an unmanaged window's workspace only when it moves more
        than 2 px; clicking the same spot on another workspace would otherwise leave
        it on the old one, and focusing it would switch back there.
        """
        try:
            geometry = container.get_geometry()
            container.configure(x=geometry.x - 16, y=geometry.y - 16)
            self.display.sync()
        except self.error.XError:
            pass

    def escape(self):
        keycode = self.display.keysym_to_keycode(self.XK.string_to_keysym("Escape"))
        self.xtest.fake_input(self.display, self.X.KeyPress, keycode)
        self.xtest.fake_input(self.display, self.X.KeyRelease, keycode)
        self.display.sync()


def open_xmenus():
    try:
        return XMenus()
    except Exception:  # python-xlib missing or no X display
        return None


def container_address(cursor):
    """Returns the Hyprland address of the container nearest the click, on the active workspace."""
    active = run_json(["hyprctl", "-j", "activeworkspace"]) or {}
    if not active or active.get("hasfullscreen"):
        return None
    best = None
    for client in hyprland_clients():
        if client.get("class") != CONTAINER_CLASS:
            continue
        x, y = client["at"]
        width, height = client["size"]
        distance = abs(x + width / 2 - cursor[0]) + abs(y + height / 2 - cursor[1])
        if best is None or distance < best[0]:
            best = (distance, client)
    if best is None or best[1]["workspace"]["id"] != active.get("id"):
        return None
    return best[1]["address"]


def hold_focus(xmenus, menu, address):
    """Keeps the container focused until the menu closes."""
    set_prop(address, "no_focus", "0")
    set_prop(address, "stay_focused", "1")
    try:
        focus(address)
        deadline = time.monotonic() + MENU_LIMIT
        while xmenus.viewable(menu):
            if time.monotonic() > deadline:
                xmenus.escape()
                break
            time.sleep(0.1)
    finally:
        set_prop(address, "stay_focused", "unset")
        set_prop(address, "no_focus", "unset")


def restore_focus(before, previous, container):
    """Moves focus off the invisible container once the menu has closed.

    A window the menu opened gets it, since stay_focused kept it from taking
    focus; otherwise the window under the cursor, as if the mouse had moved;
    otherwise the window that had focus before the right click.
    """
    deadline = time.monotonic() + 0.5
    while time.monotonic() < deadline:
        new = [client for client in hyprland_clients()
               if client["address"] not in before and client.get("class") != CONTAINER_CLASS]
        if len(new) == 1 and new[0]["size"][0] > 0:
            focus(new[0]["address"])
            return
        time.sleep(0.1)

    cursor = hyprland_cursor()
    if cursor:
        # a warp to where the cursor already is runs Hyprland's focus-follows-mouse
        dispatch(f"hl.dsp.cursor.move({{ x = {cursor[0]}, y = {cursor[1]} }})")
    if active_address() != container or not previous:
        return
    active = (run_json(["hyprctl", "-j", "activeworkspace"]) or {}).get("id")
    for client in hyprland_clients():
        if client["address"] == previous and client["workspace"]["id"] == active:
            focus(previous)
            return


def main():
    if len(sys.argv) < 2:
        return 2
    wanted = sys.argv[1]
    if len(sys.argv) > 3:
        x, y = sys.argv[2], sys.argv[3]
    else:
        x, y = cursor_position()

    for entry in registered_items():
        service, path = split_entry(entry)
        if item_id(service, path) != wanted:
            continue

        xmenus = open_xmenus() if proxied(service) else None
        container = None
        if xmenus:
            embedded = item_property(service, path, "WindowId")
            container = xmenus.container(embedded) if embedded else None
        if container is None:
            xmenus = None
        else:
            xmenus.nudge(container)
            menus_before = xmenus.open_menus()
            clients_before = {client["address"] for client in hyprland_clients()}
            previous = active_address()

        subprocess.run(busctl("call", service, path, IFACE, "ContextMenu", "ii", x, y))
        if not xmenus:
            return 0

        menu = None
        deadline = time.monotonic() + MENU_WAIT
        while menu is None and time.monotonic() < deadline:
            time.sleep(0.05)
            menu = next(iter(xmenus.open_menus() - menus_before), None)
        cursor = hyprland_cursor()
        address = container_address(cursor) if menu and cursor else None
        if address:
            # windows open now, the menu included, are not ones the menu opened
            known = {client["address"] for client in hyprland_clients()}
            hold_focus(xmenus, menu, address)
            restore_focus(known | clients_before, previous, address)
        return 0
    return 1


def leave(signum, frame):
    sys.exit(1)  # runs hold_focus's cleanup


for caught in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
    signal.signal(caught, leave)

sys.exit(main())
