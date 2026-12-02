"""Generate PuzilInlineMono-{Regular,Bold}.ttf: JetBrains Mono drawn at 0.875 of the size asked.

GPUI shapes a line at one font size, so inline code in a 16px message would be 16px
JetBrains Mono, which reads larger than the Figtree around it (x-height 550 vs 500,
and wider). Raising unitsPerEm shrinks every glyph and metric by the same factor
without touching outlines, so at 16px this family looks like 14px JetBrains Mono.
Hinting is dropped: its instructions assume the original em.

Run: uv run --with fonttools tools/gen_inline_mono.py <acorn>/crates/acorn-theme/fonts assets/fonts
"""
import sys
from pathlib import Path
from fontTools.ttLib import TTFont

SCALE = 0.875
FAMILY = "Puzil Inline Mono"

src, out = Path(sys.argv[1]), Path(sys.argv[2])
for style in ("Regular", "Bold"):
    f = TTFont(src / f"JetBrainsMono-{style}.ttf")
    f["head"].unitsPerEm = round(f["head"].unitsPerEm / SCALE)
    for t in ("fpgm", "prep", "cvt ", "gasp"):
        if t in f:
            del f[t]
    for g in f["glyf"].glyphs.values():
        if hasattr(g, "program"):
            g.program = None
    if hasattr(f["glyf"], "removeHinting"):
        f["glyf"].removeHinting()
    name = f["name"]
    full = f"{FAMILY} {style}" if style != "Regular" else FAMILY
    ps = f"{FAMILY.replace(' ', '')}-{style}"
    for rec in list(name.names):
        if rec.nameID in (16, 17, 21, 22):
            name.removeNames(nameID=rec.nameID)
    for nid, val in ((1, FAMILY), (2, style), (3, f"{ps};scaled {SCALE}"), (4, full), (6, ps)):
        name.setName(val, nid, 3, 1, 0x409)
        name.setName(val, nid, 1, 0, 0)
    f.save(out / f"PuzilInlineMono-{style}.ttf")
    print("wrote", out / f"PuzilInlineMono-{style}.ttf", f["head"].unitsPerEm)
