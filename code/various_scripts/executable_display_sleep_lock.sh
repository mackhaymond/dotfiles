#!/bin/sh
# Sleep the displays now; the machine's immediate screen-lock policy locks
# the session with them. Bound to hyper+fn-s in skhd (2026-08-31, Mack's ask).
#
# This must ALWAYS work — including while an agent holds a display-awake
# assertion (the cua v2 spec's caffeinate -d during active GUI runs): forced
# sleep overrides idle-sleep assertions. The v2 assertion PASSED that canary
# on 2026-09-01 and is enabled.
#
# The wait is load-bearing: the bind fires on key-DOWN, and any key-up that
# lands after the display sleeps re-wakes it (macOS counts it as HID activity,
# AppleHIDTransportHIDDevice ActivityTickle in `pmset -g log`). With Awake
# holding, the Mac then stays lit; without it, the Apple Watch auto-unlocks the
# lit lock screen. Measured 2026-09-01.
#
# 2026-12-08: the old wait ("sleep once HID input has been quiet for 0.15s")
# was wrong. A held chord sends no events, so with hyper+fn still down the
# input read as quiet and the display slept under his fingers; letting go
# woke it. Now: wait until every key AND modifier is physically up (the
# key-up, in effect), then for 0.15s of quiet to catch stragglers, then sleep.
# Capped at 4s so a stuck key can't make the bind a no-op.
#
# `display_sleep_lock.sh --dry-run` prints what it would wait for and when it
# would sleep, without sleeping.
exec /usr/bin/python3 - "$@" <<'PY'
import ctypes
import ctypes.util
import subprocess
import sys
import time

dry = "--dry-run" in sys.argv[1:]
cg = ctypes.CDLL(ctypes.util.find_library("CoreGraphics"))
cg.CGEventSourceSecondsSinceLastEventType.restype = ctypes.c_double
cg.CGEventSourceSecondsSinceLastEventType.argtypes = [ctypes.c_int, ctypes.c_uint32]
cg.CGEventSourceFlagsState.restype = ctypes.c_uint64
cg.CGEventSourceFlagsState.argtypes = [ctypes.c_int]
cg.CGEventSourceKeyState.restype = ctypes.c_bool
cg.CGEventSourceKeyState.argtypes = [ctypes.c_int, ctypes.c_uint16]

HID_STATE, ANY_EVENT = 1, 0xFFFFFFFF
# shift, control, option, command, fn. Not caps lock (0x10000): Karabiner
# owns that key, and its lock flag is a toggle, not a held key.
HELD_MODS = 0x20000 | 0x40000 | 0x80000 | 0x100000 | 0x800000
QUIET, POLL, CAP = 0.15, 0.02, 4.0


def held():
    mods = cg.CGEventSourceFlagsState(HID_STATE) & HELD_MODS
    keys = [k for k in range(128) if cg.CGEventSourceKeyState(HID_STATE, k)]
    return mods, keys


start = time.time()
deadline = start + CAP
released_at = None
while time.time() < deadline:
    mods, keys = held()
    if mods or keys:
        released_at = None
        if dry:
            print(f"{time.time() - start:5.2f}s held mods=0x{mods:x} keys={keys}")
    else:
        released_at = released_at or time.time()
        quiet = cg.CGEventSourceSecondsSinceLastEventType(HID_STATE, ANY_EVENT)
        if quiet >= QUIET and time.time() - released_at >= 0.05:
            break
    time.sleep(POLL)

why = "released" if time.time() < deadline else "cap hit, keys still held"
if dry:
    print(f"{time.time() - start:5.2f}s would sleep now ({why})")
else:
    subprocess.run(["pmset", "displaysleepnow"])
PY
