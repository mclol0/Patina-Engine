"""Patina Studio design tokens: the single source for colours, type, spacing and radii.

Writes:
  ../mockups/tokens.css   CSS custom properties used by every mockup (dark + light)
  ../tokens.json          the same values for tools and for the egui theme
and prints the WCAG contrast table that design-system.md quotes.

Run:  python docs/studio-design/tools/tokens.py
"""
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent

# --------------------------------------------------------------------------------------------- colour
# Calm neutral greys with a faint green-grey cast, a verdigris accent (editing, selection, focus) and a
# copper accent (Play, brand, "changed from default"). Status colours are tuned per theme.
DARK = {
    "bg.app": "#131617",        # title bar, menu bar, status bar
    "bg.canvas": "#0E1011",     # behind the viewport, between docked panels
    "bg.panel": "#1A1E20",      # side panels, inspector
    "bg.raised": "#22272A",     # cards, section headers, toolbar pills
    "bg.sunken": "#121517",     # text inputs, code editor, wells
    "bg.overlay": "#2A3033",    # menus, popovers, tooltips, hover cards
    "bg.hover": "#2B3236",
    "bg.pressed": "#343C40",
    "bg.selected": "#183D37",   # selected row / tile / tab background
    "border.subtle": "#252B2E",  # dividers inside panels
    "border.default": "#343B3F",  # panel and card edges
    "border.control": "#65727A",  # input / control boundary (3:1 against bg.panel)
    "border.strong": "#8A979E",
    "text.primary": "#ECEFEF",
    "text.secondary": "#B4BDC0",
    "text.tertiary": "#919CA0",
    "text.disabled": "#5C666A",
    "text.on-accent": "#08201B",
    "text.on-copper": "#211006",
    "accent": "#3DBEA3",        # verdigris
    "accent.hover": "#5BCEB5",
    "accent.pressed": "#2CA48B",
    "accent.text": "#62D5BC",   # verdigris used as text / links / icons on panels
    "accent.subtle": "#183D37",
    "copper": "#DA8A52",        # Play, brand, modified markers
    "copper.hover": "#E79D69",
    "copper.pressed": "#C4763F",
    "copper.text": "#EBA477",
    "copper.subtle": "#3A2618",
    "success": "#5CC777",
    "warning": "#EDB548",
    "error": "#F2705F",
    "info": "#68B2F2",
    "success.subtle": "#1B3523",
    "warning.subtle": "#3A2E14",
    "error.subtle": "#3D1D1A",
    "info.subtle": "#172E42",
    "focus": "#9BEBD8",         # 2 px focus ring, 2 px offset
    "selection.text": "#235A50",  # selected text in inputs / code
    "viewport.grid": "rgba(12,30,20,0.22)",
    "viewport.chunk": "rgba(12,30,20,0.45)",
    "gizmo.x": "#FF8A5C",
    "gizmo.y": "#5CC8FF",
    "syntax.keyword": "#E39A6B",
    "syntax.event": "#62D5BC",
    "syntax.string": "#B5D98A",
    "syntax.number": "#E8C26A",
    "syntax.type": "#8CC4F5",
    "syntax.name": "#ECEFEF",
    "syntax.call": "#C9B3F0",
    "syntax.comment": "#8E999D",
}

LIGHT = {
    "bg.app": "#E4E8E8",
    "bg.canvas": "#CDD4D5",
    "bg.panel": "#F6F7F7",
    "bg.raised": "#FFFFFF",
    "bg.sunken": "#FFFFFF",
    "bg.overlay": "#FFFFFF",
    "bg.hover": "#E9EDED",
    "bg.pressed": "#DCE2E3",
    "bg.selected": "#D3EEE7",
    "border.subtle": "#E3E7E8",
    "border.default": "#D0D6D8",
    "border.control": "#7E8A91",
    "border.strong": "#66737A",
    "text.primary": "#192022",
    "text.secondary": "#465258",
    "text.tertiary": "#5B686E",
    "text.disabled": "#9EA8AC",
    "text.on-accent": "#FFFFFF",
    "text.on-copper": "#FFFFFF",
    "accent": "#157C6A",
    "accent.hover": "#106B5B",
    "accent.pressed": "#0C5A4D",
    "accent.text": "#11705F",
    "accent.subtle": "#D3EEE7",
    "copper": "#B0561F",
    "copper.hover": "#9C4A19",
    "copper.pressed": "#873F14",
    "copper.text": "#9E4C1A",
    "copper.subtle": "#F8E6D9",
    "success": "#26803E",
    "warning": "#9A6200",
    "error": "#C2362B",
    "info": "#2466B5",
    "success.subtle": "#DDF1E2",
    "warning.subtle": "#FBEFD4",
    "error.subtle": "#FBE3E0",
    "info.subtle": "#DFEBF9",
    "focus": "#0B6E5E",
    "selection.text": "#BFE6DC",
    "viewport.grid": "rgba(12,30,20,0.20)",
    "viewport.chunk": "rgba(12,30,20,0.42)",
    "gizmo.x": "#E2551F",
    "gizmo.y": "#1F86D6",
    "syntax.keyword": "#A44E17",
    "syntax.event": "#0F6E5D",
    "syntax.string": "#3E7A12",
    "syntax.number": "#8A5A00",
    "syntax.type": "#1F5FA8",
    "syntax.name": "#192022",
    "syntax.call": "#6D45B0",
    "syntax.comment": "#5F6B70",
}

# ----------------------------------------------------------------------------------- type & metrics
TYPE = {
    "font.ui": '"Inter", "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif',
    "font.code": '"JetBrains Mono", "Cascadia Code", "Cascadia Mono", Consolas, monospace',
    # name: (size px, line height px, weight)
    "display": (28, 36, 650),
    "title": (20, 28, 620),
    "heading": (16, 22, 620),
    "body": (15, 22, 400),
    "label": (14, 20, 500),
    "small": (13, 18, 400),
    "caption": (12, 16, 500),
    "code": (14, 22, 400),
}
SPACE = {"0": 0, "1": 4, "2": 8, "3": 12, "4": 16, "5": 20, "6": 24, "8": 32, "10": 40, "12": 48}
RADIUS = {"xs": 3, "sm": 5, "md": 7, "lg": 10, "xl": 14, "pill": 999}
SIZE = {
    "control.sm": 28, "control.md": 34, "control.lg": 40,
    "icon.sm": 16, "icon.md": 20, "icon.lg": 24,
    "header": 52, "menubar": 32, "statusbar": 28, "toolbar": 44, "tab": 36, "row": 32,
    "panel.min": 248, "panel.default": 304, "inspector.default": 336, "focus.width": 2, "focus.offset": 2,
}
SHADOW = {
    "dark": {
        "e1": "0 1px 2px rgba(0,0,0,.35)",
        "e2": "0 4px 12px rgba(0,0,0,.35), 0 1px 3px rgba(0,0,0,.30)",
        "e3": "0 12px 32px rgba(0,0,0,.45), 0 2px 6px rgba(0,0,0,.30)",
    },
    "light": {
        "e1": "0 1px 2px rgba(20,32,34,.10)",
        "e2": "0 4px 12px rgba(20,32,34,.12), 0 1px 3px rgba(20,32,34,.10)",
        "e3": "0 12px 32px rgba(20,32,34,.18), 0 2px 6px rgba(20,32,34,.10)",
    },
}


# ------------------------------------------------------------------------------------------ contrast
def _lin(c):
    c /= 255
    return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4


def luminance(hex_):
    h = hex_.lstrip("#")
    r, g, b = (int(h[i:i + 2], 16) for i in (0, 2, 4))
    return 0.2126 * _lin(r) + 0.7152 * _lin(g) + 0.0722 * _lin(b)


def contrast(a, b):
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


# (foreground, background, use, minimum)
PAIRS = [
    ("text.primary", "bg.panel", "body text on panels", 4.5),
    ("text.primary", "bg.app", "menu / status text", 4.5),
    ("text.primary", "bg.sunken", "input and code text", 4.5),
    ("text.primary", "bg.overlay", "menus, tooltips", 4.5),
    ("text.primary", "bg.selected", "selected row text", 4.5),
    ("text.secondary", "bg.panel", "secondary text, field labels", 4.5),
    ("text.secondary", "bg.raised", "secondary text on cards", 4.5),
    ("text.tertiary", "bg.panel", "hints, units, metadata", 4.5),
    ("text.tertiary", "bg.app", "status bar metadata", 4.5),
    ("accent.text", "bg.panel", "links, active tab label", 4.5),
    ("accent.text", "bg.sunken", "event names in code", 4.5),
    ("copper.text", "bg.panel", "modified marker text", 4.5),
    ("text.on-accent", "accent", "primary button label", 4.5),
    ("text.on-copper", "copper", "Play button label", 4.5),
    ("success", "bg.panel", "success text", 4.5),
    ("warning", "bg.panel", "warning text", 4.5),
    ("error", "bg.panel", "error text", 4.5),
    ("info", "bg.panel", "info text", 4.5),
    ("error", "bg.sunken", "error text in code", 4.5),
    ("border.control", "bg.panel", "input boundary (non-text)", 3.0),
    ("border.control", "bg.sunken", "input boundary vs its fill", 3.0),
    ("focus", "bg.panel", "focus ring vs panel", 3.0),
    ("focus", "bg.raised", "focus ring vs cards", 3.0),
    ("focus", "bg.app", "focus ring vs header", 3.0),
    ("accent", "bg.panel", "selected tile ring, toggles", 3.0),
]
SYNTAX = ["syntax.keyword", "syntax.event", "syntax.string", "syntax.number", "syntax.type", "syntax.call",
          "syntax.comment"]


def table():
    rows = ["| Pair | Use | Dark | Light | Target |", "|---|---|---|---|---|"]
    for fg, bg, use, minimum in PAIRS:
        d, l = contrast(DARK[fg], DARK[bg]), contrast(LIGHT[fg], LIGHT[bg])
        flag = lambda v: f"{v:.1f}:1" + ("" if v >= minimum else " **FAIL**")
        rows.append(f"| `{fg}` on `{bg}` | {use} | {flag(d)} | {flag(l)} | {minimum}:1 |")
    for s in SYNTAX:
        d, l = contrast(DARK[s], DARK["bg.sunken"]), contrast(LIGHT[s], LIGHT["bg.sunken"])
        rows.append(f"| `{s}` on `bg.sunken` | code | {d:.1f}:1 | {l:.1f}:1 | 4.5:1 |")
    return "\n".join(rows)


def css_name(k):
    return "--" + k.replace(".", "-")


def write_css():
    out = ["/* Generated by tools/tokens.py. Do not edit by hand. */", ":root {"]
    out.append(f"  --font-ui: {TYPE['font.ui']};")
    out.append(f"  --font-code: {TYPE['font.code']};")
    for k, v in TYPE.items():
        if isinstance(v, tuple):
            out.append(f"  --type-{k}: {v[2]} {v[0]}px/{v[1]}px var(--font-ui);")
    out[-1:] = out[-1:]
    for k, v in SPACE.items():
        out.append(f"  --space-{k}: {v}px;")
    for k, v in RADIUS.items():
        out.append(f"  --radius-{k}: {v}px;")
    for k, v in SIZE.items():
        out.append(f"  --size-{k.replace('.', '-')}: {v}px;")
    out.append("}")
    for theme, pal in (("dark", DARK), ("light", LIGHT)):
        out.append(f'[data-theme="{theme}"] {{')
        out.append(f"  color-scheme: {theme};")
        for k, v in pal.items():
            out.append(f"  {css_name(k)}: {v};")
        for k, v in SHADOW[theme].items():
            out.append(f"  --shadow-{k}: {v};")
        out.append("}")
    (ROOT / "mockups" / "tokens.css").write_text("\n".join(out) + "\n", encoding="utf-8")


def write_json():
    data = {
        "color": {"dark": DARK, "light": LIGHT},
        "type": {k: ({"size": v[0], "line": v[1], "weight": v[2]} if isinstance(v, tuple) else v)
                 for k, v in TYPE.items()},
        "space": SPACE, "radius": RADIUS, "size": SIZE, "shadow": SHADOW,
    }
    (ROOT / "tokens.json").write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    write_css()
    write_json()
    print(table())
