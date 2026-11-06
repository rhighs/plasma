#!/usr/bin/env python3
"""Vectorize a black-and-white glyph render into a clean single-colour SVG.

Trims the render to its ink bounds with ImageMagick, traces it with potrace, then rewrites
potrace's output into a normalised SVG whose viewBox is expressed at a fixed unit height so
downstream lockups can scale it predictably.
"""

import argparse
import pathlib
import re
import subprocess

PATH_RE = re.compile(r"<path\b[^>]*?\bd=\"([^\"]+)\"", re.DOTALL)


def run(*args, binary=False):
    result = subprocess.run(args, capture_output=True, check=True)
    return result.stdout if binary else result.stdout.decode()


def trace(source, target_height, color, fuzz, threshold, turdsize, alphamax, opttolerance):
    """Return (svg_text, ink_width, ink_height) in source pixels."""
    trimmed = run(
        "magick",
        str(source),
        "-fuzz",
        f"{fuzz}%",
        "-trim",
        "+repage",
        "png:-",
        binary=True,
    )
    geometry = (
        subprocess.run(
            ["magick", "-", "-format", "%w %h", "info:"],
            input=trimmed,
            capture_output=True,
            check=True,
        )
        .stdout.decode()
        .strip()
    )
    width_px, height_px = (int(value) for value in geometry.split())

    bitmap = subprocess.run(
        [
            "magick",
            "-",
            "-colorspace",
            "Gray",
            "-threshold",
            f"{threshold}%",
            "-type",
            "bilevel",
            "pbm:-",
        ],
        input=trimmed,
        capture_output=True,
        check=True,
    ).stdout

    traced = subprocess.run(
        [
            "potrace",
            "-s",
            "--alphamax",
            str(alphamax),
            "--turdsize",
            str(turdsize),
            "--opttolerance",
            str(opttolerance),
            "-o",
            "-",
            "-",
        ],
        input=bitmap,
        capture_output=True,
        check=True,
    ).stdout.decode()

    paths = PATH_RE.findall(traced)
    if not paths:
        raise SystemExit("potrace produced no paths")

    # potrace emits path data in tenths of a pixel with a y-flip; normalise it to the
    # requested unit height so every exported glyph shares one coordinate convention.
    scale = target_height / height_px
    view_height = target_height
    view_width = width_px * scale
    body = "\n".join(f'<path d="{data}"/>' for data in paths)
    svg = (
        '<svg xmlns="http://www.w3.org/2000/svg" '
        f'viewBox="0 0 {view_width:.2f} {view_height:.2f}" '
        f'width="{view_width:.2f}" height="{view_height:.2f}">'
        f'<g transform="translate(0,{view_height:.2f}) scale({scale * 0.1:.6f},{-scale * 0.1:.6f})" '
        f'fill="{color}" stroke="none">{body}</g></svg>\n'
    )
    return svg, width_px, height_px


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--input", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--color", default="#0A0A0A")
    parser.add_argument("--height", type=float, default=1000.0, help="viewBox height in units")
    parser.add_argument("--fuzz", type=float, default=12.0)
    parser.add_argument("--threshold", type=float, default=50.0)
    parser.add_argument("--turdsize", type=int, default=12)
    parser.add_argument("--alphamax", type=float, default=1.0)
    parser.add_argument("--opttolerance", type=float, default=0.2)
    args = parser.parse_args()

    svg, width_px, height_px = trace(
        args.input,
        args.height,
        args.color,
        args.fuzz,
        args.threshold,
        args.turdsize,
        args.alphamax,
        args.opttolerance,
    )
    pathlib.Path(args.out).write_text(svg)
    ratio = width_px / height_px
    print(f"{args.out}: ink {width_px}x{height_px}px  aspect {ratio:.4f}")


if __name__ == "__main__":
    main()
