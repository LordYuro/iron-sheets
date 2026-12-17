#!/usr/bin/env python3
"""Builds crates/ui-egui/assets/fonts/SymbolFallback-Subset.ttf: the last fallback font of every egui text family.

usage: scripts/symbol-fallback-font.py <dir with the Noto .ttf files> [--list]

It holds the task boxes and chess pieces (U+2610-2612, U+2654-265F) and every character of Typst's `sym` module
(codex) that egui's default fonts do not cover (also the ones the Typst math font has: it is missing without the
typst feature and in the plain Proportional/Monospace families), taken from the Noto fonts
listed in SOURCES in that order, subset with fontTools (no hinting, no layout tables) and merged into one font.
--list prints the code points per source font for scripts/licenses/bundled.txt.
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.merge import Merger
from fontTools.ttLib import TTFont

REPO = Path(__file__).resolve().parent.parent
CARGO = Path.home() / ".cargo/registry/src/index.crates.io-1949cf8c6b5b557f"
EGUI_FONTS = ["Ubuntu-Light.ttf", "Hack-Regular.ttf", "NotoEmoji-Regular.ttf", "emoji-icon-font.ttf"]
SOURCES = [
    "NotoSansMath-Regular.ttf",
    "NotoSansSymbols2-Regular.ttf",
    "NotoSansSymbols-Regular.ttf",
    "NotoMusic-Regular.ttf",
    "NotoSans-Regular.ttf",
    "NotoSansHebrew-Regular.ttf",
    "NotoSansArmenian-Regular.ttf",
    "NotoSansArabic-Regular.ttf",
    "NotoSansNKo-Regular.ttf",
    "NotoSansBengali-Regular.ttf",
    "NotoSansTamil-Regular.ttf",
    "NotoSansKhmer-Regular.ttf",
    "NotoSansWancho-Regular.ttf",
]
KEEP = {"cmap", "glyf", "loca", "head", "hhea", "hmtx", "maxp", "name", "post", "OS/2"}
OUT = REPO / "crates/ui-egui/assets/fonts/SymbolFallback-Subset.ttf"


def cmap(font):
    out = set()
    for t in font["cmap"].tables:
        out |= set(t.cmap)
    return out


def main():
    src = Path(sys.argv[1])
    have = set()
    for f in EGUI_FONTS:
        have |= cmap(TTFont(next(CARGO.glob("epaint_default_fonts-0.38.*")) / "fonts" / f))
    codex = next(CARGO.glob("codex-0.3.*")) / "src/modules/sym.txt"
    want = {ord(c) for c in codex.read_text() if ord(c) > 127} - have
    want |= set(range(0x2610, 0x2613)) | set(range(0x2654, 0x2660))
    parts = []
    for name in SOURCES:
        font = TTFont(src / name)
        got = sorted(want & cmap(font))
        if not got:
            continue
        want -= set(got)
        opts = subset.Options()
        opts.hinting = False
        opts.desubroutinize = True
        opts.layout_features = []
        opts.name_IDs = ["*"]
        sub = subset.Subsetter(opts)
        sub.populate(unicodes=got)
        sub.subset(font)
        for t in list(font.keys()):
            if t not in KEEP and t != "GlyphOrder":
                del font[t]
        font["OS/2"].version = 4
        font["post"].formatType = 2.0
        path = OUT.with_name(name + ".part")
        font.save(path)
        parts.append(path)
        if "--list" in sys.argv:
            print(f"{name} {font['head'].fontRevision:.3f}: " + ",".join(f"U+{c:04X}" for c in got))
    merged = Merger().merge(parts)
    for rec in merged["name"].names:
        if rec.nameID in (1, 4, 16):
            rec.string = "Iron Sheets Symbol Fallback"
        elif rec.nameID == 6:
            rec.string = "IronSheetsSymbolFallback"
    merged.save(OUT)
    for p in parts:
        p.unlink()
    if want:
        print("not covered: " + " ".join(f"U+{c:04X}" for c in sorted(want)))


if __name__ == "__main__":
    main()
