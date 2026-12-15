#!/usr/bin/env python3
"""Starts a Cisco Secure Client connection from the tray menu.

The university gateway signs in through a browser that only Cisco's own window
can open, so the command-line client cannot connect. This focuses Cisco's
window and presses Enter in its "Connect to" field, as a click on Connect would.
"""

import json
import os
import subprocess
import sys
import time

from Xlib import X, XK, display, error
from Xlib.ext import xtest

CLASS = "Com.cisco.secureclient.gui"
TITLE = "Cisco Secure Client"


def main_window():
    result = subprocess.run(["hyprctl", "-j", "clients"], capture_output=True, text=True)
    if result.returncode != 0:
        return None
    for client in json.loads(result.stdout):
        if client.get("class") == CLASS and client.get("title", "").startswith(TITLE):
            return client["address"]
    return None


def active_address():
    result = subprocess.run(["hyprctl", "-j", "activewindow"], capture_output=True, text=True)
    return json.loads(result.stdout).get("address") if result.returncode == 0 else None


def x_window(xdisplay):
    """Returns Cisco's main X window."""
    for window in xdisplay.screen().root.query_tree().children:
        try:
            wm_class = window.get_wm_class()
            name = window.get_wm_name() or ""
        except error.XError:
            continue
        if wm_class and wm_class[1] == CLASS and name.startswith(TITLE):
            return window
    return None


def holds_focus(xdisplay, window):
    focus = xdisplay.get_input_focus().focus
    while focus not in (None, X.NONE, X.PointerRoot) and hasattr(focus, "id"):
        if focus.id == window.id:
            return True
        try:
            focus = focus.query_tree().parent
        except error.XError:
            return False
        if focus.id == xdisplay.screen().root.id:
            return False
    return False


def main():
    address = main_window()
    if not address:
        return 1
    subprocess.run(["hyprctl", "dispatch", f'hl.dsp.focus({{ window = "address:{address}" }})'], capture_output=True)

    xdisplay = display.Display(os.environ.get("DISPLAY", ":0"))
    window = x_window(xdisplay)
    if window is None:
        return 1
    deadline = time.monotonic() + 2
    while not (active_address() == address and holds_focus(xdisplay, window)):
        if time.monotonic() > deadline:
            return 1  # never press Enter into another window
        time.sleep(0.05)

    keycode = xdisplay.keysym_to_keycode(XK.string_to_keysym("Return"))
    xtest.fake_input(xdisplay, X.KeyPress, keycode)
    xtest.fake_input(xdisplay, X.KeyRelease, keycode)
    xdisplay.sync()
    return 0


sys.exit(main())
