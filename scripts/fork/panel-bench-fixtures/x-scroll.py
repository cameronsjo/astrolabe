# FORK(panel-bench): real wheel events over a place in the app's window, on the bench's private
# X display (XTest). Run by scripts/fork/panel-bench through uv, which brings python-xlib.
#
#   x-scroll.py <x> <y> <seconds> <notches per second>
#
# x and y are fractions of the window, or px when above 1. Down for two seconds, up for two, and
# so on; up first when the rate is below 0. Prints "ready <x> <y> <width> <height>" once the pointer is there, and
# "sent <notches> <seconds>" at the end.
import sys
import time

from Xlib import X, display
from Xlib.ext import xtest

d = display.Display()
root = d.screen().root


def find(w):
    if w.get_wm_name() == "Herdr":
        return w
    for c in w.query_tree().children:
        r = find(c)
        if r:
            return r
    return None


win = find(root)
if win is None:
    sys.exit("x-scroll: no Herdr window on this display")
size = win.get_geometry()
pos = win.translate_coords(root, 0, 0)
x, y, seconds, rate = (float(a) for a in sys.argv[1:5])
x = -pos.x + (x if x > 1 else x * size.width)
y = -pos.y + (y if y > 1 else y * size.height)
for nudge in (3, 0):
    xtest.fake_input(d, X.MotionNotify, x=int(x + nudge), y=int(y))
    d.sync()
    time.sleep(0.05)
print("ready", int(x), int(y), size.width, size.height, flush=True)
first, then, rate = (5, 4, rate) if rate > 0 else (4, 5, -rate)
began, sent = time.monotonic(), 0
while (t := time.monotonic() - began) < seconds:
    button = first if int(t / 2) % 2 == 0 else then
    xtest.fake_input(d, X.ButtonPress, button)
    xtest.fake_input(d, X.ButtonRelease, button)
    d.sync()
    sent += 1
    time.sleep(max(0, began + sent / rate - time.monotonic()))
print("sent", sent, round(seconds, 2), flush=True)
