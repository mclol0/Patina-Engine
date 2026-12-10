"""Verify native source and settings hot reload against the real Vulkan presentation."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
SOURCES = ROOT / "testdata/aseprite"
OUT = ROOT / "target/aseprite-proof"


def raw(png):
    return subprocess.check_output(["ffmpeg", "-loglevel", "error", "-i", str(png),
                                   "-f", "rawvideo", "-pix_fmt", "rgba", "-"])


def run(exe):
    OUT.mkdir(parents=True, exist_ok=True)
    receipts = {}
    with tempfile.TemporaryDirectory(prefix="live-", dir=OUT) as tmp:
        assets = Path(tmp)
        live = assets / "layers_and_tags.aseprite"
        for name in [live.name, "indexed.aseprite", "tilemap.aseprite", "tilemap_external.aseprite"]:
            shutil.copyfile(SOURCES / name, assets / name)
        with (OUT / "native-window.log").open("w") as log, subprocess.Popen([exe], env={
                **os.environ, "PATINA_ASEPRITE_ROOT": str(assets)}, stdout=log, stderr=subprocess.STDOUT) as game:
            try:
                def verify(label, reference, side, zoom):
                    original = raw(SOURCES / reference)
                    deadline = time.monotonic() + 15
                    path = OUT / f"native-{label}.png"
                    while time.monotonic() < deadline and game.poll() is None:
                        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "x11grab",
                                        "-draw_mouse", "0", "-video_size", "760x440", "-i", os.environ["DISPLAY"],
                                        "-frames:v", "1", str(path)], check=True)
                        shot = raw(path)
                        opaque = correct = 0
                        for y in range(side):
                            for x in range(side):
                                i = 4*(y*side+x)
                                if original[i+3] != 255:
                                    continue
                                opaque += 1
                                xx = 190-side*zoom//2+x*zoom+zoom//2
                                yy = 100-side*zoom//2+y*zoom+zoom//2
                                p = 4 * (yy*2*760 + xx*2)
                                correct += all(abs(original[i+k]-shot[p+k]) <= 2 for k in range(3))
                        if correct == opaque and opaque:
                            receipts[label] = opaque
                            return
                    raise AssertionError(f"Missing {reference} in {path}")

                verify("initial", "layers_and_tags_01.png", 16, 5)
                shutil.copyfile(SOURCES / "indexed.aseprite", live)
                verify("edited", "indexed_01.png", 64, 1)
                sidecar = live.with_suffix(".aseprite.import.json")
                sidecar.write_text('{"padding":65}')
                deadline = time.monotonic()+5
                while "atlas padding" not in (OUT / "native-window.log").read_text() and time.monotonic()<deadline:
                    time.sleep(.1)
                assert "atlas padding" in (OUT / "native-window.log").read_text()
                verify("invalid-settings-last-good", "indexed_01.png", 64, 1)
                sidecar.write_text('{"padding":3,"trim":false}')
                shutil.copyfile(SOURCES / "layers_and_tags.aseprite", live)
                verify("recovered", "layers_and_tags_01.png", 16, 5)
            finally:
                game.terminate()
                game.wait(timeout=5)
    print(json.dumps(receipts))


if __name__ == "__main__":
    run(sys.argv[1])
