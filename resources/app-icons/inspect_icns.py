#!/usr/bin/env python3
"""List the resolutions in an `.icns`, and fail if any are missing.

A tool for first telling whether an app icon that "looks low resolution" is caused by our
assets or by the receiving side. It runs with the standard library only.

    python3 resources/app-icons/inspect_icns.py [path/to/icon.icns]

Returns 0 if it has every resolution macOS looks up, and 1 if any are missing.
"""

import struct
import sys
from pathlib import Path

DEFAULT = Path(__file__).resolve().parents[2] / "src-tauri" / "icons" / "icon.icns"

# OSType -> (the actual pixel count this slot represents, description).
SLOTS = {
    "is32": (16, "16x16 legacy RGB"),
    "il32": (32, "32x32 legacy RGB"),
    "ih32": (48, "48x48 legacy RGB"),
    "it32": (128, "128x128 legacy RGB"),
    "ic04": (16, "16x16 ARGB"),
    "ic05": (32, "32x32 ARGB"),
    "icp4": (16, "16x16"),
    "icp5": (32, "32x32"),
    "icp6": (64, "64x64"),
    "ic07": (128, "128x128"),
    "ic08": (256, "256x256"),
    "ic09": (512, "512x512"),
    "ic10": (1024, "512x512@2x"),
    "ic11": (32, "16x16@2x"),
    "ic12": (64, "32x32@2x"),
    "ic13": (256, "128x128@2x"),
    "ic14": (512, "256x256@2x"),
}
# Types stored as compressed RGB / ARGB. They have no dimensions in a header, so the content
# cannot confirm them and the size the type claims has to be trusted. Other types hold PNG or JPEG 2000.
HEADERLESS = {"is32", "il32", "ih32", "it32", "ic04", "ic05"}
# Auxiliary chunks that are not images, so they are left out of the resolution tally.
NON_IMAGE = {"s8mk", "l8mk", "h8mk", "t8mk", "TOC ", "icnV", "info", "name", "sbtp", "slct"}

# The sizes macOS actually looks up. If one is missing, the icon is enlarged and blurry
# when shown at that size.
REQUIRED = (16, 32, 64, 128, 256, 512)

# Sizes that are nice to have but do not fail when missing. Finder's largest view and the Dock's
# magnification look them up, but **an app that only has a 512 master cannot make them** —
# filling them by enlarging adds no resolution, and macOS's default of using 512 is more honest
# (2026-09-07, as instructed in CYBERNEURA-DEV-686).
OPTIONAL = (1024,)


def read_entries(data, path):
    """Yield (OSType, content) from the start in order. Stops with SystemExit if broken."""
    if data[:4] != b"icns":
        raise SystemExit(f"{path}: not an icns file")
    declared = struct.unpack(">I", data[4:8])[0]
    # If the length declared in the header disagrees with the file length, there is no telling
    # how much is genuine.
    if declared != len(data):
        raise SystemExit(
            f"{path}: header says {declared} bytes but the file is {len(data)}"
        )
    offset = 8
    while offset < declared:
        # Leftover bytes mean the file was truncated. Silently skipping them would miss gaps.
        if offset + 8 > declared:
            raise SystemExit(f"{path}: {declared - offset} trailing bytes at {offset}")
        ostype = data[offset : offset + 4].decode("latin1")
        length = struct.unpack(">I", data[offset + 4 : offset + 8])[0]
        if length < 8 or offset + length > declared:
            raise SystemExit(f"{path}: broken entry {ostype!r} at offset {offset}")
        yield ostype, data[offset + 8 : offset + length]
        offset += length


def png_size(body):
    # IHDR's width and height are bytes 16..24. Passing a truncated file to unpack after checking
    # only the magic raises an exception, so check the length too before reading.
    if len(body) < 24 or body[:8] != b"\x89PNG\r\n\x1a\n":
        return None
    return struct.unpack(">II", body[16:24])


def _jp2_boxes(data):
    """Yield the JP2 boxes as (type, content). A length of 0 / 1 means "to the end"."""
    offset = 0
    while offset + 8 <= len(data):
        length = struct.unpack(">I", data[offset : offset + 4])[0]
        boxtype = data[offset + 4 : offset + 8]
        if length == 0:
            length = len(data) - offset
        elif length == 1:
            # A 64-bit length. It does not occur at icon sizes, so it is not followed.
            return
        if length < 8 or offset + length > len(data):
            return
        yield boxtype, data[offset + 8 : offset + length]
        offset += length


def jp2_size(body):
    """The dimensions of a JPEG 2000. Modern icns slots hold PNG or JPEG 2000."""
    if body[:12] == b"\x00\x00\x00\x0cjP  \r\n\x87\n":
        for boxtype, content in _jp2_boxes(body):
            if boxtype != b"jp2h":
                continue
            for subtype, subcontent in _jp2_boxes(content):
                # ihdr has the height first, the reverse of PNG, so swap them on return.
                if subtype == b"ihdr" and len(subcontent) >= 8:
                    height, width = struct.unpack(">II", subcontent[:8])
                    return width, height
        return None
    # A raw codestream (SOC + SIZ). The dimensions are Xsiz/Ysiz minus the origin.
    if body[:4] == b"\xff\x4f\xff\x51" and len(body) >= 24:
        xsiz, ysiz, xosiz, yosiz = struct.unpack(">IIII", body[8:24])
        return xsiz - xosiz, ysiz - yosiz
    return None


def image_size(body):
    size = png_size(body)
    # Check explicitly so that a broken PNG returning (0, 0) is not reread as JPEG 2000.
    return size if size is not None else jp2_size(body)


def describe(ostype, body):
    """Return (a display string, the pixel count this entry supplies or None)."""
    slot = SLOTS.get(ostype)
    actual = image_size(body)
    if slot is None:
        return (f"{actual[0]}x{actual[1]}" if actual else "unknown type"), None
    expected, label = slot
    if actual is None:
        # If a type that should have dimensions cannot be read, that size cannot be relied on.
        if ostype in HEADERLESS:
            return f"{label:<20} headerless", expected
        return f"{label:<20} UNREADABLE", None
    if actual != (expected, expected):
        return f"{label:<20} {actual[0]}x{actual[1]} MISMATCH", None
    return f"{label:<20} {actual[0]}x{actual[1]}", expected


def main():
    path = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT
    try:
        data = path.read_bytes()
    except OSError as exc:
        raise SystemExit(f"{path}: {exc.strerror}")

    covered = set()
    print(f"{path} ({len(data)} bytes)")
    for ostype, body in read_entries(data, path):
        if ostype in NON_IMAGE:
            print(f"  {ostype}  {len(body):>7} bytes  (not an image)")
            continue
        shape, size = describe(ostype, body)
        print(f"  {ostype}  {len(body):>7} bytes  {shape}")
        if size is not None:
            covered.add(size)

    missing = [size for size in REQUIRED if size not in covered]
    absent_optional = [size for size in OPTIONAL if size not in covered]
    print(f"\ncovered: {', '.join(str(s) for s in sorted(covered))}")
    if absent_optional:
        print(f"absent (optional): {', '.join(str(s) for s in absent_optional)}")
    if missing:
        print(f"missing: {', '.join(str(s) for s in missing)}")
        return 1
    print("every required size is present")
    return 0


if __name__ == "__main__":
    sys.exit(main())
