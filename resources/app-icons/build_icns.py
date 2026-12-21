#!/usr/bin/env python3
"""Build an `.icns` from PNGs (standard library only).

    python3 resources/app-icons/build_icns.py <master.png> <out.icns>
    python3 resources/app-icons/build_icns.py <masters-dir> <out.icns>

**Why write it ourselves**: macOS's `iconutil` / `sips` only run on macOS, and some
environments have neither Pillow nor ImageMagick. Defects in an icns show up as things like
"the icon is blurry in 1Password's permission dialog" (CYBERNEURA-DEV-686), so it is a problem
if the only way to fix them works on one particular OS.
Downscaling only handles integer power-of-two factors, so the average of each block is exactly
the right answer (there is no choice of interpolation to make). Colours are averaged after
premultiplying by alpha — the reason is in the comment in `downsample`.

The master is expected to be a 512x512 8-bit RGBA (colour type 6), non-interlaced PNG.
Anything else fails clearly instead of being worked around — silently producing a distorted
icon would be worse.

The slots written are the same ones `iconutil` makes from an `.iconset`:

    icp4 16   ic11 32(=16@2x)   icp5 32   ic12 64(=32@2x)
    ic07 128  ic13 256(=128@2x) ic08 256  ic14 512(=256@2x)  ic09 512

**Entries are ordered from the largest size down** (the reverse of `iconutil`). 1Password's SSH key
approval dialog does not pick a size; it scales the first entry of the icns to the display size, so a
16px first entry gets enlarged and blurry. macOS's usual paths (Finder / Dock / NSImage), which do pick
a size, do not depend on the order, so nothing is lost by reversing it.

**Only sizes up to the master's are written.** A 1024 made from a 512 master is an enlargement,
not resolution, so leaving it out is more honest, and Finder uses 512 when it is missing.
Conversely, a 1024 master also gets `ic10` (this repository's master is one).

**Masters drawn separately for each size can be passed.** If the first argument is a directory,
the `*<size>*.png` files in it (e.g. `icon-16.png`) go into the slots as they are.
A line 3% thick becomes 0.5px and disappears when 512 is shrunk to 16, so sometimes you want
artwork with thicker lines for the small sizes only (quickllm's
`resources/app-icons/generate.py` does that. CYBERNEURA-DEV-823).
A slot with no master of exactly its size is downscaled from the smallest larger master.
"""

from __future__ import annotations

import struct
import sys
import zlib
from pathlib import Path

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

# Slots and their side length (px). The same mapping as `iconutil` uses from an .iconset.
SLOTS: list[tuple[bytes, int]] = [
    (b"icp4", 16),
    (b"ic11", 32),
    (b"icp5", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
]


class Image:
    """8-bit RGBA pixels. `rows[y]` is one row of bytes (width * 4)."""

    def __init__(self, width: int, height: int, rows: list[bytearray]):
        self.width = width
        self.height = height
        self.rows = rows


def _chunks(data: bytes):
    """Yield the PNG chunks in order. Verifies both the lengths and the CRCs.

    Broken input fails with `ValueError`, not `struct.error` or `IndexError`
    — "never silently produce a distorted icon" is this script's promise, so
    input it cannot accept is refused on the spot with a name for the problem.
    """
    if not data.startswith(PNG_SIGNATURE):
        raise ValueError("not a PNG")
    offset = len(PNG_SIGNATURE)
    while offset < len(data):
        if offset + 8 > len(data):
            raise ValueError("truncated PNG (chunk header)")
        (length,) = struct.unpack(">I", data[offset : offset + 4])
        end = offset + 12 + length
        if end > len(data):
            raise ValueError("truncated PNG (chunk body)")
        kind = data[offset + 4 : offset + 8]
        payload = data[offset + 8 : offset + 8 + length]
        (declared,) = struct.unpack(">I", data[end - 4 : end])
        if zlib.crc32(kind + payload) & 0xFFFFFFFF != declared:
            raise ValueError(f"corrupt PNG ({kind.decode('ascii', 'replace')} chunk CRC)")
        yield kind, payload
        offset = end


def _unfilter(raw: bytes, width: int, height: int) -> list[bytearray]:
    """Undo the PNG row filters (all 5 types, per the spec)."""
    stride = width * 4
    rows: list[bytearray] = []
    previous = bytearray(stride)
    offset = 0
    for _ in range(height):
        filter_type = raw[offset]
        line = bytearray(raw[offset + 1 : offset + 1 + stride])
        offset += 1 + stride
        for index in range(stride):
            left = line[index - 4] if index >= 4 else 0
            up = previous[index]
            up_left = previous[index - 4] if index >= 4 else 0
            value = line[index]
            if filter_type == 0:
                pass
            elif filter_type == 1:
                value += left
            elif filter_type == 2:
                value += up
            elif filter_type == 3:
                value += (left + up) // 2
            elif filter_type == 4:
                # Paeth
                estimate = left + up - up_left
                da, db, dc = abs(estimate - left), abs(estimate - up), abs(estimate - up_left)
                if da <= db and da <= dc:
                    value += left
                elif db <= dc:
                    value += up
                else:
                    value += up_left
            else:
                raise ValueError(f"unknown PNG filter {filter_type}")
            line[index] = value & 0xFF
        rows.append(line)
        previous = line
    return rows


def read_png(path: Path) -> Image:
    data = path.read_bytes()
    header = None
    idat = bytearray()
    for kind, payload in _chunks(data):
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", payload)
        elif kind == b"IDAT":
            idat += payload
        elif kind == b"IEND":
            break
    if header is None:
        raise ValueError("PNG without IHDR")
    width, height, depth, colour, compression, filter_method, interlace = header
    if (depth, colour, compression, filter_method, interlace) != (8, 6, 0, 0, 0):
        raise ValueError(
            "expected an 8-bit RGBA, non-interlaced PNG "
            f"(got depth={depth} colour={colour} interlace={interlace})"
        )
    return Image(width, height, _unfilter(zlib.decompress(bytes(idat)), width, height))


def downsample(image: Image, size: int) -> Image:
    """Downscale by an integer factor. Fails if the factor is not an integer."""
    if image.width != image.height:
        raise ValueError("expected a square master")
    if size == image.width:
        return image
    if image.width % size:
        raise ValueError(f"{image.width} is not an integer multiple of {size}")
    factor = image.width // size
    area = factor * factor
    rows: list[bytearray] = []
    for y in range(size):
        line = bytearray(size * 4)
        sources = image.rows[y * factor : (y + 1) * factor]
        for x in range(size):
            start = x * factor * 4
            # **Colours are averaged after premultiplying by alpha.** Averaging raw RGB
            # mixes the colour left in transparent pixels (writers often put 0 there)
            # into the edges, and a dark outline appears when composited. At the end it is
            # divided back into the original (non-premultiplied) form.
            red = green = blue = alpha = 0
            for source in sources:
                for step in range(factor):
                    base = start + step * 4
                    a = source[base + 3]
                    red += source[base] * a
                    green += source[base + 1] * a
                    blue += source[base + 2] * a
                    alpha += a
            out = x * 4
            if alpha == 0:
                # A fully transparent block. The colour is meaningless, so fill it with 0.
                line[out : out + 4] = b"\x00\x00\x00\x00"
                continue
            # Round to nearest (truncating would darken the image with every downscale).
            line[out] = (red + alpha // 2) // alpha
            line[out + 1] = (green + alpha // 2) // alpha
            line[out + 2] = (blue + alpha // 2) // alpha
            line[out + 3] = (alpha + area // 2) // area
        rows.append(line)
    return Image(size, size, rows)


def write_png(image: Image) -> bytes:
    raw = bytearray()
    for row in image.rows:
        raw.append(0)  # No filter. Here readability wins over size
        raw += row
    def chunk(kind: bytes, payload: bytes) -> bytes:
        return (
            struct.pack(">I", len(payload))
            + kind
            + payload
            + struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF)
        )
    header = struct.pack(">IIBBBBB", image.width, image.height, 8, 6, 0, 0, 0)
    return (
        PNG_SIGNATURE
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )


def build_icns(masters: dict[int, Image]) -> bytes:
    """Build an icns from `{side: image}`.

    A slot uses the master of exactly its size if there is one, and otherwise is
    downscaled from the smallest larger master.
    """
    if not masters:
        raise ValueError("no masters given")
    largest = max(masters)
    # Skip slots larger than the master. Filling them would make the size "exist", but the
    # content would only be stretched artwork, no different from macOS enlarging it itself
    # (and worse, since it reads as "there is a 1024").
    usable = [(slot, size) for slot, size in SLOTS if size <= largest]
    if not usable:
        raise ValueError(f"masters are smaller than the smallest slot ({SLOTS[0][1]}px)")
    rendered: dict[int, bytes] = {}
    entries = bytearray()
    # Write largest first (for implementations that read only the first entry. See the module docstring)
    for slot, size in sorted(usable, key=lambda entry: entry[1], reverse=True):
        if size not in rendered:
            if size in masters:
                image = masters[size]
            else:
                source = min(s for s in masters if s >= size)
                image = downsample(masters[source], size)
            rendered[size] = write_png(image)
        payload = rendered[size]
        entries += slot + struct.pack(">I", len(payload) + 8) + payload
    return b"icns" + struct.pack(">I", len(entries) + 8) + bytes(entries)


def read_masters(source: Path) -> dict[int, Image]:
    """Read a single PNG, or a directory of per-size PNGs.

    The square check is done here. A master of exactly a slot's size goes into the
    slot without passing through `downsample`, so leaving the check to it would let
    an image such as 16x8 silently into the icns.
    """
    def load(path: Path) -> Image:
        image = read_png(path)
        if image.width != image.height:
            raise ValueError(
                f"{path} is {image.width}x{image.height}; masters must be square"
            )
        return image

    if source.is_file():
        image = load(source)
        return {image.width: image}
    paths = sorted(source.glob("*.png"))
    if not paths:
        raise ValueError(f"{source} has no *.png")
    masters: dict[int, Image] = {}
    for path in paths:
        image = load(path)
        if image.width in masters:
            raise ValueError(f"two masters claim {image.width}px (second: {path})")
        masters[image.width] = image
    return masters


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__)
        return 2
    masters = read_masters(Path(argv[1]))
    Path(argv[2]).write_bytes(build_icns(masters))
    largest = max(masters)
    written = sorted({size for _, size in SLOTS if size <= largest})
    # Report which sizes were used as is and which were made by downscaling,
    # so that "I drew a per-size image but the file name was wrong and it got
    # downscaled" gets noticed.
    detail = ", ".join(
        f"{size}{'' if size in masters else '*'}" for size in written
    )
    legend = "  (* = downsampled, no master at that size)" if "*" in detail else ""
    print(f"{argv[2]}: {detail}{legend}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
