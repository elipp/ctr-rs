# /// script
# requires-python = ">=3.10"
# dependencies = ["fonttools"]
# ///
"""Carves the game's sans fonts (`CtrRsSans-<Style>.ttf`, which `font.rs` and `lib.rs` load) out
of any font: static weights, only the scripts asked for, renamed. A modified font may not keep a
reserved or trademarked name (OFL), so the family is always ours.

    uv run tools/carve_font.py --info SomeFont.ttf   # axes, weights, scripts, license
    uv run tools/carve_font.py SomeFont[wght].ttf    # into crates/client/fonts
    uv run tools/carve_font.py Some-Regular.ttf Some-Medium.ttf Some-SemiBold.ttf   # static cuts

Then point `font::REGULAR_TTF` at `CtrRsSans-Regular.ttf` and rebuild.
"""

import argparse
import sys
from pathlib import Path

from fontTools.subset import Options, Subsetter
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

FAMILY = "ctr-rs Sans"
FILE_FAMILY = "CtrRsSans"
OUT = Path(__file__).resolve().parent.parent / "crates/client/fonts"
STYLES = {"Thin": 100, "ExtraLight": 200, "Light": 300, "Regular": 400, "Medium": 500,
          "SemiBold": 600, "Bold": 700, "ExtraBold": 800, "Black": 900}

# Roughly Google Fonts' subsets of the same names.
SCRIPTS = {
    "latin": [(0x0000, 0x00FF), (0x0131, 0x0131), (0x0152, 0x0153), (0x02BB, 0x02BC),
              (0x02C6, 0x02C6), (0x02DA, 0x02DA), (0x02DC, 0x02DC), (0x0304, 0x0304),
              (0x0308, 0x0308), (0x0329, 0x0329), (0x2000, 0x206F), (0x20AC, 0x20AC),
              (0x2122, 0x2122), (0x2191, 0x2191), (0x2193, 0x2193), (0x2212, 0x2212),
              (0x2215, 0x2215), (0xFEFF, 0xFEFF), (0xFFFD, 0xFFFD)],
    "latin-ext": [(0x0100, 0x02BA), (0x02BD, 0x02C5), (0x02C7, 0x02CC), (0x02CE, 0x02D7),
                  (0x02DD, 0x02FF), (0x0300, 0x036F), (0x1D00, 0x1DBF), (0x1E00, 0x1EFF),
                  (0x2020, 0x20CF), (0x2100, 0x214F), (0x2190, 0x21FF), (0x2C60, 0x2C7F),
                  (0xA720, 0xA7FF)],
    "greek": [(0x0370, 0x03FF), (0x1F00, 0x1FFF)],
    "cyrillic": [(0x0400, 0x052F), (0x1C80, 0x1C8F), (0x2DE0, 0x2DFF), (0xA640, 0xA69F)],
}
# The game's own text: if one is missing, a name or a chat line shows a box.
MUST_HAVE = "AaÄäÖöÅåÜüßÉéÑñŁłŽžČčŐőİğ€–—…‘’“”•©"


def unicodes(scripts: list[str]) -> set[int]:
    return {c for s in scripts for lo, hi in SCRIPTS[s] for c in range(lo, hi + 1)}


def style_of(weight: int) -> str:
    return min(STYLES, key=lambda s: abs(STYLES[s] - weight))


def name(font: TTFont, id_: int) -> str:
    record = font["name"].getName(id_, 3, 1, 0x409) or font["name"].getDebugName(id_)
    return str(record) if record else "-"


def info(path: Path, scripts: list[str]) -> None:
    font = TTFont(path)
    cmap = font.getBestCmap()
    print(f"{path.name}: {name(font, 4)}, {len(cmap)} characters, {path.stat().st_size // 1024} KB")
    if "fvar" in font:
        for axis in font["fvar"].axes:
            print(f"  axis {axis.axisTag}: {axis.minValue:g}..{axis.maxValue:g}, "
                  f"default {axis.defaultValue:g}")
    else:
        weight = font["OS/2"].usWeightClass
        print(f"  static, weight {weight} ({style_of(weight)})")
    for script in SCRIPTS:
        wanted = unicodes([script])
        print(f"  {script}: {len(wanted & cmap.keys())}/{len(wanted)}")
    missing = [c for c in MUST_HAVE if ord(c) not in cmap]
    print(f"  missing of {MUST_HAVE}: {''.join(missing) or 'none'}")
    print(f"  copyright: {name(font, 0)}")
    print(f"  trademark: {name(font, 7)}")
    print(f"  license: {name(font, 13)[:200]}")
    license_ = name(font, 13) + name(font, 14)
    if not any(s in license_ for s in ("Open Font License", "openfontlicense", "scripts.sil.org/OFL",
                                       "Apache License", "apache.org/licenses")):
        print("  !! not OFL or Apache: check the license before shipping it")


def carve(font: TTFont, style: str, weight: int, pins: dict[str, float], wanted: set[int]) -> TTFont:
    if "fvar" in font:
        axes = {a.axisTag: a for a in font["fvar"].axes}
        full = {tag: a.defaultValue for tag, a in axes.items()} | pins
        if "wght" in axes:
            a = axes["wght"]
            if not a.minValue <= weight <= a.maxValue:
                sys.exit(f"{style} ({weight}) is out of the font's weights, {a.minValue:g}..{a.maxValue:g}")
            full["wght"] = weight
        font = instancer.instantiateVariableFont(font, full)

    options = Options()
    options.layout_features = ["*"]
    options.name_IDs = [0, 13, 14]
    options.notdef_outline = True
    subsetter = Subsetter(options)
    subsetter.populate(unicodes=wanted & font.getBestCmap().keys())
    subsetter.subset(font)

    postscript = f"{FILE_FAMILY}-{style}"
    # Legacy apps know only Regular/Bold/Italic in a family: the rest are families of their own.
    family, subfamily = (FAMILY, style) if style == "Regular" else (f"{FAMILY} {style}", "Regular")
    for id_, value in {1: family, 2: subfamily, 3: f"{postscript};carved",
                       4: f"{FAMILY} {style}", 6: postscript, 16: FAMILY, 17: style}.items():
        font["name"].setName(value, id_, 3, 1, 0x409)
    font["OS/2"].usWeightClass = weight
    return font


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("sources", nargs="+", type=Path,
                        help="a variable font, or static cuts (their weight picks their style)")
    parser.add_argument("--info", action="store_true", help="only describe the sources")
    parser.add_argument("--styles", default="Regular,Medium,SemiBold",
                        help=f"of {','.join(STYLES)}; a static cut of another weight is skipped")
    parser.add_argument("--scripts", default="latin,latin-ext", help=f"of {','.join(SCRIPTS)}")
    parser.add_argument("--pin", action="append", default=[], metavar="AXIS=VALUE",
                        help="a variable font's other axes (default: their defaults), e.g. wdth=90")
    parser.add_argument("--out", type=Path, default=OUT)
    args = parser.parse_args()

    scripts = args.scripts.split(",")
    for script in scripts:
        if script not in SCRIPTS:
            sys.exit(f"no script {script!r}: {', '.join(SCRIPTS)}")
    if args.info:
        for path in args.sources:
            info(path, scripts)
        return

    styles = args.styles.split(",")
    for style in styles:
        if style not in STYLES:
            sys.exit(f"no style {style!r}: {', '.join(STYLES)}")
    pins = {}
    for pin in args.pin:
        tag, _, value = pin.partition("=")
        pins[tag] = float(value)
    wanted = unicodes(scripts)

    jobs = []
    if len(args.sources) == 1 and "fvar" in TTFont(args.sources[0]):
        jobs = [(args.sources[0], style) for style in styles]
    else:
        for path in args.sources:
            style = style_of(TTFont(path)["OS/2"].usWeightClass)
            if style in styles:
                jobs.append((path, style))
            else:
                print(f"skipped {path.name}: {style} is not asked for")
        if missing := set(styles) - {style for _, style in jobs}:
            print(f"!! no source for {', '.join(sorted(missing))}")

    for path, style in jobs:
        font = carve(TTFont(path), style, STYLES[style], pins, wanted)
        out = args.out / f"{FILE_FAMILY}-{style}.ttf"
        font.save(out)
        cmap = font.getBestCmap()
        missing = "".join(c for c in MUST_HAVE if ord(c) not in cmap)
        print(f"{out}: {out.stat().st_size // 1024} KB, {len(cmap)} characters"
              + (f", missing {missing}" if missing else ""))


if __name__ == "__main__":
    main()
