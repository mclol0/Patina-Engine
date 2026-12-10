"""Exercise the native lending counter through Linux AT-SPI, XCompose and its Vulkan window."""
import ctypes as c
import json
import os
from pathlib import Path
import subprocess
import sys
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "accessibility_verify"))
from desktop import ACTION, BUS, BUTTON, PROPS, STATUS, ENTRY, TEXT, dbus, walk


def type_composed():
    # XCompose supplies the accented character to winit. The game receives real input events.
    subprocess.run(["setxkbmap", "-option", "compose:ralt"], check=True)
    x = c.CDLL("libX11.so.6")
    xtst = c.CDLL("libXtst.so.6")
    ptr, ulong = c.c_void_p, c.c_ulong
    x.XOpenDisplay.argtypes = [c.c_char_p]
    x.XOpenDisplay.restype = ptr
    disp = x.XOpenDisplay(None)
    x.XDefaultRootWindow.argtypes = [ptr]
    x.XDefaultRootWindow.restype = ulong
    children = c.POINTER(ulong)()
    count, parent, root = c.c_uint(), ulong(), ulong()
    x.XQueryTree.argtypes = [ptr, ulong, c.POINTER(ulong), c.POINTER(ulong), c.POINTER(c.POINTER(ulong)), c.POINTER(c.c_uint)]
    x.XQueryTree(disp, x.XDefaultRootWindow(disp), c.byref(root), c.byref(parent), c.byref(children), c.byref(count))
    x.XSetInputFocus.argtypes = [ptr, ulong, c.c_int, ulong]
    x.XSetInputFocus(disp, children[count.value - 1], 2, 0)
    x.XFlush.argtypes = [ptr]
    x.XStringToKeysym.argtypes = [c.c_char_p]
    x.XStringToKeysym.restype = ulong
    x.XKeysymToKeycode.argtypes = [ptr, ulong]
    xtst.XTestFakeKeyEvent.argtypes = [ptr, c.c_uint, c.c_int, ulong]
    for name in ["Multi_key", "apostrophe", "e"]:
        code = x.XKeysymToKeycode(disp, x.XStringToKeysym(name.encode()))
        assert code, f"XKB did not install {name}"
        for down in [1, 0]:
            xtst.XTestFakeKeyEvent(disp, code, down, 0)
            x.XFlush(disp)
            time.sleep(0.08)
    x.XCloseDisplay.argtypes = [ptr]
    x.XCloseDisplay(disp)


def run(executable, out):
    session = dbus.SessionBus()
    service = session.get_object(BUS, "/org/a11y/bus")
    for setting in ["IsEnabled", "ScreenReaderEnabled"]:
        service.Set("org.a11y.Status", setting, dbus.Boolean(True), dbus_interface=PROPS)
    bus = dbus.bus.BusConnection(str(service.GetAddress(dbus_interface=BUS)))
    out.mkdir(parents=True, exist_ok=True)
    with subprocess.Popen([executable]) as game:
        try:
            def find(name, roles):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline and game.poll() is None:
                    tree = walk(bus)
                    for (label, role), obj in tree.items():
                        if role in roles and name in label.replace("\u2068", "").replace("\u2069", ""):
                            return obj
                    time.sleep(.1)
                raise AssertionError(f"Missing native accessible {name}: {list(walk(bus))}")

            def choose(name):
                assert find(name, [BUTTON]).DoAction(0, dbus_interface=ACTION)

            def frame(locale, scale):
                time.sleep(.35)
                image = out / f"native-{locale}-{scale}.png"
                subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "x11grab",
                                "-video_size", "1120x800", "-draw_mouse", "0", "-i", os.environ["DISPLAY"],
                                "-frames:v", "1", str(image)], check=True)
                # Measure ink bounds in the world sign, excluding the separate woodcut.
                raw = subprocess.check_output(["ffmpeg", "-loglevel", "error", "-i", str(image),
                        "-vf", "scale=560:400:flags=neighbor", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
                left, right = (150, 516) if locale == "ar" else (44, 410)
                ink = [(x, y) for y in range(27, 109) for x in range(left, right)
                       if (rgb := raw[(y*560+x)*3:(y*560+x)*3+3])[0] < 130 and rgb[0] < rgb[1] > rgb[2]]
                assert ink
                return max(y for _,y in ink)-min(y for _,y in ink)+1

            field = find("Name", [ENTRY, TEXT])
            assert field.GrabFocus(dbus_interface="org.a11y.atspi.Component")
            time.sleep(.3)
            type_composed()
            choose("Borrow")
            find("Miraé", [STATUS])
            proof = {}
            for locale, lang in [("en", "English"), ("ja", "日本語"), ("ar", "العربية")]:
                find(lang, [BUTTON])
                small = frame(locale, 100)
                choose("100")
                find("200", [BUTTON])
                large = frame(locale, 200)
                assert large > small * 1.6, (locale, small, large)
                proof[locale] = [small, large]
                choose("200")
                find("100", [BUTTON])
                if locale != "ar":
                    choose(lang)
            print(json.dumps({"native_vulkan_title_ink_heights": proof, "composed": "Miraé"}))
        finally:
            game.terminate()
            game.wait(timeout=5)


if __name__ == "__main__":
    run(sys.argv[1], Path(sys.argv[2]))
