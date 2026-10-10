#!/usr/bin/env python3
"""Render the supercode brand pack from the two masters.

Inputs (both are masters, neither is edited here):
  design/assets/supercode-glyph-source.png   the supplied glyph render
  design/brand/logo/svg/supercode-wordmark-*.svg   Inter SemiBold outlined by wordmark.py

Outputs mirror the varco pack: logo SVG masters + PNG exports, a favicon suite, social
assets, and the README banner composited from the generated paper plate plus the lockup.

Run `python3 design/build_brand.py` from the repository root.
"""

import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
DESIGN = ROOT / "design"
ASSETS = DESIGN / "assets"
BRAND = DESIGN / "brand"
LOGO_SVG = BRAND / "logo" / "svg"
LOGO_PNG = BRAND / "logo" / "png"
FAVICON = BRAND / "favicon"
SOCIAL = BRAND / "social"

PRIMARY = "#0A0A0A"
INK = "#18181B"
WHITE = "#FFFFFF"

# Lockup construction, following the varco pack: glyph H = 1.33 x wordmark x-height,
# gap = 0.4 x glyph H, shared baseline.
GLYPH_HEIGHT = 133.0
LOCKUP_GAP = 53.2
X_HEIGHT = 100.0

GLYPH_MASTER = ASSETS / "supercode-glyph-source.png"
GLYPH_SVG = LOGO_SVG / "supercode-glyph-primary.svg"
BANNER_PLATE = ASSETS / "supercode-banner-plate.png"
BANNER = ROOT / "docs" / "assets" / "banner.png"
BANNER_JPEG = ROOT / "docs" / "assets" / "banner.jpg"

SVG_OPEN = re.compile(r"<svg\b([^>]*)>", re.DOTALL)
VIEW_BOX = re.compile(r'viewBox="([^"]+)"')


def render(svg_text, out, height=None, width=None):
    """Rasterise SVG text with rsvg-convert."""
    args = ["rsvg-convert"]
    if height is not None:
        args += ["-h", f"{height:.0f}"]
    if width is not None:
        args += ["-w", f"{width:.0f}"]
    out.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(args, input=svg_text.encode(), stdout=out.open("wb"), check=True)


def read_svg(path):
    """Return (view_box, inner) for an SVG file, where inner excludes the root <svg> tag."""
    text = path.read_text()
    match = VIEW_BOX.search(text)
    if not match:
        raise SystemExit(f"{path} has no viewBox")
    box = tuple(float(value) for value in match.group(1).replace(",", " ").split())
    open_tag = SVG_OPEN.search(text)
    inner = text[open_tag.end() : text.rindex("</svg>")]
    return box, inner


def place(view_box, x, y, height):
    """Transform that drops a master's content at (x, y) with its ink bottom on y."""
    _, _, width, source_height = view_box
    scale = height / source_height
    return f"translate({x:.2f},{y - height:.2f}) scale({scale:.6f})", width * scale


def lockup(glyph_box, glyph_inner, word_box, word_inner, color):
    """Build a lockup: glyph on the left, wordmark sharing the baseline."""
    glyph_transform, glyph_width = place(glyph_box, 0.0, 0.0, GLYPH_HEIGHT)
    word_x = glyph_width + LOCKUP_GAP
    word_transform = (
        f"translate({word_x - word_box[0]:.2f},{-word_box[1]:.2f})"
    )

    left = min(0.0, word_x + word_box[0] - word_box[0])
    right = word_x + word_box[2]
    top = min(-GLYPH_HEIGHT, word_box[1])
    bottom = max(0.0, word_box[1] + word_box[3])
    pad = GLYPH_HEIGHT * 0.5
    view = (
        f"{left - pad:.2f} {top - pad:.2f} "
        f"{right - left + 2 * pad:.2f} {bottom - top + 2 * pad:.2f}"
    )
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" '
        f'viewBox="{view}" width="{right - left + 2 * pad:.2f}" '
        f'height="{bottom - top + 2 * pad:.2f}">'
        f'<g transform="{glyph_transform}" fill="{color}">{glyph_inner}</g>'
        f'<g transform="{word_transform}" fill="{color}">{word_inner}</g>'
        "</svg>\n"
    )


def glyph_svg(glyph_box, glyph_inner, color):
    _, _, width, height = glyph_box
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" '
        f'viewBox="0 0 {width:.2f} {height:.2f}" width="{width:.2f}" height="{height:.2f}">'
        f'<g fill="{color}">{glyph_inner}</g></svg>\n'
    )


def icon_svg(glyph_box, glyph_inner, size=512.0, inset=0.24, radius=0.22):
    """White glyph centred on a rounded primary tile."""
    glyph_width, glyph_height = glyph_box[2], glyph_box[3]
    inner = size * (1 - 2 * inset)
    scale = inner / glyph_height
    x = (size - glyph_width * scale) / 2
    y = (size - inner) / 2
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" '
        f'viewBox="0 0 {size:.0f} {size:.0f}" width="{size:.0f}" height="{size:.0f}">'
        f'<rect width="{size:.0f}" height="{size:.0f}" rx="{size * radius:.0f}" fill="{PRIMARY}"/>'
        f'<g transform="translate({x:.2f},{y:.2f}) scale({scale:.6f})" fill="{WHITE}">'
        f"{glyph_inner}</g></svg>\n"
    )


def main():
    if not GLYPH_MASTER.exists():
        raise SystemExit(f"missing glyph master: {GLYPH_MASTER}")

    print("vectorizing glyph master")
    subprocess.run(
        [
            "python3",
            str(DESIGN / "vectorize.py"),
            "--input",
            str(GLYPH_MASTER),
            "--out",
            str(LOGO_SVG / "supercode-glyph-ink.svg"),
            "--color",
            INK,
        ],
        check=True,
    )

    glyph_box, glyph_inner = read_svg(LOGO_SVG / "supercode-glyph-ink.svg")
    word_ink_box, word_ink_inner = read_svg(LOGO_SVG / "supercode-wordmark-ink.svg")
    word_white_box, word_white_inner = read_svg(LOGO_SVG / "supercode-wordmark-white.svg")

    masters = {
        "ink": (INK, glyph_inner, word_ink_box, word_ink_inner),
        "white": (WHITE, glyph_inner, word_white_box, word_white_inner),
    }
    for name, (color, inner, word_box, word_inner) in masters.items():
        (LOGO_SVG / f"supercode-glyph-{name}.svg").write_text(
            glyph_svg(glyph_box, inner, color)
        )
        (LOGO_SVG / f"supercode-lockup-{name}.svg").write_text(
            lockup(glyph_box, inner, word_box, word_inner, color)
        )

    print("exporting logo PNGs")
    for name in masters:
        glyph_text = (LOGO_SVG / f"supercode-glyph-{name}.svg").read_text()
        lockup_text = (LOGO_SVG / f"supercode-lockup-{name}.svg").read_text()
        for height in (256, 512, 1024):
            render(glyph_text, LOGO_PNG / f"supercode-glyph-{name}-h{height}.png", height)
        for height in (128, 256, 512):
            render(lockup_text, LOGO_PNG / f"supercode-lockup-{name}-h{height}.png", height)

    print("exporting favicon suite")
    icon = icon_svg(glyph_box, glyph_inner)
    (FAVICON / "icon.svg").write_text(icon)
    render(icon, FAVICON / "apple-touch-icon.png", 180)
    for size in (16, 32, 48):
        render(icon, FAVICON / f"favicon-{size}.png", size)
    for size in (192, 512):
        render(icon, FAVICON / f"icon-{size}.png", size)
    subprocess.run(
        ["magick"]
        + [str(FAVICON / f"favicon-{size}.png") for size in (16, 32, 48)]
        + [str(FAVICON / "favicon.ico")],
        check=True,
    )

    if BANNER_PLATE.exists():
        print("compositing README banner")
        render(LOGO_SVG / "supercode-lockup-ink.svg", DESIGN / "assets" / "tmp-lockup.png", height=190)
        BANNER.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [
                "magick",
                str(BANNER_PLATE),
                "-resize",
                "2000x667^",
                "-gravity",
                "center",
                "-extent",
                "2000x667",
                "(",
                str(DESIGN / "assets" / "tmp-lockup.png"),
                ")",
                "-gravity",
                "center",
                "-composite",
                "-quality",
                "92",
                str(BANNER),
            ],
            check=True,
        )
        (DESIGN / "assets" / "tmp-lockup.png").unlink()
        subprocess.run(
            ["magick", str(BANNER), "-quality", "92", str(BANNER_JPEG)], check=True
        )
        print(f"wrote {BANNER.relative_to(ROOT)} and {BANNER_JPEG.relative_to(ROOT)}")

    print("done")


if __name__ == "__main__":
    main()
