"""Regenerate the optional SQL editor fonts with FontTools 4.60.2."""

from pathlib import Path

from fontTools.ttLib import TTFont


FONT_DIR = Path(__file__).resolve().parent
SPACING = {"Wide": 0.04, "Extra Wide": 0.08}

for style, spacing in SPACING.items():
    family = f"DataStudio Mono {style}"
    postscript_name = family.replace(" ", "") + "-Regular"
    with TTFont(FONT_DIR / "JetBrainsMono-Regular.ttf", recalcTimestamp=False) as font:
        extra_width = round(font["head"].unitsPerEm * spacing)
        metrics = font["hmtx"].metrics
        for glyph, (advance, bearing) in metrics.items():
            if advance:
                metrics[glyph] = (advance + extra_width, bearing)
        font["OS/2"].recalcAvgCharWidth(font)

        renamed = {
            1: family,
            3: postscript_name,
            4: family,
            6: postscript_name,
            16: family,
            18: family,
            21: family,
        }
        names = font["name"]
        for record in names.names:
            if record.nameID in renamed:
                record.string = renamed[record.nameID]
        font.save(FONT_DIR / f"{postscript_name}.ttf")
