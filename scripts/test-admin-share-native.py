#!/usr/bin/env python3
"""Capture synthetic Admin verification with the matching Linux accessibility trees.

Run only from test-share-admin.py, which supplies isolated Auth, Share, D-Bus,
credentials, configuration and a private X display.
"""
import argparse
import ctypes
import json
import os
from pathlib import Path
import subprocess
import time
import urllib.parse

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--admin", type=Path, required=True)
parser.add_argument("--evidence", type=Path, required=True)
parser.add_argument("--state", type=Path, required=True)
args = parser.parse_args()
state = args.state.resolve()
config = Path(os.environ.get("LINCHPIN_ADMIN_SHARE_CONFIG", "")).resolve()
config_home = Path(os.environ.get("XDG_CONFIG_HOME", "")).resolve()
if not (state / "owned-admin-share-rehearsal").is_file() or not config.is_relative_to(state) or not config_home.is_relative_to(state):
    raise SystemExit("Refusing state not created by the synthetic rehearsal")
settings = json.loads(config.read_text())
for key in ("auth_origin", "share_management_origin"):
    origin = urllib.parse.urlsplit(settings[key])
    if origin.scheme != "https" or origin.hostname != "auth.localhost":
        raise SystemExit("Refusing a non-synthetic service origin")
args.evidence.mkdir(parents=True, exist_ok=True)


def wait(check, seconds=30):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            result = check()
            if result:
                return result
        except (GLib.Error, OSError):
            pass
        time.sleep(0.1)
    raise RuntimeError("Native Admin acceptance timed out")


def walk(node, depth=0):
    if depth > 24:
        return
    yield depth, node
    try:
        for index in range(node.get_child_count()):
            child = node.get_child_at_index(index)
            if child is not None:
                yield from walk(child, depth + 1)
    except GLib.Error:
        return


def application():
    for _, node in walk(Atspi.get_desktop(0)):
        if node.get_role() == Atspi.Role.APPLICATION and node.get_name() == "linchpin-admin" and node.get_child_count():
            return node
    return None


def named(window, label):
    for _, node in walk(window):
        if node.get_name() == label and node.get_n_actions() and node.get_state_set().contains(Atspi.StateType.SHOWING):
            return node
    return None


def has(window, text):
    return any(text in (node.get_name() or "") for _, node in walk(window))


def activate(window, label):
    node = wait(lambda: named(window, label))
    if not node.get_component_iface().grab_focus():
        raise RuntimeError("Could not focus " + label)
    wait(lambda: node.get_state_set().contains(Atspi.StateType.FOCUSED))
    if not Atspi.generate_keyboard_event(0xff0d, "", Atspi.KeySynthType.SYM):
        raise RuntimeError("Could not activate " + label)


def resize(width, height):
    x = ctypes.CDLL("libX11.so.6")
    x.XOpenDisplay.restype = ctypes.c_void_p
    display = x.XOpenDisplay(None)
    if not display:
        raise RuntimeError("Private X display is unavailable")
    x.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
    x.XDefaultRootWindow.restype = ctypes.c_ulong
    root = x.XDefaultRootWindow(display)
    root_ret, parent, count = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_uint()
    children = ctypes.POINTER(ctypes.c_ulong)()
    x.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.POINTER(ctypes.c_ulong)), ctypes.POINTER(ctypes.c_uint)]
    x.XQueryTree(display, root, ctypes.byref(root_ret), ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count))
    x.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
    handle = None
    for index in range(count.value):
        name = ctypes.c_char_p()
        if x.XFetchName(display, children[index], ctypes.byref(name)) and name.value and b"Linchpin Admin" in name.value:
            handle = children[index]
            break
    if handle is None:
        raise RuntimeError("Native Admin window was not found")
    x.XSetInputFocus.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
    x.XResizeWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_uint, ctypes.c_uint]
    x.XFlush.argtypes = [ctypes.c_void_p]
    x.XSetInputFocus(display, handle, 2, 0)
    x.XResizeWindow(display, handle, width, height)
    x.XFlush(display)


def capture(window, tag):
    lines = []
    for depth, node in walk(window):
        try:
            focused = " [focused]" if node.get_state_set().contains(Atspi.StateType.FOCUSED) else ""
            lines.append("  " * depth + node.get_role_name() + ": " + (node.get_name() or "") + focused)
        except GLib.Error:
            pass
    (args.evidence / (tag + ".a11y.txt")).write_text("\n".join(lines) + "\n")
    frame = next(node for _, node in walk(window) if node.get_role() == Atspi.Role.FRAME)
    bounds = frame.get_component_iface().get_extents(Atspi.CoordType.SCREEN)
    display = os.environ["DISPLAY"] + "+" + str(bounds.x) + "," + str(bounds.y)
    size = str(bounds.width) + "x" + str(bounds.height)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "x11grab", "-video_size", size, "-i", display, "-frames:v", "1", str(args.evidence / (tag + ".png"))], check=True, timeout=15)


Atspi.init()
for setting in ("IsEnabled", "ScreenReaderEnabled"):
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set", "org.a11y.Status", setting, "<true>"], check=True, capture_output=True)

for tag, width, height, scheme, scale in (("wide-light", 1320, 820, "default", "1.0"), ("narrow-dark-large", 390, 650, "prefer-dark", "1.5")):
    subprocess.run(["gsettings", "set", "org.gnome.desktop.interface", "color-scheme", scheme], check=True)
    subprocess.run(["gsettings", "set", "org.gnome.desktop.interface", "text-scaling-factor", scale], check=True)
    with subprocess.Popen([str(args.admin)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as app:
        try:
            window = wait(application)
            resize(width, height)
            wait(lambda: has(window, "Set up your firm"))
            if not named(window, "Secure sharing"):
                activate(window, "Navigate")
            activate(window, "Secure sharing")
            wait(lambda: named(window, "Run synthetic Share check"))
            capture(window, tag + "-ready")
            activate(window, "Run synthetic Share check")
            wait(lambda: has(window, "The test share was received and checked."))
            wait(lambda: (node := named(window, "Run synthetic Share check")) and node.get_state_set().contains(Atspi.StateType.FOCUSED))
            capture(window, tag + "-verified")
        finally:
            app.terminate()
            app.wait(timeout=10)

print("PASS: native Admin synthetic verification, keyboard activation and paired AT-SPI captures")
