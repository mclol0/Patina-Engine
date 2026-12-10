"""Regenerate the lending counter's native HarfBuzz glyph and cluster reference."""
import argparse
import ctypes as c
from ctypes.util import find_library
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLE = ROOT / "crates/engine/examples/polyglot_menu/reference.json"


class GlyphInfo(c.Structure):
    _fields_ = [(k, c.c_uint32) for k in ("codepoint", "mask", "cluster", "var1", "var2")]


class Position(c.Structure):
    _fields_ = [(k, c.c_int32) for k in ("x_advance", "y_advance", "x_offset", "y_offset", "var")]


def reference():
    lib = c.CDLL(find_library("harfbuzz"))
    ptr = c.c_void_p

    def bind(name, result, *args):
        fn = getattr(lib, f"hb_{name}")
        fn.restype = result
        fn.argtypes = args
        return fn

    blob_new = bind("blob_create_from_file", ptr, c.c_char_p)
    face_new = bind("face_create", ptr, ptr, c.c_uint)
    upem = bind("face_get_upem", c.c_uint, ptr)
    font_new = bind("font_create", ptr, ptr)
    set_ot = bind("ot_font_set_funcs", None, ptr)
    buffer_new = bind("buffer_create", ptr)
    add_utf8 = bind("buffer_add_utf8", None, ptr, c.c_char_p, c.c_int, c.c_uint, c.c_int)
    guess = bind("buffer_guess_segment_properties", None, ptr)
    shape = bind("shape", None, ptr, ptr, ptr, c.c_uint)
    infos = bind("buffer_get_glyph_infos", c.POINTER(GlyphInfo), ptr, c.POINTER(c.c_uint))
    positions = bind("buffer_get_glyph_positions", c.POINTER(Position), ptr, c.POINTER(c.c_uint))
    out = []
    for font, text in [("latin", "Library"), ("japanese", "図書館"), ("arabic", "المكتبة")]:
        path = ROOT / "testdata/fonts/modern" / f"{font}.ttf"
        blob = blob_new(bytes(path))
        face = face_new(blob, 0)
        ft = font_new(face)
        buf = buffer_new()
        set_ot(ft)
        source = text.encode("utf-8")
        add_utf8(buf, source, len(source), 0, len(source))
        guess(buf)
        shape(ft, buf, None, 0)
        n = c.c_uint()
        glyphs, pos = infos(buf, c.byref(n)), positions(buf, c.byref(n))
        origin = 0
        run = []
        for i in range(n.value):
            run.append([glyphs[i].codepoint, glyphs[i].cluster, pos[i].x_advance,
                        origin + pos[i].x_offset])
            origin += pos[i].x_advance
        out.append({"text": text, "units": upem(face), "glyphs": run})
        for name, value in [("buffer", buf), ("font", ft), ("face", face), ("blob", blob)]:
            bind(f"{name}_destroy", None, ptr)(value)
    return json.dumps(out, ensure_ascii=False, indent=2) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    data = reference()
    if args.check:
        if ORACLE.read_text() != data:
            raise SystemExit(f"Native HarfBuzz disagrees with {ORACLE}")
    else:
        ORACLE.write_text(data)
