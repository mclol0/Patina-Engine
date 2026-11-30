"""Export the Patina Studio icon set as texture atlases for native egui use.

    python docs/studio-design/tools/atlas.py          (or: python docs/studio-design/tools/build.py atlas)

Writes docs/studio-design/icons/atlas/:
    icons@1x.png   20 px icons on a 24 px pitch (2 px transparent padding on every side)
    icons@2x.png   40 px icons on a 48 px pitch (4 px padding), the same grid
    icons.json     name -> {index, 1x: {x, y, w, h}, 2x: {x, y, w, h}}, plus "version"
    preview.png    contact sheet: both atlases tinted with theme colours, and a magnified edge check

Every icon is pure white (RGB 255) with straight alpha, so the app tints it at runtime
(egui: Image::tint or a mesh vertex colour). The icons are rasterised by headless Edge or Chrome,
white on black; because the foreground is pure white, each pixel's red value equals its coverage,
so alpha is keyed out exactly from it, with no fringe colour.

Order is append-only: names already in icons.json keep their index; new SVGs are appended in
alphabetical order and "version" goes up. Removing an SVG that the atlas already lists is an error.
"""
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
ICONS = ROOT / "icons"
OUT = ICONS / "atlas"

CELL, PAD, COLS = 20, 2, 16                # 1x: 20 px icon, 2 px padding, so a 24 px pitch
PITCH = CELL + 2 * PAD
# The first atlas order: the required set in the order of the brief, then the extras alphabetically.
FIRST_ORDER = [
    "select", "move", "brush", "eraser", "fill", "layers", "tiles", "place", "inspector", "play", "stop",
    "pause", "undo", "redo", "save", "problems", "search", "settings", "folder", "file", "image", "sound",
    "script", "prefab", "grid", "eye", "eye-off", "lock", "plus", "chevron", "help", "command-palette",
]


def icon_order():
    names = sorted(f.stem for f in ICONS.glob("*.svg"))
    meta = OUT / "icons.json"
    if meta.exists():
        old = json.loads(meta.read_text(encoding="utf-8"))
        order = [n for n, _ in sorted(old["icons"].items(), key=lambda kv: kv[1]["index"])]
        version = old["version"]
    else:
        order = [n for n in FIRST_ORDER if n in names]
        version = 0
    missing = [n for n in order if n not in names]
    if missing:
        raise SystemExit(f"icons listed in the atlas have no SVG (the atlas is append-only): {missing}")
    added = [n for n in names if n not in order]
    if added or version == 0:
        version += 1
    return order + added, version, added


def svg_body(name):
    text = (ICONS / f"{name}.svg").read_text(encoding="utf-8").strip()
    return re.sub(r"^<svg[^>]*>|</svg>$", "", text)


def page(order):
    rows = (len(order) + COLS - 1) // COLS
    w, h = COLS * PITCH, rows * PITCH
    cells = []
    for i, name in enumerate(order):
        x, y = (i % COLS) * PITCH + PAD, (i // COLS) * PITCH + PAD
        cells.append(f'<svg style="left:{x}px;top:{y}px" width="{CELL}" height="{CELL}" viewBox="0 0 24 24" '
                     f'fill="none" stroke="#fff" stroke-width="1.75" stroke-linecap="round" '
                     f'stroke-linejoin="round">{svg_body(name)}</svg>')
    html = ("<!doctype html><html><head><meta charset='utf-8'><style>"
            "html,body{margin:0;padding:0;background:#000;overflow:hidden}"
            "svg{position:absolute;display:block;color:#fff}</style></head><body>"
            + "".join(cells) + "</body></html>")
    return html, w, h


def browser():
    sys.path.insert(0, str(HERE))
    from build import browser as find
    return find()


def rasterise(html, w, h, scale, tmp):
    src = Path(tmp) / "atlas.html"
    src.write_text(html, encoding="utf-8")
    shot = Path(tmp) / f"shot{scale}.png"
    # A roomy window: some Chromium builds enforce a minimum headless window width.
    cmd = [browser(), "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
           f"--user-data-dir={Path(tmp) / 'profile'}", "--window-size=1200,800",
           f"--force-device-scale-factor={scale}", "--default-background-color=000000ff",
           f"--screenshot={shot}", src.as_uri()]
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=120)
    rgb = Image.open(shot).convert("RGB").crop((0, 0, w * scale, h * scale))
    r, g, b = rgb.split()
    worst = max(ImageChops.difference(r, g).getextrema()[1], ImageChops.difference(r, b).getextrema()[1])
    if worst > 2:
        raise SystemExit(f"atlas @{scale}x is not greyscale (max channel difference {worst}); check colour management")
    white = Image.new("L", rgb.size, 255)
    return Image.merge("RGBA", (white, white, white, r))


def rects(order, scale):
    out = {}
    for i, _ in enumerate(order):
        x, y = (i % COLS) * PITCH + PAD, (i // COLS) * PITCH + PAD
        out[i] = {"x": x * scale, "y": y * scale, "w": CELL * scale, "h": CELL * scale}
    return out


def preview(order, atlas1, atlas2):
    """Contact sheet: both atlases tinted with theme colours on their surfaces, plus a magnified edge check."""
    fonts = Path("C:/Windows/Fonts")
    def font(name, size):
        f = fonts / name
        return ImageFont.truetype(str(f), size) if f.exists() else ImageFont.load_default()
    body, small, title = font("segoeui.ttf", 15), font("segoeui.ttf", 12), font("seguisb.ttf", 20)

    def tinted(atlas, hex_, rows=None):
        rgb = tuple(int(hex_[i:i + 2], 16) for i in (1, 3, 5))
        layer = Image.new("RGBA", atlas.size, rgb + (0,))
        layer.putalpha(atlas.getchannel("A"))
        if rows is not None:
            layer = layer.crop((0, 0, atlas.width, rows * atlas.width // COLS))
        return layer

    W, H = 1640, 872
    sheet = Image.new("RGB", (W, H), (14, 16, 17))
    d = ImageDraw.Draw(sheet)

    def put(img, x, y):
        sheet.paste(img, (x, y), img)

    def panel(x, y, w, h, bg, label, fg):
        d.rounded_rectangle((x, y, x + w - 1, y + h - 1), 12, fill=bg)
        d.text((x + 16, y + 12), label, font=body, fill=fg)

    d.text((32, 22), "Patina Studio icon atlases", font=title, fill=(236, 239, 239))
    d.text((32, 52), f"{len(order)} icons, pure white with straight alpha, tinted at runtime. "
                     f"1x: {CELL} px icons on a {PITCH} px pitch. 2x: {2 * CELL} px on {2 * PITCH} px. "
                     f"Padding {PAD} / {2 * PAD} px.", font=body, fill=(145, 156, 160))
    one_row = PITCH  # height of one atlas row at 1x
    # 1x, dark and light surfaces: text colour for the whole atlas, accent and copper for the first row
    for x, bg, fg, cols in ((32, (26, 30, 32), (180, 189, 192), ("#ECEFEF", "#62D5BC", "#EBA477")),
                            (836, (246, 247, 247), (70, 82, 88), ("#192022", "#11705F", "#9E4C1A"))):
        theme = "dark" if bg[0] < 128 else "light"
        panel(x, 90, 772, 250, bg, f"icons@1x.png on bg.panel ({theme}): text.primary, accent.text, copper.text", fg)
        put(tinted(atlas1, cols[0]), x + 16, 122)
        put(tinted(atlas1, cols[1], 1), x + 16, 122 + atlas1.height + 8)
        put(tinted(atlas1, cols[2], 1), x + 16, 122 + atlas1.height + 8 + one_row)
    # 2x, dark and light
    panel(32, 356, 1576, 300, (26, 30, 32), "icons@2x.png, same grid: dark (text.primary) and light (text.primary)",
          (180, 189, 192))
    d.rounded_rectangle((32 + 16 + atlas2.width + 8, 388, 1608 - 16, 388 + atlas2.height + 4), 8, fill=(246, 247, 247))
    put(tinted(atlas2, "#ECEFEF"), 48, 390)
    put(tinted(atlas2, "#192022"), 48 + atlas2.width + 12, 390)
    # edge check: first 8 icons, 1x magnified x3 and 2x magnified x1.5 (both nearest-neighbour)
    panel(32, 672, 1576, 172, (26, 30, 32), "Edge check: 1x magnified x3 (left) and 2x magnified x1.5 (right), "
          "alpha over bg.panel, nearest-neighbour", (180, 189, 192))
    s1 = tinted(atlas1, "#ECEFEF").crop((0, 0, PITCH * 8, PITCH))
    s1 = s1.resize((s1.width * 3, s1.height * 3), Image.NEAREST)
    put(s1, 48, 708)
    s2 = tinted(atlas2, "#ECEFEF").crop((0, 0, 2 * PITCH * 8, 2 * PITCH))
    s2 = s2.resize((s2.width * 3 // 2, s2.height * 3 // 2), Image.NEAREST)
    put(s2, 48 + s1.width + 40, 708)
    for i, name in enumerate(order[:8]):
        d.text((48 + i * PITCH * 3 + 6, 708 + PITCH * 3 + 6), name, font=small, fill=(145, 156, 160))
        d.text((48 + s1.width + 40 + i * PITCH * 3 + 6, 708 + PITCH * 3 + 6), name, font=small, fill=(145, 156, 160))
    return sheet


def main():
    order, version, added = icon_order()
    OUT.mkdir(parents=True, exist_ok=True)
    html, w, h = page(order)
    tmp = tempfile.mkdtemp(prefix="patina-atlas-")
    try:
        atlas1 = rasterise(html, w, h, 1, tmp)
        atlas2 = rasterise(html, w, h, 2, tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    atlas1.save(OUT / "icons@1x.png", optimize=True)
    atlas2.save(OUT / "icons@2x.png", optimize=True)
    r1, r2 = rects(order, 1), rects(order, 2)
    meta = {
        "version": version,
        "source": "docs/studio-design/icons/*.svg",
        "generator": "python docs/studio-design/tools/atlas.py",
        "color": "RGB is always white (255, 255, 255); alpha is straight (not premultiplied). Tint at draw time.",
        "order": "append-only: an icon keeps its index forever; new icons are added at the end",
        "scales": {
            "1x": {"file": "icons@1x.png", "width": w, "height": h, "icon": CELL, "pitch": PITCH, "padding": PAD,
                   "columns": COLS},
            "2x": {"file": "icons@2x.png", "width": 2 * w, "height": 2 * h, "icon": 2 * CELL, "pitch": 2 * PITCH,
                   "padding": 2 * PAD, "columns": COLS},
        },
        "icons": {name: {"index": i, "1x": r1[i], "2x": r2[i]} for i, name in enumerate(order)},
    }
    (OUT / "icons.json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")
    preview(order, atlas1, atlas2).save(OUT / "preview.png", optimize=True)
    note = f", appended {added}" if added and version > 1 else ""
    print(f"atlas v{version}: {len(order)} icons, 1x {w}x{h}, 2x {2 * w}x{2 * h}{note}")


if __name__ == "__main__":
    sys.dont_write_bytecode = True
    main()
