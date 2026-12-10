"""Check real authored placement against the original exported PNGs in a Studio capture."""
import argparse
from pathlib import Path
import subprocess


def rgba(file):
    return subprocess.check_output(["ffmpeg", "-v", "error", "-i", str(file), "-pix_fmt", "rgba", "-f", "rawvideo", "-"])


def positions(shot, reference, side):
    pixels = [(i // 4 % side, i // 4 // side, reference[i:i+3])
              for i in range(0, len(reference), 4) if reference[i+3] == 255]
    assert pixels
    matches = []
    ox, oy, color = pixels[0]
    for i in range(0, len(shot), 4):
        if shot[i:i+3] != color:
            continue
        x, y = i//4 % 640 - ox, i//4//640 - oy
        if x < 0 or y < 0 or x+side > 640 or y+side > 360:
            continue
        def matches_pixel(dx, dy, rgb):
            offset = ((y+dy)*640 + x+dx)*4
            return all(abs(a-b) <= 2 for a,b in zip(rgb, shot[offset:offset+3]))
        if all(matches_pixel(*p) for p in pixels):
            matches.append((x, y))
    assert len(matches) == 1, matches
    return matches[0], len(pixels)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("screenshot", type=Path)
    p.add_argument("corpus", type=Path)
    a = p.parse_args()
    shot = rgba(a.screenshot)
    assert len(shot) == 640*360*4
    actor, actor_pixels = positions(shot, rgba(a.corpus / "basic-16x16.png"), 16)
    town, town_pixels = positions(shot, rgba(a.corpus / "tilemap.png"), 32)
    assert actor == (town[0]+40, town[1])
    print(f"Studio rendered {actor_pixels} sprite pixels at {actor}, {town_pixels} tile pixels at {town}.")
