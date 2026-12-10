"""Build the 16 px RGBA atlas for the authored yard terrain set using the standard library."""
import binascii
import json
from pathlib import Path
import struct
import zlib

ROOT = Path(__file__).resolve().parents[2]
SIDE = 16
COLUMNS = 16


def stone(mask, x, y):
    """A continuous centre with four arms and filled inner corners for normalized blob masks."""
    west, north, east, south = [bool(mask & (1 << b)) for b in (6, 0, 2, 4)]
    left, right = (0 if west else 2), (15 if east else 13)
    top, bottom = (0 if north else 2), (15 if south else 13)
    if not (left <= x <= right and top <= y <= bottom):
        return False
    for far_x, far_y, a, b, diagonal in [
        (15-x, y, north, east, 1), (15-x, 15-y, east, south, 3),
        (x, 15-y, south, west, 5), (x, y, west, north, 7),
    ]:
        if far_x < 2 and far_y < 2 and a and b and not mask & (1 << diagonal):
            return False
    return True


def pixel(layout, mask, variant, x, y):
    grain = (x * 67 + y * 59 + x*y*7 + variant*89) % 43
    if layout == 'wang_corners':
        # The four logical samples label the square's corners. The contour is the
        # midpoint of their bilinear interpolation (a saddle is broken consistently).
        a, b, c, d = [(mask >> i) & 1 for i in range(4)]
        influence = a*(15-x)*(15-y) + b*x*(15-y) + c*x*y + d*(15-x)*y
        if influence < 113:
            return (0, 0, 0, 0)
        if influence < 145:
            return (139, 128, 96, 255)
        hue = (167, 148, 108) if grain < 4 else (218, 196, 148) if grain < 7 else (192, 171, 126)
        return (*hue, 255)
    if not stone(mask, x, y):
        return (0, 0, 0, 0)
    # A contour remains at exposed edges. Connected atlas sides meet without a border.
    neighbours = [(x, y-1), (x+1, y), (x, y+1), (x-1, y)]
    for i, (px, py) in enumerate(neighbours):
        if 0 <= px < 16 and 0 <= py < 16 and not stone(mask, px, py):
            return (*((192, 189, 158) if i in (0,3) else (70, 80, 76)), 255)
    if y % 5 == 4 or (x + (y // 5)*4 + 2*variant) % 9 == 0:
        hue = (90, 98, 88)
    elif y % 5 == 0:
        hue = (174, 177, 148)
    elif grain < 5:
        hue = (157, 163, 137)
    else:
        hue = (137-variant*4, 144-variant*3, 124)
    return (*hue, 255)


def chunk(kind, payload):
    return struct.pack('>I', len(payload)) + kind + payload + struct.pack('>I', binascii.crc32(kind + payload))


def generate():
    data = json.loads((ROOT/'testdata/terrain/yard.json').read_text())
    variants = {}
    for terrain in data['terrains'].values():
        for mask, choices in terrain['masks'].items():
            for variant, entry in enumerate(choices):
                variants[entry['tile']-1] = (terrain['layout'], int(mask), variant)
    width = COLUMNS*SIDE
    height = (max(variants)//COLUMNS+1)*SIDE
    rows = []
    for y in range(height):
        line = bytearray([0])
        for x in range(width):
            v = variants.get((y//SIDE)*COLUMNS + x//SIDE)
            line.extend(pixel(*v, x%SIDE, y%SIDE) if v else bytes(4))
        rows.append(line)
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width,height,8,6,0,0,0)) + chunk(b'IDAT', zlib.compress(b''.join(rows),9)) + chunk(b'IEND', b'')


if __name__ == '__main__':
    (ROOT/'testdata/terrain/yard-atlas.png').write_bytes(generate())
