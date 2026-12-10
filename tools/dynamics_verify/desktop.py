"""Drive the depot with the X11 keyboard and read back its Vulkan presentation."""
import ctypes as c
import json
import os
from pathlib import Path
import subprocess
import sys
import time

def key_sender():
    x = c.CDLL("libX11.so.6")
    xtst = c.CDLL("libXtst.so.6")
    ptr, ulong = c.c_void_p, c.c_ulong
    x.XOpenDisplay.argtypes = [c.c_char_p]
    x.XOpenDisplay.restype = ptr
    disp = x.XOpenDisplay(None)
    if not disp:
        raise RuntimeError("DISPLAY must identify the test X server")
    x.XDefaultRootWindow.argtypes = [ptr]
    x.XDefaultRootWindow.restype = ulong
    root, parent, children, count = ulong(), ulong(), c.POINTER(ulong)(), c.c_uint()
    x.XQueryTree.argtypes = [ptr, ulong, c.POINTER(ulong), c.POINTER(ulong), c.POINTER(c.POINTER(ulong)), c.POINTER(c.c_uint)]
    x.XQueryTree(disp, x.XDefaultRootWindow(disp), c.byref(root), c.byref(parent), c.byref(children), c.byref(count))
    x.XSetInputFocus.argtypes = [ptr, ulong, c.c_int, ulong]
    x.XSetInputFocus(disp, children[count.value-1], 2, 0)
    x.XStringToKeysym.argtypes = [c.c_char_p]
    x.XStringToKeysym.restype = ulong
    x.XKeysymToKeycode.argtypes = [ptr, ulong]
    xtst.XTestFakeKeyEvent.argtypes = [ptr, c.c_uint, c.c_int, ulong]
    x.XFlush.argtypes = [ptr]
    def send(name, down):
        code = x.XKeysymToKeycode(disp, x.XStringToKeysym(name.encode()))
        assert code
        xtst.XTestFakeKeyEvent(disp, code, down, 0)
        x.XFlush(disp)
    return send

def run(exe, out):
    out.mkdir(parents=True, exist_ok=True)
    with (out / "vulkan.log").open("w") as log, subprocess.Popen([exe], env={
            **os.environ, "WGPU_BACKEND":"vulkan"}, stdout=log, stderr=subprocess.STDOUT) as game:
        def pixels(label, region, rgb):
            deadline=time.monotonic()+15
            path=out / f"native-{label}.png"
            while time.monotonic()<deadline and game.poll() is None:
                subprocess.run(["ffmpeg","-loglevel","error","-y","-f","x11grab","-draw_mouse","0",
                                "-video_size","640x400","-i",os.environ["DISPLAY"],"-frames:v","1",str(path)],check=True)
                left,top,w,h=region
                raw=subprocess.check_output(["ffmpeg","-loglevel","error","-i",str(path),
                    "-vf",f"scale=320:200:flags=neighbor,crop={w}:{h}:{left}:{top}",
                    "-pix_fmt","rgb24","-f","rawvideo","-"])
                matched=sum(all(abs(raw[i+k]-v)<=2 for k,v in enumerate(rgb)) for i in range(0,len(raw),3))
                if matched>15:
                    return matched
            raise AssertionError(f"Missing {label} in the native depot")
        try:
            before=pixels("forklift",(8,124,30,23),(245,181,56))
            send=key_sender()
            send("Right",1)
            try:
                weighed=pixels("weighed",(216,39,104,13),(92,225,161))
            finally:
                send("Right",0)
            print(json.dumps({"native_forklift_pixels":before,"delivered_text_pixels":weighed}))
        finally:
            game.terminate()
            game.wait(timeout=10)

if __name__ == "__main__":
    run(sys.argv[1],Path(sys.argv[2]))
