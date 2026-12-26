#!/usr/bin/env python3
"""Real X11 input for UI tests on the private desktop.
usage: DISPLAY=:77 xinput.py move X Y | rel DX DY | click X Y | drag X1 Y1 X2 Y2 | wheel X Y N | key NAME.. | down NAME | up NAME | list | focus TITLE | close TITLE"""
import ctypes as C, os, sys, time
if os.environ.get("DISPLAY") != ":77":
    sys.exit("refusing to send input outside the private test desktop :77")
X = C.CDLL("libX11.so.6"); T = C.CDLL("libXtst.so.6")
X.XOpenDisplay.restype = C.c_void_p
X.XStringToKeysym.restype = C.c_ulong
X.XDefaultRootWindow.restype = C.c_ulong
X.XInternAtom.restype = C.c_ulong
d = C.c_void_p(X.XOpenDisplay(None)); root = X.XDefaultRootWindow(d)
def move(x, y): T.XTestFakeMotionEvent(d, 0, int(x), int(y), 0); X.XSync(d, 0)
def button(b, on): T.XTestFakeButtonEvent(d, b, on, 0); X.XSync(d, 0)
def key(k, on):
    code = X.XKeysymToKeycode(d, C.c_ulong(X.XStringToKeysym(k.encode())))
    if not code: sys.exit("unknown key " + k)
    T.XTestFakeKeyEvent(d, code, on, 0); X.XSync(d, 0)
def windows():
    r = C.c_ulong(); p = C.c_ulong(); ch = C.POINTER(C.c_ulong)(); n = C.c_uint()
    X.XQueryTree(d, C.c_ulong(root), C.byref(r), C.byref(p), C.byref(ch), C.byref(n))
    for i in range(n.value):
        name = C.c_char_p(); X.XFetchName(d, C.c_ulong(ch[i]), C.byref(name))
        if name.value: yield ch[i], name.value.decode(errors="replace")
def find(title):
    all = list(windows())
    for match in (lambda n: n == title, lambda n: title in n):
        for w, n in all:
            if match(n): return w
    sys.exit("no window " + title)
a = sys.argv[1:]; c = a[0]
if c == "move": move(*a[1:3])
elif c in ("click", "rclick"):
    b = 1 if c == "click" else 3
    move(*a[1:3]); time.sleep(.05); button(b, 1); time.sleep(.06); button(b, 0)
elif c == "drag":
    x1, y1, x2, y2 = map(int, a[1:5]); move(x1, y1); button(1, 1)
    for i in range(1, 21): move(x1 + (x2 - x1) * i / 20, y1 + (y2 - y1) * i / 20); time.sleep(.01)
    button(1, 0)
elif c == "rel":
    T.XTestFakeRelativeMotionEvent(d, int(a[1]), int(a[2]), 0)
elif c == "wheel":
    move(*a[1:3]); n = int(a[3]); b = 4 if n > 0 else 5
    for _ in range(abs(n)): button(b, 1); button(b, 0); time.sleep(.03)
elif c == "key":
    for k in a[1:]: key(k, 1); time.sleep(.03); key(k, 0); time.sleep(.03)
elif c == "down": key(a[1], 1)
elif c == "up": key(a[1], 0)
elif c == "list":
    for w, n in windows(): print(w, n)
elif c == "focus": X.XSetInputFocus(d, C.c_ulong(find(a[1])), 1, 0); X.XRaiseWindow(d, C.c_ulong(find(a[1])))
elif c == "unfocus": X.XSetInputFocus(d, C.c_ulong(root), 1, 0)
elif c == "close":
    class CM(C.Structure): _fields_ = [("type", C.c_int), ("serial", C.c_ulong), ("send", C.c_int), ("d", C.c_void_p), ("w", C.c_ulong), ("mt", C.c_ulong), ("fmt", C.c_int), ("l", C.c_long * 5)]
    w = find(a[1]); buf = (C.c_long * 24)(); e = C.cast(buf, C.POINTER(CM)).contents
    e.type, e.w, e.fmt = 33, w, 32; e.mt = X.XInternAtom(d, b"WM_PROTOCOLS", 0); e.l[0] = X.XInternAtom(d, b"WM_DELETE_WINDOW", 0)
    X.XSendEvent(d, C.c_ulong(w), 0, 0, buf)
X.XSync(d, 0)
