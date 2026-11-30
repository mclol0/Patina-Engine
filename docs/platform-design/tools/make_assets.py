"""Make the sample assets for the Patina platform mockups.

    python docs/platform-design/tools/make_assets.py

- Keepkin screenshots and cover: copied from MonsterGame/assets/art-tests (flavour and b2w2 stills),
  reduced to 1920x1080 / 1280x720 JPEGs.
- Covers for the other games: FICTIONAL sample games, drawn here as small pixel-art scenes (96 x 54
  art pixels, shown with nearest-neighbour scaling). They stand in for creator-uploaded covers.
- Avatars: 8 x 8 symmetric pixel badges for the fictional sample users (no real people).
"""
import math
import os
import random
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = ROOT / "mockups" / "assets"
ART = Path(os.environ.get("PATINA_ART", ROOT.parents[2] / "MonsterGame" / "assets" / "art-tests"))
W, H = 96, 54


def hexc(s):
    s = s.lstrip("#")
    return tuple(int(s[i:i + 2], 16) for i in (0, 2, 4))


def lerp(a, b, t):
    return tuple(int(round(x + (y - x) * t)) for x, y in zip(a, b))


def sky(img, stops, bands=9):
    """Posterised vertical gradient with a one-row checker dither between bands."""
    px = img.load()
    cols = [hexc(c) for c in stops]
    band_h = H / bands
    for y in range(H):
        t = y / (H - 1)
        seg = min(int(t * (len(cols) - 1)), len(cols) - 2)
        lt = t * (len(cols) - 1) - seg
        b = int(y / band_h)
        c1 = lerp(cols[seg], cols[seg + 1], min(1, (b / bands * (len(cols) - 1)) - seg if False else lt))
        q = round(lt * 4) / 4
        c = lerp(cols[seg], cols[seg + 1], q)
        for x in range(W):
            nq = min(1.0, q + 0.25)
            edge = (y % max(1, int(band_h))) == 0 and (x + y) % 2 == 0
            px[x, y] = lerp(cols[seg], cols[seg + 1], nq) if edge and q < 1 else c


def ridge(img, base, amp, freqs, colour, seed=0, top=False):
    rnd = random.Random(seed)
    phases = [rnd.random() * 6.28 for _ in freqs]
    d = ImageDraw.Draw(img)
    for x in range(W):
        h = sum(math.sin(x * f + p) * (amp / (i + 1)) for i, (f, p) in enumerate(zip(freqs, phases)))
        y = int(base + h)
        if top:
            d.line([(x, 0), (x, y)], fill=colour)
        else:
            d.line([(x, y), (x, H)], fill=colour)


def stars(img, n, colours, seed, ymax=H):
    rnd = random.Random(seed)
    px = img.load()
    for _ in range(n):
        x, y = rnd.randrange(W), rnd.randrange(ymax)
        px[x, y] = hexc(rnd.choice(colours))


def disk(img, cx, cy, r, colour, halo=None):
    d = ImageDraw.Draw(img)
    if halo:
        d.ellipse([cx - r - 2, cy - r - 2, cx + r + 2, cy + r + 2], fill=hexc(halo))
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=hexc(colour))


def pine(d, x, y, h, colour):
    for i in range(h):
        w = max(0, (i * 2) // 3)
        d.line([(x - w // 2, y - h + i), (x + w // 2, y - h + i)], fill=colour)
    d.point((x, y), fill=colour)


# ------------------------------------------------------------------------------------------ scenes
def lantern_deep(img, pal):
    sky(img, pal["sky"])
    ridge(img, 10, 6, [0.31, 0.77, 1.9], hexc(pal["rock"]), 3, top=True)
    ridge(img, 42, 4, [0.21, 0.9], hexc(pal["rock"]), 5)
    d = ImageDraw.Draw(img)
    for x, y in ((18, 26), (44, 30), (70, 24), (84, 33)):
        d.ellipse([x - 4, y - 4, x + 4, y + 4], fill=hexc(pal["glow"]))
        d.rectangle([x - 1, y - 2, x + 1, y + 1], fill=hexc(pal["lamp"]))
        d.line([(x, 0), (x, y - 3)], fill=hexc(pal["rock"]))
    d.rectangle([52, 36, 54, 41], fill=hexc(pal["figure"]))
    d.point((53, 35), fill=hexc(pal["figure"]))
    d.rectangle([55, 37, 56, 38], fill=hexc(pal["lamp"]))


def tidebound(img, pal):
    sky(img, pal["sky"])
    disk(img, 60, 31, 7, pal["sun"], pal["halo"])
    d = ImageDraw.Draw(img)
    d.rectangle([0, 32, W, H], fill=hexc(pal["sea"][0]))
    for i, y in enumerate(range(34, H, 3)):
        d.line([(0, y), (W, y)], fill=hexc(pal["sea"][1]))
        w = 10 - i
        if w > 0:
            d.line([(60 - w, y), (60 + w, y)], fill=hexc(pal["sun"]))
    d.ellipse([8, 28, 34, 38], fill=hexc(pal["land"]))
    d.line([(22, 30), (25, 18)], fill=hexc(pal["land"]), width=1)
    for dx, dy in ((-5, 1), (5, 0), (-3, -2), (4, -3)):
        d.line([(25, 18), (25 + dx, 18 + dy + 2)], fill=hexc(pal["land"]))
    d.polygon([(78, 40), (84, 40), (81, 34)], fill=hexc(pal["sail"]))
    d.line([(76, 41), (86, 41)], fill=hexc(pal["land"]))


def starfold(img, pal):
    sky(img, pal["sky"])
    stars(img, 70, pal["stars"], 11)
    disk(img, 30, 30, 11, pal["planet"], None)
    d = ImageDraw.Draw(img)
    d.ellipse([22, 26, 38, 30], fill=hexc(pal["planet2"]))
    d.ellipse([12, 27, 48, 33], outline=hexc(pal["ring"]))
    d.rectangle([66, 14, 84, 18], fill=hexc(pal["station"]))
    d.rectangle([73, 9, 77, 24], fill=hexc(pal["station"]))
    d.rectangle([60, 15, 64, 17], fill=hexc(pal["ring"]))
    d.rectangle([86, 15, 90, 17], fill=hexc(pal["ring"]))
    d.point((75, 16), fill=hexc(pal["light"]))


def orchard(img, pal):
    sky(img, pal["sky"])
    d = ImageDraw.Draw(img)
    for cx, cy in ((18, 9), (58, 6), (82, 12)):
        for dx, r in ((-4, 3), (0, 4), (4, 3)):
            d.ellipse([cx + dx - r, cy - r, cx + dx + r, cy + r], fill=hexc(pal["cloud"]))
    ridge(img, 30, 3, [0.08, 0.3], hexc(pal["hill2"]), 2)
    ridge(img, 38, 2, [0.11, 0.4], hexc(pal["hill"]), 4)
    rnd = random.Random(7)
    for row, y in enumerate((36, 44, 52)):
        for x in range(4 + row * 3, W, 12 - row):
            r = 3 + row
            d.rectangle([x, y - 1, x, y + 1], fill=hexc(pal["trunk"]))
            d.ellipse([x - r, y - 2 * r, x + r, y], fill=hexc(pal["tree"]))
            for _ in range(2):
                d.point((x + rnd.randint(-r + 1, r - 1), y - rnd.randint(2, 2 * r - 1)), fill=hexc(pal["fruit"]))


def frostline(img, pal):
    sky(img, pal["sky"])
    d = ImageDraw.Draw(img)
    for i, c in enumerate(pal["aurora"]):
        pts = [(x, 10 + i * 3 + int(4 * math.sin(x * 0.12 + i))) for x in range(W)]
        d.line(pts, fill=hexc(c), width=2)
    stars(img, 30, ["#ffffff", "#cfe8ff"], 5, ymax=20)
    ridge(img, 28, 9, [0.09, 0.23, 0.6], hexc(pal["snow"]), 9)
    ridge(img, 36, 5, [0.14, 0.5], hexc(pal["shade"]), 3)
    for x in range(2, W, 7):
        pine(d, x, 52 - (x * 7) % 5, 12 + (x * 3) % 6, hexc(pal["pine"]))


def night_market(img, pal):
    sky(img, pal["sky"])
    stars(img, 20, ["#ffffff"], 3, ymax=16)
    d = ImageDraw.Draw(img)
    rnd = random.Random(4)
    x = 0
    while x < W:
        w, h = rnd.randint(8, 14), rnd.randint(14, 30)
        d.rectangle([x, H - h, x + w - 1, H], fill=hexc(pal["building"]))
        for wy in range(H - h + 3, H - 4, 4):
            for wx in range(x + 2, x + w - 2, 3):
                if rnd.random() < 0.55:
                    d.point((wx, wy), fill=hexc(rnd.choice(pal["windows"])))
        x += w + 1
    pts = [(x, 20 + int(6 * math.sin(x / W * math.pi))) for x in range(W)]
    d.line(pts, fill=hexc(pal["wire"]))
    for i, (x, y) in enumerate(pts[3::8]):
        d.rectangle([x - 1, y + 1, x + 1, y + 3], fill=hexc(pal["lights"][i % len(pal["lights"])]))


def ember_duel(img, pal):
    sky(img, pal["sky"])
    disk(img, 74, 14, 6, pal["sun"], pal["halo"])
    d = ImageDraw.Draw(img)
    d.polygon([(10, 40), (34, 12), (40, 12), (64, 40)], fill=hexc(pal["mountain"]))
    d.line([(37, 13), (35, 22), (38, 30), (36, 40)], fill=hexc(pal["lava"]), width=2)
    d.rectangle([0, 40, W, H], fill=hexc(pal["ground"]))
    for x, flip in ((40, 1), (56, -1)):
        d.rectangle([x, 33, x + 2, 39], fill=hexc(pal["figure"]))
        d.point((x + 1, 32), fill=hexc(pal["figure"]))
        d.line([(x + 1 + flip * 2, 34), (x + 1 + flip * 6, 30)], fill=hexc(pal["blade"]))
    stars(img, 25, pal["embers"], 8, ymax=40)


def mossy_keep(img, pal):
    sky(img, pal["sky"])
    disk(img, 76, 12, 5, pal["moon"], pal["halo"])
    ridge(img, 40, 3, [0.1, 0.35], hexc(pal["hill"]), 6)
    d = ImageDraw.Draw(img)
    c = hexc(pal["castle"])
    d.rectangle([30, 22, 62, 42], fill=c)
    d.rectangle([26, 14, 34, 42], fill=c)
    d.rectangle([58, 16, 66, 42], fill=c)
    for x in range(26, 67, 3):
        d.rectangle([x, 12 if x < 35 else (14 if x > 57 else 20), x + 1, 13 if x < 35 else (15 if x > 57 else 21)], fill=c)
    for wx, wy in ((29, 20), (61, 22), (44, 28), (49, 28)):
        d.rectangle([wx, wy, wx + 1, wy + 2], fill=hexc(pal["window"]))
    d.rectangle([44, 34, 48, 42], fill=hexc(pal["door"]))
    for x in range(0, W, 5):
        d.ellipse([x - 3, 42 - (x % 3), x + 4, 50], fill=hexc(pal["moss"]))


def paper_skies(img, pal):
    sky(img, pal["sky"])
    d = ImageDraw.Draw(img)
    for cx, cy in ((14, 40), (70, 44), (46, 12)):
        for dx, r in ((-5, 4), (0, 5), (5, 4)):
            d.ellipse([cx + dx - r, cy - r, cx + dx + r, cy + r], fill=hexc(pal["cloud"]))
    for x, y, s in ((26, 22, 1.0), (58, 28, 1.4), (80, 14, 0.8)):
        p = [(x, y), (x + 12 * s, y + 3 * s), (x + 2 * s, y + 6 * s)]
        d.polygon(p, fill=hexc(pal["plane"]))
        d.line([(x + 12 * s, y + 3 * s), (x + 3 * s, y + 3 * s)], fill=hexc(pal["fold"]))
        d.line([(x - 10, y + 8), (x - 2, y + 4)], fill=hexc(pal["trail"]))


def dune_signal(img, pal):
    sky(img, pal["sky"])
    disk(img, 22, 14, 6, pal["sun"], pal["halo"])
    ridge(img, 32, 4, [0.07, 0.19], hexc(pal["dune2"]), 2)
    ridge(img, 40, 3, [0.09, 0.27], hexc(pal["dune"]), 8)
    d = ImageDraw.Draw(img)
    d.line([(70, 38), (70, 16)], fill=hexc(pal["tower"]))
    d.line([(66, 38), (70, 20), (74, 38)], fill=hexc(pal["tower"]))
    d.arc([64, 10, 76, 22], 200, 340, fill=hexc(pal["signal"]))
    d.arc([60, 6, 80, 26], 205, 335, fill=hexc(pal["signal"]))
    d.point((70, 15), fill=hexc(pal["signal"]))


def lighthouse(img, pal):
    sky(img, pal["sky"])
    stars(img, 18, ["#ffffff", "#ffe6b0"], 12, ymax=18)
    d = ImageDraw.Draw(img)
    d.polygon([(66, 14), (W + 20, 2), (W + 20, 26)], fill=hexc(pal["beam"]))
    d.rectangle([0, 38, W, H], fill=hexc(pal["sea"][0]))
    for y in range(40, H, 3):
        d.line([(0, y), (W, y)], fill=hexc(pal["sea"][1]))
    d.polygon([(40, 40), (52, 30), (78, 30), (92, 40)], fill=hexc(pal["rock"]))
    d.polygon([(60, 30), (62, 14), (70, 14), (72, 30)], fill=hexc(pal["tower"]))
    for y in (18, 24):
        d.line([(61, y), (71, y)], fill=hexc(pal["stripe"]))
    d.rectangle([60, 10, 72, 14], fill=hexc(pal["lamp"]))
    d.polygon([(59, 10), (66, 6), (73, 10)], fill=hexc(pal["roof"]))
    d.rectangle([14, 42, 22, 44], fill=hexc(pal["boat"]))
    d.line([(18, 42), (18, 35)], fill=hexc(pal["boat"]))
    d.polygon([(19, 35), (24, 41), (19, 41)], fill=hexc(pal["sail"]))
    for x, y in ((30, 46), (36, 50), (8, 49)):
        d.line([(x, y), (x + 3, y)], fill=hexc(pal["foam"]))


SCENES = {
    "lantern-deep": (lantern_deep, {"sky": ["#120d24", "#2a1d4f", "#3b2a63"], "rock": "#0c0818", "glow": "#5a3f2a",
                                    "lamp": "#ffd36b", "figure": "#0c0818"}),
    "tidebound": (tidebound, {"sky": ["#5a3fa3", "#e2668f", "#ffb36e"], "sun": "#ffe08a", "halo": "#ffc27a",
                              "sea": ["#2d2a6e", "#40409a"], "land": "#1b1838", "sail": "#f3e6d0"}),
    "starfold-station": (starfold, {"sky": ["#05081c", "#121640", "#22184a"], "stars": ["#ffffff", "#9fd8ff", "#ffd6a8"],
                                    "planet": "#d97a4a", "planet2": "#b85e38", "ring": "#f0c98a", "station": "#8ea3c4",
                                    "light": "#7dffd8"}),
    "orchard-rush": (orchard, {"sky": ["#7cc8ff", "#bfe6ff"], "cloud": "#ffffff", "hill2": "#8fd16a", "hill": "#5fae4a",
                               "tree": "#2f8a3e", "trunk": "#6b4428", "fruit": "#ff4f4f"}),
    "frostline-couriers": (frostline, {"sky": ["#071a2e", "#0e3150", "#1d4a6b"], "aurora": ["#4fffb0", "#38d6c8", "#8a7bff"],
                                       "snow": "#e9f4ff", "shade": "#a9c4e0", "pine": "#0f2a2a"}),
    "night-market": (night_market, {"sky": ["#1a0f33", "#4a2160", "#c2456e"], "building": "#140b24",
                                    "windows": ["#ffd36b", "#ff8fb1", "#7fe3ff"], "wire": "#2b1a3d",
                                    "lights": ["#ff5d73", "#ffd36b", "#6bffb8", "#7fb6ff"]}),
    "ember-duel": (ember_duel, {"sky": ["#2a0b12", "#7a1e1e", "#ff7a3a"], "sun": "#ffd08a", "halo": "#ff9a5a",
                                "mountain": "#3a1414", "lava": "#ffb02e", "ground": "#1c0a0c", "figure": "#0a0406",
                                "blade": "#ffe6b0", "embers": ["#ffb02e", "#ff6a2a"]}),
    "mossy-keep": (mossy_keep, {"sky": ["#0f2c33", "#1f5050", "#6aa08a"], "moon": "#f4f1d8", "halo": "#9cc5b0",
                                "hill": "#1a3a2e", "castle": "#13232a", "window": "#ffd36b", "door": "#3a2a1a",
                                "moss": "#2f6b45"}),
    "paper-skies": (paper_skies, {"sky": ["#9fd3ff", "#ffd9e8"], "cloud": "#ffffff", "plane": "#fffaf0",
                                  "fold": "#c9d6e6", "trail": "#ffffff"}),
    "lighthouse-letters": (lighthouse, {"sky": ["#14213d", "#2b3d6b", "#5d6fa3"], "beam": "#3c4f7a", "sea": ["#10304a", "#1a4566"],
                                        "rock": "#0d1a26", "tower": "#f2efe6", "stripe": "#d65a4a", "lamp": "#ffe38a",
                                        "roof": "#d65a4a", "boat": "#0d1a26", "sail": "#f2efe6", "foam": "#9fc4e0"}),
    "dune-signal": (dune_signal, {"sky": ["#3b6fb6", "#f2b880", "#ffe0a8"], "sun": "#fff2c2", "halo": "#ffd28a",
                                  "dune2": "#d9935a", "dune": "#b8703f", "tower": "#4a2c1c", "signal": "#ffffff"}),
}
# Extra covers reuse a scene with another palette.
VARIANTS = {
    "glasshouse": ("orchard-rush", {"sky": ["#d8f5e8", "#f6fff4"], "cloud": "#ffffff", "hill2": "#b6e3a3", "hill": "#86c77a",
                                    "tree": "#3f9a6a", "trunk": "#5b4a3a", "fruit": "#ff9ad5"}),
    "coral-choir": ("tidebound", {"sky": ["#1d6fa3", "#5fd0c8", "#b8f5e0"], "sun": "#fff6c8", "halo": "#d6ffef",
                                  "sea": ["#0f4f7a", "#1c6f98"], "land": "#ff7a6b", "sail": "#ffe6f0"}),
    "hollow-bells": ("mossy-keep", {"sky": ["#24123a", "#4a2a6a", "#a86aa8"], "moon": "#fff3e0", "halo": "#c79ad1",
                                    "hill": "#2a1838", "castle": "#170c24", "window": "#ffb3e0", "door": "#3a1a3a",
                                    "moss": "#5a3a7a"}),
    "copper-canyon": ("dune-signal", {"sky": ["#5a2a1a", "#c4683a", "#ffc08a"], "sun": "#fff0c8", "halo": "#ffb070",
                                      "dune2": "#a8502e", "dune": "#7a3a22", "tower": "#2a120a", "signal": "#9bebd8"}),
}


def cover(name):
    if name in SCENES:
        fn, pal = SCENES[name]
    else:
        base, pal = VARIANTS[name]
        fn = SCENES[base][0]
    img = Image.new("RGB", (W, H))
    fn(img, pal)
    return img


# ----------------------------------------------------------------------------------------- avatars
AVATAR_COLOURS = ["#3DBEA3", "#DA8A52", "#68B2F2", "#EDB548", "#C9B3F0", "#F2705F", "#5CC777", "#E39A6B", "#8CC4F5"]


def avatar(name):
    rnd = random.Random(name)
    fg = hexc(AVATAR_COLOURS[sum(map(ord, name)) % len(AVATAR_COLOURS)])
    bg = lerp(fg, (22, 26, 28), 0.82)
    img = Image.new("RGB", (8, 8), bg)
    px = img.load()
    for y in range(1, 7):
        for x in range(1, 4):
            if rnd.random() < 0.55:
                px[x, y] = fg
                px[7 - x, y] = fg
    return img


USERS = ["mossfern", "quillbyte", "tinkerwren", "ashpaw", "lumenkit", "petalforge", "bramblejack", "pixelwhit",
         "sootmoth", "dewdrop_dev", "orbit_owl", "willowstep", "corvel", "fernhollow", "starling88", "nimbus_tea", "tidemark"]


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    flav = ART / "2026-11-30-flavour" / "stills"
    b2w2 = ART / "2026-11-30-b2w2" / "stills"
    shots = [(flav / "overworld_4k.png", "keepkin_willowstep", (1920, 1080)),
             (flav / "battle_4k.png", "keepkin_battle", (1920, 1080)),
             (b2w2 / "overworld_S_4k.png", "keepkin_meadow", (1280, 720)),
             (b2w2 / "battle_S_4k.png", "keepkin_battle_classic", (1280, 720)),
             (b2w2 / "overworld_L_4k.png", "keepkin_meadow_large", (1280, 720))]
    for src, name, size in shots:
        Image.open(src).convert("RGB").resize(size, Image.LANCZOS).save(OUT / f"{name}.jpg", quality=90, optimize=True)
    for name in list(SCENES) + list(VARIANTS):
        cover(name).save(OUT / f"cover_{name}.png")
    for u in USERS:
        avatar(u).save(OUT / f"avatar_{u}.png")
    print("assets in", OUT)


if __name__ == "__main__":
    main()
