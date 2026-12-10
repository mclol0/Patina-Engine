"""Run the real Linux Saltworks window under Xvfb and check an artist's live shader edits."""
import ctypes as ct
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
EVIDENCE = Path(os.environ.get('PATINA_MATERIAL_ARTIFACTS', ROOT/'target/material-proof')).resolve()
EVIDENCE.mkdir(parents=True,exist_ok=True)


def wait_for(check, desc, process, log):
    deadline=time.monotonic()+25
    while time.monotonic()<deadline:
        if process.poll() is not None:
            raise RuntimeError('Saltworks exited: '+log.read_text()[-2400:])
        if check():
            return
        time.sleep(.1)
    raise RuntimeError('Timed out waiting for '+desc+': '+log.read_text()[-2400:])


def keypress(key):
    x=ct.CDLL('libX11.so.6')
    t=ct.CDLL('libXtst.so.6')
    ptr=ct.c_void_p
    x.XOpenDisplay.argtypes=[ct.c_char_p]
    x.XOpenDisplay.restype=ptr
    display=x.XOpenDisplay(None)
    if not display:
        raise RuntimeError('Run this test under Xvfb')
    x.XDefaultRootWindow.argtypes=[ptr]
    x.XDefaultRootWindow.restype=ct.c_ulong
    children=ct.POINTER(ct.c_ulong)()
    n=ct.c_uint()
    root=ct.c_ulong()
    parent=ct.c_ulong()
    x.XQueryTree.argtypes=[ptr,ct.c_ulong,ct.POINTER(ct.c_ulong),ct.POINTER(ct.c_ulong),ct.POINTER(ct.POINTER(ct.c_ulong)),ct.POINTER(ct.c_uint)]
    x.XQueryTree(display,x.XDefaultRootWindow(display),ct.byref(root),ct.byref(parent),ct.byref(children),ct.byref(n))
    if not n.value:
        raise RuntimeError('No game window on display')
    x.XSetInputFocus.argtypes=[ptr,ct.c_ulong,ct.c_int,ct.c_ulong]
    x.XSetInputFocus(display,children[n.value-1],2,0)
    x.XFree.argtypes=[ptr]
    x.XFree(children)
    x.XKeysymToKeycode.argtypes=[ptr,ct.c_ulong]
    x.XKeysymToKeycode.restype=ct.c_uint
    code=x.XKeysymToKeycode(display,ord(key))
    t.XTestFakeKeyEvent.argtypes=[ptr,ct.c_uint,ct.c_int,ct.c_ulong]
    x.XFlush.argtypes=[ptr]
    t.XTestFakeKeyEvent(display,code,1,0)
    x.XFlush(display)
    time.sleep(.14)
    t.XTestFakeKeyEvent(display,code,0,0)
    x.XFlush(display)
    x.XCloseDisplay.argtypes=[ptr]
    x.XCloseDisplay(display)


def capture(path):
    subprocess.run(['ffmpeg','-loglevel','error','-y','-f','x11grab','-draw_mouse','0','-video_size','800x390',
                    '-i',os.environ['DISPLAY'],'-frames:v','1',str(path)],check=True,timeout=12)
    raw=subprocess.check_output(['ffmpeg','-loglevel','error','-i',str(path),'-vf','crop=1:1:80:74,format=rgb24',
                                 '-f','rawvideo','-frames:v','1','-'],timeout=12)
    return tuple(raw)


def run():
    log=EVIDENCE/'reload.log'
    with tempfile.TemporaryDirectory(prefix='saltworks-', dir=EVIDENCE) as temp:
        assets=Path(temp)
        for file in (ROOT/'testdata/materials').iterdir():
            if file.suffix in {'.wgsl','.json'}:
                shutil.copyfile(file,assets/file.name)
        hook=assets/'damage.wgsl'
        source=hook.read_text()
        with log.open('wb') as output:
            process=subprocess.Popen([ROOT/'target/debug/examples/saltworks',assets],stdout=output,stderr=subprocess.STDOUT)
            seen=lambda text: wait_for(lambda:text in log.read_text(),text,process,log)
            try:
                seen('mode=Water ready=true builds=3')
                capture(EVIDENCE/'native-water.png')
                keypress('0')
                seen('mode=Original ready=true builds=3')
                clear=capture(EVIDENCE/'native-original.png')
                keypress('3')
                seen('mode=Damage ready=true builds=3')
                tinted=capture(EVIDENCE/'native-damage.png')
                assert all(abs(t-round(c*.75+v*.25))<=2 for c,t,v in zip(clear,tinted,[255,64,13]))
                corrected=source.replace('return vec4<f32>(mix(base.rgb, param_tint().rgb, clamp(param_strength(), 0.0, 1.0)), base.a);',
                                         'return vec4<f32>(0.12,0.52,0.36,1.0);')
                assert corrected!=source
                hook.write_text(corrected)
                seen('mode=Damage ready=true builds=4')
                live=capture(EVIDENCE/'native-edited.png')
                assert all(abs(v-w)<=2 for v,w in zip(live,[31,133,92])),live
                hook.write_text(source.replace('return vec4<f32>(', 'return broken_symbol('))
                seen('damage.wgsl:2')
                seen('mode=Damage ready=true builds=5')
                assert capture(EVIDENCE/'native-rejected.png')==live
                hook.write_text(source)
                seen('mode=Damage ready=true builds=6')
                assert capture(EVIDENCE/'native-corrected.png')==tinted
                print(f'Vulkan live WGSL: original {clear}, damage {tinted}, edit {live}, rejected edit preserved {live}, corrected {tinted}')
            finally:
                process.terminate()
                process.wait(timeout=10)


if __name__=='__main__':
    run()
