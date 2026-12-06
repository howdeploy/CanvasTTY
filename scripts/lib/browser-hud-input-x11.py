#!/usr/bin/env python3
"""Drive the isolated smoke window through X11 and XTEST."""

import ctypes as C
import json
import signal
import sys
import time


def main():
    window_id, dip_width, dip_height, events = json.load(sys.stdin)
    x11 = C.CDLL("libX11.so.6")
    xtest = C.CDLL("libXtst.so.6")
    display_type = C.c_void_p
    window_type = C.c_ulong
    int_pointer = C.POINTER(C.c_int)
    uint_pointer = C.POINTER(C.c_uint)
    window_pointer = C.POINTER(window_type)

    def bind(library, name, returns, *arguments):
        method = getattr(library, name)
        method.restype = returns
        method.argtypes = arguments
        return method

    open_display = bind(x11, "XOpenDisplay", display_type, C.c_char_p)
    close_display = bind(x11, "XCloseDisplay", C.c_int, display_type)
    default_root = bind(x11, "XDefaultRootWindow", window_type, display_type)
    focus = bind(x11, "XGetInputFocus", C.c_int, display_type, window_pointer, int_pointer)
    query_tree = bind(x11, "XQueryTree", C.c_int, display_type, window_type,
                      window_pointer, window_pointer, C.POINTER(window_pointer), uint_pointer)
    free = bind(x11, "XFree", C.c_int, C.c_void_p)
    geometry = bind(x11, "XGetGeometry", C.c_int, display_type, window_type, window_pointer,
                    int_pointer, int_pointer, uint_pointer, uint_pointer, uint_pointer, uint_pointer)
    translate = bind(x11, "XTranslateCoordinates", C.c_int, display_type, window_type, window_type,
                     C.c_int, C.c_int, int_pointer, int_pointer, window_pointer)
    query_pointer = bind(x11, "XQueryPointer", C.c_int, display_type, window_type, window_pointer,
                         window_pointer, int_pointer, int_pointer, int_pointer, int_pointer, uint_pointer)
    keysym = bind(x11, "XStringToKeysym", C.c_ulong, C.c_char_p)
    keycode = bind(x11, "XKeysymToKeycode", C.c_ubyte, display_type, C.c_ulong)
    sync = bind(x11, "XSync", C.c_int, display_type, C.c_int)
    motion = bind(xtest, "XTestFakeMotionEvent", C.c_int, display_type, C.c_int, C.c_int, C.c_int, C.c_ulong)
    button = bind(xtest, "XTestFakeButtonEvent", C.c_int, display_type, C.c_uint, C.c_int, C.c_ulong)
    key = bind(xtest, "XTestFakeKeyEvent", C.c_int, display_type, C.c_uint, C.c_int, C.c_ulong)
    display = open_display(None)
    if not display:
        raise RuntimeError("No X11 display available for the HUD smoke")
    query_extension = bind(xtest, "XTestQueryExtension", C.c_int, display_type,
                           int_pointer, int_pointer, int_pointer, int_pointer)

    def belongs_to(window, ancestor):
        while window > 1:
            if window == ancestor:
                return True
            root, parent, children, count = window_type(), window_type(), window_pointer(), C.c_uint()
            if not query_tree(display, window, C.byref(root), C.byref(parent), C.byref(children), C.byref(count)):
                return False
            if children:
                free(children)
            if parent.value in (0, window):
                return False
            window = parent.value
        return False

    def code(name):
        symbol = {"Tab": "Tab", "Enter": "Return", "Escape": "Escape", "a": "a", "Alt": "Alt_L",
                  "Control": "Control_L", "Shift": "Shift_L"}[name]
        result = keycode(display, keysym(symbol.encode("ascii")))
        if not result:
            raise RuntimeError(f"No X11 keycode for {symbol}")
        return result

    def require_target(px, py):
        # Walk through any window-manager frames to the actual client.
        parent = root
        child = window_type()
        local_x, local_y = C.c_int(), C.c_int()
        while parent != window_id:
            if not translate(display, root, parent, px, py,
                             C.byref(local_x), C.byref(local_y), C.byref(child)) or not child.value:
                raise RuntimeError("Pointer is outside the isolated X11 smoke window")
            parent = child.value

    # Raising from the signal handler could interrupt an input post before its
    # held state is recorded. Stop between events and acknowledge by exiting.
    cancelled = False

    def cancel(signum, frame):
        nonlocal cancelled
        cancelled = True

    signal.signal(signal.SIGTERM, cancel)
    held_keys = set()
    left_down = False
    try:
        window_id = int(window_id)
        root = default_root(display)
        found, revert = window_type(), C.c_int()
        extension = [C.c_int() for _ in range(4)]
        if not query_extension(display, *(C.byref(v) for v in extension)):
            raise RuntimeError("The isolated X11 display has no XTEST extension")
        x, y = C.c_int(), C.c_int()
        width, height, border, depth = C.c_uint(), C.c_uint(), C.c_uint(), C.c_uint()
        if not geometry(display, window_id, C.byref(found), C.byref(x), C.byref(y),
                        C.byref(width), C.byref(height), C.byref(border), C.byref(depth)):
            raise RuntimeError("Could not read the isolated X11 window")
        translate(display, window_id, root, 0, 0, C.byref(x), C.byref(y), C.byref(found))
        for event in events:
            if cancelled:
                raise RuntimeError("X11 HUD input cancelled")
            focus(display, C.byref(found), C.byref(revert))
            if not belongs_to(found.value, window_id):
                raise RuntimeError("Focus is outside the isolated X11 smoke window")
            op = event["type"]
            if op in ("move", "down", "up", "wheel"):
                px = x.value + round(event["x"] * width.value / dip_width)
                py = y.value + round(event["y"] * height.value / dip_height)
                require_target(px, py)
                motion(display, -1, px, py, 0)
                sync(display, 0)
                # Another window can appear between the preflight and motion.
                child = window_type()
                coords = [C.c_int() for _ in range(4)]
                mask = C.c_uint()
                if not query_pointer(display, root, C.byref(found), C.byref(child),
                                     *(C.byref(v) for v in coords), C.byref(mask)):
                    raise RuntimeError("Could not locate the X11 pointer")
                require_target(coords[0].value, coords[1].value)
            if op == "down" or op == "up":
                button(display, 1, op == "down", 0)
                left_down = op == "down"
            elif op == "wheel":
                ticks = 5 if event["value"] < 0 else 4
                button(display, ticks, 1, 0)
                button(display, ticks, 0, 0)
            elif op == "key":
                key(display, code(event["key"]), 1, 0)
                key(display, code(event["key"]), 0, 0)
            elif op in ("keyDown", "keyUp"):
                vk = code(event["key"])
                key(display, vk, op == "keyDown", 0)
                if op == "keyDown":
                    held_keys.add(vk)
                else:
                    held_keys.discard(vk)
            sync(display, 0)
            time.sleep(0.025)
    finally:
        if left_down:
            button(display, 1, 0, 0)
        for vk in held_keys:
            key(display, vk, 0, 0)
        sync(display, 0)
        close_display(display)


try:
    main()
except (OSError, RuntimeError, KeyError, ValueError) as error:
    sys.exit(str(error))
