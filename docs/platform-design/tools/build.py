"""Build and render the Patina platform mockups (web hub + desktop client).

    python docs/platform-design/tools/build.py               # pages + every PNG
    python docs/platform-design/tools/build.py html          # pages only
    python docs/platform-design/tools/build.py render discover.png
    python docs/platform-design/tools/make_assets.py         # refresh sample art, covers, avatars first

It reuses the Patina Studio design system read-only: docs/studio-design/mockups/tokens.css and studio.css,
the Studio icon set, and the Studio render pipeline (headless Edge or Chrome). Platform-only icons live
in docs/platform-design/icons in the same 24 px / 1.75 px style.

Template shorthands (besides the Studio ones: {i:name 18}, {logo 24}, <!--INCLUDE x-->, <!--IF v-->):
    {av:mossfern} / {av:mossfern sm}   a fictional user's pixel avatar
    {{a:library}}                      " active" on the page whose <!--ACTIVE library--> matches
"""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent                                   # docs/platform-design
STUDIO = ROOT.parent / "studio-design"
MOCK = ROOT / "mockups"
SRC = MOCK / "src"

sys.dont_write_bytecode = True
sys.path.insert(0, str(STUDIO / "tools"))
import build as studio  # noqa: E402  (Studio pipeline: browser(), logo(), variant_blocks(), optimise())

# (template[:variant], theme, png, width, height, scale)
PAGES = [
    ("discover", "dark", "discover.png", 1920, 1080, 1),
    ("game-detail", "dark", "game-detail.png", 1920, 1080, 1),
    ("game-detail:launching", "dark", "play-launching.png", 1920, 1080, 1),
    ("creator-publish", "dark", "creator-publish.png", 1920, 1080, 1),
    ("desktop-library", "dark", "desktop-library.png", 1920, 1080, 1),
    ("desktop-create", "dark", "desktop-create.png", 1920, 1080, 1),
    ("preview", "dark", "preview.png", 1920, 1080, 1),   # last: it embeds the others
]


def sprite():
    out = ['<svg xmlns="http://www.w3.org/2000/svg" style="display:none" aria-hidden="true">']
    for folder in (STUDIO / "icons", ROOT / "icons"):
        for f in sorted(folder.glob("*.svg")):
            body = re.sub(r"^<svg[^>]*>|</svg>\s*$", "", f.read_text(encoding="utf-8").strip())
            out.append(f'<symbol id="i-{f.stem}" viewBox="0 0 24 24">{body}</symbol>')
    out.append("</svg>")
    return "\n".join(out)


def known_icons():
    return {f.stem for d in (STUDIO / "icons", ROOT / "icons") for f in d.glob("*.svg")}


def build_html():
    css = "\n".join((p).read_text(encoding="utf-8") for p in
                    (STUDIO / "mockups" / "tokens.css", STUDIO / "mockups" / "studio.css", MOCK / "platform.css"))
    head, spr, icons = f"<style>\n{css}</style>\n", sprite(), known_icons()

    def icon(m):
        name, size = m.group(1), m.group(2)
        if name not in icons:
            raise SystemExit(f"unknown icon {name!r}")
        return f'<svg class="i{" i" + size if size else ""}" aria-hidden="true"><use href="#i-{name}"/></svg>'

    def av(m):
        cls = "avatar" + (f" {m.group(2)}" if m.group(2) else "")
        return f'<img class="{cls}" src="assets/avatar_{m.group(1)}.png" alt="">'

    built = 0
    for tpl in sorted(SRC.glob("*.html")):
        text = tpl.read_text(encoding="utf-8")
        text = re.sub(r"<!--INCLUDE ([a-z0-9-]+)-->",
                      lambda m: (SRC / "partials" / f"{m.group(1)}.html").read_text(encoding="utf-8"), text)
        active = re.search(r"<!--ACTIVE ([a-z0-9-]+)-->", text)
        text = re.sub(r"\{\{a:([a-z0-9-]+)\}\}", lambda m: " active" if active and m.group(1) == active.group(1) else "", text)
        text = text.replace("<!--HEAD-->", head).replace("<!--SPRITE-->", spr)
        text = re.sub(r"\{i:([a-z0-9-]+)(?: (\d+))?\}", icon, text)
        text = re.sub(r"\{logo(?: (\d+))?\}", studio.logo, text)
        text = re.sub(r"\{av:([a-z0-9_]+)(?: (sm|lg|xl))?\}", av, text)
        for page, theme, *_ in PAGES:
            if page.partition(":")[0] != tpl.stem:
                continue
            html = studio.variant_blocks(text, page.partition(":")[2]).replace('data-theme="dark"', f'data-theme="{theme}"', 1)
            (MOCK / studio.html_name(page, theme)).write_text(html, encoding="utf-8")
            built += 1
    print("built", built, "pages")


def render(only=None):
    studio.MOCK, studio.RENDERS = MOCK, ROOT          # reuse the Studio renderer with platform paths
    studio.render([p for p in PAGES if not only or p[2] in only or p[0] in only])


if __name__ == "__main__":
    what = sys.argv[1] if len(sys.argv) > 1 else "all"
    if what in ("all", "html"):
        build_html()
    if what in ("all", "render"):
        render(sys.argv[2:] or None)
