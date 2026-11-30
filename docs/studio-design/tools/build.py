"""Build and render the Patina Studio mockups.

    python docs/studio-design/tools/build.py            # html + render + sheets (uses committed assets)
    python docs/studio-design/tools/build.py prepare    # rebuild mockups/assets from the game art first
    python docs/studio-design/tools/build.py html       # only expand mockups/src/*.html -> mockups/*.html
    python docs/studio-design/tools/build.py render     # only render PNGs (needs Edge or Chrome)
    python docs/studio-design/tools/build.py atlas      # icon atlases for egui (icons/atlas, see tools/atlas.py)

Templates in mockups/src use three shorthands, expanded at build time so every built page is standalone:
    {i:name}  or {i:name 16}   an inline <svg> that references the icon sprite (icons/*.svg)
    {logo} / {logo 28}         the Patina mark
    <!--HEAD-->                tokens.css + studio.css inlined, plus the icon sprite
Built pages load no fonts, scripts or styles from the network; images are relative files in mockups/assets.
"""
import os
import re
import subprocess
import sys
import shutil
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent                      # docs/studio-design
MOCK = ROOT / "mockups"
SRC = MOCK / "src"
ASSETS = MOCK / "assets"
ICONS = ROOT / "icons"
RENDERS = ROOT                          # PNGs live next to the docs
ART = Path(os.environ.get("PATINA_ART", ROOT.parents[2] / "MonsterGame" / "assets" / "art-tests"))

# (template[:variant], theme, output png, logical width, height, device scale factor)
PAGES = [
    ("map-workspace", "dark", "map-workspace-dark.png", 1920, 1080, 1),
    ("map-workspace", "light", "map-workspace-light.png", 1920, 1080, 1),
    ("map-workspace:inspector", "dark", "map-workspace-inspector-dark.png", 1920, 1080, 1),
    ("map-workspace:inspector", "light", "map-workspace-inspector-light.png", 1920, 1080, 1),
    ("map-workspace", "dark", "map-workspace-dark@2x.png", 1920, 1080, 2),
    ("map-workspace-compact", "dark", "map-workspace-compact-dark.png", 1024, 640, 1),
    ("script-editor", "dark", "script-editor-dark.png", 1920, 1080, 1),
    ("script-editor", "light", "script-editor-light.png", 1920, 1080, 1),
    ("script-editor:broken-play", "dark", "script-editor-broken-play-dark.png", 1920, 1080, 1),
    ("start-screen", "dark", "start-screen-dark.png", 1920, 1080, 1),
    ("explorer", "dark", "explorer-map-dark.png", 1920, 1080, 1),
    ("explorer:script", "dark", "explorer-script-dark.png", 1920, 1080, 1),
    ("explorer:sprite", "dark", "explorer-sprite-dark.png", 1920, 1080, 1),
    ("explorer:compact", "dark", "explorer-compact-dark.png", 1024, 640, 1),
]
# Sheets render last: the contact sheet embeds the PNGs above and the icon sheet.
SHEETS = [("icons-sheet", "dark", "icons-sheet.png", 1600, 900, 1), ("preview", "dark", "preview.png", 1920, 1080, 1)]


def html_name(page, theme):
    stem, _, variant = page.partition(":")
    return f"{stem}-{variant}-{theme}.html" if variant else f"{stem}-{theme}.html"


# ------------------------------------------------------------------------------------------- icons
def icon_sprite():
    out = ['<svg xmlns="http://www.w3.org/2000/svg" style="display:none" aria-hidden="true">']
    for f in sorted(ICONS.glob("*.svg")):
        body = re.sub(r"^<svg[^>]*>|</svg>\s*$", "", f.read_text(encoding="utf-8").strip())
        # Stroke and fill come from the .i class (studio.css) so a page can switch an icon to filled.
        out.append(f'<symbol id="i-{f.stem}" viewBox="0 0 24 24">{body}</symbol>')
    out.append("</svg>")
    return "\n".join(out)


def icon_ref(m):
    name, size = m.group(1), m.group(2)
    if not (ICONS / f"{name}.svg").exists():
        raise SystemExit(f"unknown icon {name!r}")
    cls = f"i i{size}" if size else "i"
    return f'<svg class="{cls}" aria-hidden="true"><use href="#i-{name}"/></svg>'


def logo(m):
    s = m.group(1) or "24"
    return (f'<svg class="logo" width="{s}" height="{s}" viewBox="0 0 24 24" aria-label="Patina">'
            '<defs><linearGradient id="pg" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="#C46F36"/>'
            '<stop offset=".55" stop-color="#B8865A"/><stop offset="1" stop-color="#3DBEA3"/></linearGradient></defs>'
            '<rect width="24" height="24" rx="6.5" fill="url(#pg)"/>'
            '<path d="M8.6 18.2V7.4a2.6 2.6 0 0 1 2.6-2.6h1.6a4 4 0 0 1 0 8H8.6" fill="none" stroke="#fff" '
            'stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"/>'
            '<circle cx="16.2" cy="17.2" r="1.7" fill="#E9FFF8"/></svg>')


def variant_blocks(text, variant):
    """Keep <!--IF name-->...<!--ELSE-->...<!--ENDIF--> branches for the page variant. Blocks may nest.
    `name` may list several variants (`a|b`); `default` means the page without a variant."""
    out, stack = [], []          # stack of (branch_is_active, parent_active, else_seen)
    active = True
    for part in re.split(r"(<!--IF [a-z0-9|-]+-->|<!--ELSE-->|<!--ENDIF-->)", text):
        if part.startswith("<!--IF "):
            names = part[7:-3].split("|")
            hit = variant in names or ("default" in names and not variant)
            stack.append((hit, active))
            active = active and hit
        elif part == "<!--ELSE-->":
            hit, parent = stack[-1]
            active = parent and not hit
        elif part == "<!--ENDIF-->":
            _, active = stack.pop()
        elif active:
            out.append(part)
    if stack:
        raise SystemExit("unbalanced <!--IF--> blocks")
    return "".join(out)


def build_html():
    css = (MOCK / "tokens.css").read_text(encoding="utf-8") + "\n" + (MOCK / "studio.css").read_text(encoding="utf-8")
    head = f"<style>\n{css}</style>\n"
    sprite = icon_sprite()
    built = []
    for tpl in sorted(SRC.glob("*.html")):
        text = tpl.read_text(encoding="utf-8")
        text = re.sub(r"<!--INCLUDE ([a-z0-9-]+)-->",
                      lambda m: (SRC / "partials" / f"{m.group(1)}.html").read_text(encoding="utf-8"), text)
        grid = "".join(f'<div class="cell"><div class="big">{{i:{f.stem} 24}}</div><div class="sm">{{i:{f.stem} 16}}</div>'
                       f'<div class="nm">{f.stem}</div></div>' for f in sorted(ICONS.glob("*.svg")))
        text = text.replace("<!--ICON-GRID-->", grid)
        text = text.replace("<!--HEAD-->", head).replace("<!--SPRITE-->", sprite)
        text = re.sub(r"\{i:([a-z0-9-]+)(?: (\d+))?\}", icon_ref, text)
        text = re.sub(r"\{logo(?: (\d+))?\}", logo, text)
        pages = sorted({(p[0], p[1]) for p in PAGES + SHEETS if p[0].partition(":")[0] == tpl.stem}) or [(tpl.stem, "dark")]
        for page, theme in pages:
            html = variant_blocks(text, page.partition(":")[2])
            html = html.replace('data-theme="dark"', f'data-theme="{theme}"', 1)
            out = MOCK / html_name(page, theme)
            out.write_text(html, encoding="utf-8")
            built.append(out)
    print("built", len(built), "pages")


# ------------------------------------------------------------------------------------------ render
def browser():
    for p in (r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
              r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
              r"C:\Program Files\Google\Chrome\Application\chrome.exe",
              shutil.which("msedge") or "", shutil.which("chromium") or "", shutil.which("google-chrome") or ""):
        if p and Path(p).exists():
            return p
    raise SystemExit("no Edge or Chrome found")


def render(pages):
    exe = browser()
    RENDERS.mkdir(exist_ok=True)
    profile = tempfile.mkdtemp(prefix="patina-render-")
    try:
        for stem, theme, png, w, h, dsf in pages:
            html = (MOCK / html_name(stem, theme)).resolve()
            out = (RENDERS / png).resolve()
            cmd = [exe, "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
                   f"--user-data-dir={profile}", f"--window-size={w},{h}", f"--force-device-scale-factor={dsf}",
                   "--virtual-time-budget=3000", "--run-all-compositor-stages-before-draw",
                   f"--screenshot={out}", html.as_uri()]
            subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=120)
            optimise(out)
            print("rendered", png)
    finally:
        shutil.rmtree(profile, ignore_errors=True)


def optimise(png):
    try:
        from PIL import Image
    except ImportError:
        return
    im = Image.open(png).convert("RGB")
    im.save(png, optimize=True)


# ----------------------------------------------------------------------------------------- prepare
def prepare():
    """Copy the game art the mockups use into mockups/assets (native resolution, nearest-neighbour)."""
    from PIL import Image, ImageDraw

    # The editor viewport needs a raw map frame. The later flavour still (2026-11-30-flavour) bakes in game UI
    # (a dialogue card and a location badge) and 4K post effects, so the viewport keeps the b2w2 S still.
    b2w2 = ART / "2026-11-30-b2w2"
    still_path = b2w2 / "stills" / "overworld_S_4k.png"
    print("overworld still:", still_path)
    ASSETS.mkdir(parents=True, exist_ok=True)
    still4k = Image.open(still_path).convert("RGBA")
    k = still4k.width // 640
    still = still4k.resize((still4k.width // k, still4k.height // k), Image.NEAREST)   # back to native 640x360

    S = b2w2 / "S"
    t = 32
    tall = [Image.open(S / "tiles" / f"S_tallgrass32_tile_{i:02d}.png").convert("RGBA") for i in range(16)]
    path = [Image.open(S / "tiles" / f"S_path32_tile_{i:02d}.png").convert("RGBA") for i in range(16)]
    grass = tall[6]                                         # plain-grass Wang tile of the tall-grass set
    tree = Image.open(S / "S_tree64x96.png").convert("RGBA")
    npc = Image.open(ART / "2026-11-30-4k" / "A_player_64_3.png").convert("RGBA")   # south-facing villager

    def content_box(img):
        return img.getchannel("A").point(lambda v: 255 if v > 8 else 0).getbbox()

    def place(canvas, img, fx, fy):
        x0, _, x1, y1 = content_box(img)
        canvas.alpha_composite(img, (int(round(fx - (x0 + x1) / 2)), int(round(fy - y1))))

    def shadow(canvas, cx, cy, w, h, alpha=72):
        layer = Image.new("RGBA", canvas.size)
        ImageDraw.Draw(layer).ellipse([cx - w / 2, cy - h / 2, cx + w / 2, cy + h / 2], fill=(18, 60, 28, alpha))
        canvas.alpha_composite(layer)

    # Extend the 640x360 camera frame to a 640x544 editing canvas: 64 px of meadow above, 120 px below.
    top, bottom = 64, 120
    W, H = 640, 360 + top + bottom
    scene = Image.new("RGBA", (W, H))
    for y in range(0, H, t):
        for x in range(0, W, t):
            scene.alpha_composite(grass, (x, y))
    # Sprites that cross the frame edges are drawn whole underneath so the still continues seamlessly.
    # Positions are the still's own layout (tile units, foot pivot), shifted by `top`.
    extra = [(tree, 7.9, 2.7), (tree, 8.3, 12.3), (tree, 1.2, 14.6), (tree, 16.6, 14.9), (tree, 12.9, 13.7)]
    for img, fx, fy in sorted(extra, key=lambda e: e[2]):
        place(scene, img, fx * t, fy * t + top)
    scene.alpha_composite(still, (0, top))
    # Trees in the lower margin sit in front of the frame's bottom edge (Y-sorted by foot).
    for img, fx, fy in sorted(extra[1:], key=lambda e: e[2]):
        if fy * t > 360:
            place(scene, img, fx * t, fy * t + top)
    # The guide NPC (Rowan) on the cottage path.
    nx, ny = 4.5 * t, 8.15 * t + top
    x0, _, x1, _ = content_box(npc)
    shadow(scene, nx, ny - t * 0.06, (x1 - x0) * 0.8, t * 0.28)
    place(scene, npc, nx, ny)
    scene.save(ASSETS / "scene.png")
    print("scene.png", scene.size, "npc foot", (nx, ny))

    # Tiles: the path set's grass is shifted onto the tall-grass set's green (as the game compositor does).
    from collections import Counter

    def dominant(img):
        return Counter(p[:3] for p in img.getdata() if p[3] > 0).most_common(1)[0][0]

    ref = dominant(grass)
    src = dominant(path[6]) if dominant(path[6])[1] > dominant(path[6])[0] + 10 else dominant(path[12])
    delta = tuple(r - s for r, s in zip(ref, src))
    for i, im in enumerate(path):
        px = [((min(255, max(0, r + delta[0])), min(255, max(0, g + delta[1])), min(255, max(0, b + delta[2])), a)
               if a and g > r + 10 and g > b + 10 else (r, g, b, a)) for r, g, b, a in im.getdata()]
        out = Image.new("RGBA", im.size)
        out.putdata(px)
        out.save(ASSETS / f"tile_path_{i:02d}.png")
        tall[i].save(ASSETS / f"tile_tall_{i:02d}.png")
    print("path grass delta", delta)

    npc.crop(content_box(npc)).save(ASSETS / "npc_rowan.png")
    for name in ("S_player64_south.png", "S_follower48_south.png", "S_cottage128.png", "S_tree64x96.png",
                 "S_battle_front128.png"):
        im = Image.open(S / name).convert("RGBA")
        im.crop(content_box(im)).save(ASSETS / name.replace("S_", "").lower())

    # Thumbnails for the start screen and the help preview.
    battle4k = Image.open(b2w2 / "stills" / "battle_S_4k.png").convert("RGB")
    battle4k.resize((640, 360), Image.LANCZOS).save(ASSETS / "thumb_battle.png")
    overL = Image.open(b2w2 / "stills" / "overworld_L_4k.png").convert("RGB")
    overL = overL.resize((overL.width // 3, overL.height // 3), Image.NEAREST)          # native 1280x720
    overL.crop((40, 150, 680, 510)).save(ASSETS / "thumb_adventure.png")
    still.convert("RGB").save(ASSETS / "thumb_sample.png")

    # File explorer mocks: Rowan's 8-direction turnaround (one shared crop box keeps the frames aligned),
    # Nana Wren and a few props from the flavour pass.
    turns = [Image.open(ART / "2026-11-30-4k" / f"A_player_64_{i}.png").convert("RGBA") for i in range(8)]
    boxes = [content_box(t) for t in turns]
    union = (min(b[0] for b in boxes) - 2, min(b[1] for b in boxes) - 2, max(b[2] for b in boxes) + 2, max(b[3] for b in boxes) + 2)
    for i, t in enumerate(turns):
        t.crop(union).save(ASSETS / f"rowan_turn_{i}.png")
    flavour = ART / "2026-11-30-flavour"
    for src, name in ((flavour / "characters" / "elder64_south.png", "nana_wren.png"),
                      (flavour / "overworld" / "bench64x48.png", "bench.png"),
                      (flavour / "overworld" / "willow_small96x128.png", "willow_small.png"),
                      (flavour / "overworld" / "cottage_mustard160x144.png", "cottage_mustard.png")):
        im = Image.open(src).convert("RGBA")
        im.crop(content_box(im)).save(ASSETS / name)
    print("assets ready in", ASSETS, "turnaround box", union)


if __name__ == "__main__":
    what = sys.argv[1] if len(sys.argv) > 1 else "all"
    if what == "prepare":
        prepare()
        sys.exit()
    if what == "atlas":
        sys.dont_write_bytecode = True
        sys.path.insert(0, str(HERE))
        import atlas
        atlas.main()
        sys.exit()
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(HERE))
    import tokens
    tokens.write_css()
    tokens.write_json()
    if what in ("all", "html"):
        build_html()
    if what in ("all", "render"):
        only = sys.argv[2:] if len(sys.argv) > 2 else None
        pages = [p for p in PAGES + SHEETS if not only or p[2] in only or p[0] in only]
        render(pages)
