#!/usr/bin/env python3
"""Generate the master icon artwork.

The glyph is "light spilling from an open doorway (a vertically symmetric trapezoid)", with the
prompt `>` cut out of it. `>` is not drawn as a line because thin lines vanish at 18pt in the menu bar.

Each use needs different margins and colours, so instead of reusing one image it outputs 4 kinds.

    python3 resources/app-icons/generate.py

Requires rsvg-convert (brew install librsvg).
"""

import subprocess
from pathlib import Path

OUT = Path(__file__).resolve().parent

PLATE = "#1e1e2e"
LIGHT = "#f2d5a0"

# The glyph. A trapezoid tall on the left (near) and short on the right (far) creates
# perspective. Symmetric about cy=50.
DOOR_NEAR_X, DOOR_FAR_X = 28.0, 74.0
DOOR_NEAR_H, DOOR_FAR_H = 68.0, 42.0
CHEVRON = (41.0, 17.0, 15.0, 11.0)  # x, width, half height, thickness

# Corner radius of the background, as a ratio of the background rectangle without margins,
# not of the whole canvas.
RADIUS_PERCENT = 20.0
# The share of the tray icon the glyph occupies. Height is what counts in the menu bar, so it
# is based on the long side.
TRAY_FILL_PERCENT = 88.0
# In the Windows app icon the glyph is enlarged to fill the background (CYBERNEURA-DEV-884).
# Making only the background full-bleed still looks small if the glyph is half the background.
# The dark background blends into Windows' dark taskbar, so what the eye sees is the glyph's size.
# The value is the glyph's long side (height) as a ratio of the background.
WIN_MARK_FILL_PERCENT = 86.0


def _doorway(cy=50.0):
    return (
        f"M {DOOR_NEAR_X} {cy - DOOR_NEAR_H / 2} "
        f"L {DOOR_FAR_X} {cy - DOOR_FAR_H / 2} "
        f"L {DOOR_FAR_X} {cy + DOOR_FAR_H / 2} "
        f"L {DOOR_NEAR_X} {cy + DOOR_NEAR_H / 2} Z"
    )


def _chevron(cy=50.0):
    a, w, h, t = CHEVRON
    pts = [
        (a + t / 2, cy - h),
        (a + w + t / 2, cy),
        (a + t / 2, cy + h),
        (a - t / 2, cy + h),
        (a + w - t / 2, cy),
        (a - t / 2, cy - h),
    ]
    return "M " + " L ".join(f"{x:.2f} {y:.2f}" for x, y in pts) + " Z"


# Combine the trapezoid and `>` into one path and make `>` a hole with evenodd.
# Overlaying a separate path in the background colour would not cut a hole in the alpha of the
# transparent tray artwork.
MARK = _doorway() + " " + _chevron()

MARK_BOX = (
    DOOR_NEAR_X,
    DOOR_FAR_X,
    50 - DOOR_NEAR_H / 2,
    50 + DOOR_NEAR_H / 2,
)


def _mark_transform(fill_percent):
    """A transform that centres the glyph on the background with its long side at `fill_percent`."""
    x0, x1, y0, y1 = MARK_BOX
    w, h = x1 - x0, y1 - y0
    s = fill_percent / max(w, h)
    tx = (100 - w * s) / 2 - x0 * s
    ty = (100 - h * s) / 2 - y0 * s
    return f"translate({tx:.3f},{ty:.3f}) scale({s:.4f})"


def svg_plate(margin_percent, mark_fill_percent=None):
    """Put the glyph on a rounded background.

    With `mark_fill_percent`, the glyph is enlarged to that ratio of the background and centred
    instead of keeping its original placement. Without it, the original placement is kept (the
    same look as macOS / favicon).
    """
    inner = 100 - 2 * margin_percent
    scale = inner / 100
    radius = RADIUS_PERCENT / 100 * inner
    mark_transform = (
        f' transform="{_mark_transform(mark_fill_percent)}"'
        if mark_fill_percent is not None
        else ""
    )
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" '
        'width="100" height="100">'
        f'<rect x="{margin_percent}" y="{margin_percent}" '
        f'width="{inner}" height="{inner}" '
        f'rx="{radius}" ry="{radius}" fill="{PLATE}"/>'
        f'<g transform="translate({margin_percent},{margin_percent}) scale({scale})">'
        f'<path d="{MARK}" fill="{LIGHT}" fill-rule="evenodd"{mark_transform}/>'
        "</g></svg>"
    )


def svg_tray():
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" '
        'width="100" height="100">'
        f'<g transform="{_mark_transform(TRAY_FILL_PERCENT)}">'
        f'<path d="{MARK}" fill="#000000" fill-rule="evenodd"/>'
        "</g></svg>"
    )


TARGETS = {
    # Only the macOS app icon has a margin around the background. Without it, it looks bigger
    # than other apps in the Dock.
    "astragal-mac-icon": (svg_plate(10.0), 1024),
    # The web one is full-bleed. The glyph placement is the same as macOS.
    "astragal-favicon": (svg_plate(0.0), 1024),
    # The Windows app icon (icon.ico). The background is full-bleed and the glyph is enlarged to fill it.
    "astragal-win-icon": (svg_plate(0.0, WIN_MARK_FILL_PERCENT), 1024),
    # For the macOS menu bar. Template images use only alpha, so a single colour + transparency.
    "tray-mac": (svg_tray(), 256),
    # The Windows tray has no concept of template images, so it stays in colour.
    "tray-win": (svg_plate(0.0), 256),
}


def main():
    for name, (markup, size) in TARGETS.items():
        svg_path = OUT / f"{name}.svg"
        png_path = OUT / f"{name}.png"
        svg_path.write_text(markup)
        subprocess.run(
            ["rsvg-convert", "-w", str(size), "-h", str(size),
             str(svg_path), "-o", str(png_path)],
            check=True,
        )
        print(f"{png_path.name} ({size}px)")


if __name__ == "__main__":
    main()
