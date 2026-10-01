#!/usr/bin/env python3
"""Outline a wordmark into a standalone SVG so the file carries no font dependency.

Mirrors the varco brand pack: Inter SemiBold 600, outlined with fontTools, normalised so
the lowercase x-height is 100 units and the baseline sits at y = 0 in a y-down viewBox.
"""

import argparse
import json
import pathlib

from fontTools.misc.transform import Transform
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

X_HEIGHT = 100.0


def layout(font, glyph_set, text, tracking):
    """Return (glyph_name, x_offset) pairs plus the total advance."""
    cmap = font.getBestCmap()
    hmtx = font["hmtx"]
    placed = []
    pen_x = 0.0
    for char in text:
        name = cmap[ord(char)]
        placed.append((name, pen_x))
        pen_x += hmtx[name][0] + tracking
    return placed, pen_x - tracking if text else 0.0


def outline(font, glyph_set, placed, scale):
    """Outline every glyph into one y-down path and return (path, bounds)."""
    svg_pen = SVGPathPen(glyph_set, ntos=lambda v: f"{v:.1f}")
    bounds = BoundsPen(glyph_set)
    for name, x in placed:
        # Font units are y-up; flip into the y-down SVG space and normalise the scale.
        transform = Transform(scale, 0, 0, -scale, x * scale, 0)
        glyph_set[name].draw(TransformPen(svg_pen, transform))
        glyph_set[name].draw(TransformPen(bounds, transform))
    return svg_pen.getCommands(), bounds.bounds


def build(font_path, text, tracking, color):
    font = TTFont(font_path)
    glyph_set = font.getGlyphSet()
    scale = X_HEIGHT / font["OS/2"].sxHeight

    placed, advance = layout(font, glyph_set, text, tracking)
    path, (x_min, y_min, x_max, y_max) = outline(font, glyph_set, placed, scale)

    # A hair of padding keeps antialiased edges from sitting flush against the viewBox.
    pad = X_HEIGHT * 0.02
    width = advance * scale
    view_box = (
        f"{x_min - pad:.2f} {y_min - pad:.2f} "
        f"{x_max - x_min + 2 * pad:.2f} {y_max - y_min + 2 * pad:.2f}"
    )
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" '
        f'viewBox="{view_box}" width="{x_max - x_min:.2f}" height="{y_max - y_min:.2f}">'
        f'<path d="{path}" fill="{color}"/></svg>'
    )
    return svg, {
        "text": text,
        "advance_units": advance,
        "scale": scale,
        "x_height": X_HEIGHT,
        "ink_height": y_max - y_min,
        "ink_width": x_max - x_min,
        "view_box": view_box,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--font", required=True)
    parser.add_argument("--text", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--color", default="#18181B")
    parser.add_argument("--tracking", type=float, default=0.0, help="font units")
    parser.add_argument("--metrics", help="optional path to write layout metrics as JSON")
    args = parser.parse_args()

    svg, metrics = build(args.font, args.text, args.tracking, args.color)
    pathlib.Path(args.out).write_text(svg)
    print(f"{args.out}: {metrics['ink_width']:.1f} x {metrics['ink_height']:.1f}")
    if args.metrics:
        pathlib.Path(args.metrics).write_text(json.dumps(metrics, indent=2) + "\n")


if __name__ == "__main__":
    main()
