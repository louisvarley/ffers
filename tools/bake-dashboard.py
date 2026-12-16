#!/usr/bin/env python3
"""Make the glass dashboard's console picture from the owner's reference.

    python -I tools/bake-dashboard.py ../ffers-art-source/new/dashboard-reference.webp

The reference shows the console with readouts on it. This removes everything the
game draws itself (keys, ship, time, lamps, speeds, contacts, clock, scan, bars),
paints one long glass screen where the separate key caps were, cuts the console
out of its black backdrop and writes
assets/Dashboard/glass/console-flight.png.

Coordinates below are pixels of the 2000 x 666 reference. `glass_dash.rs` uses
the same layout: design x = 0.64 x, design y = 0.64 y - 26.4.
"""
import random
import sys
from pathlib import Path
import math

from PIL import Image, ImageDraw

SIZE = (2000, 666)
SCALE = 0.64
# Design rows the picture covers (glass_dash's VIS and the console's last row).
FIRST_ROW, LAST_ROW = 66.0, 300.0
OUT_SIZE = (2560, 468)
# The cyan line along the brow, which the key screen follows.
CYAN = [(540, 201), (580, 187), (620, 184), (660, 181), (700, 178), (800, 174),
        (900, 171), (1000, 170), (1100, 171), (1200, 173), (1300, 178),
        (1340, 180), (1380, 183), (1420, 187), (1460, 200)]
# The left half of the console's outline, mirrored about x = 999.
OUTLINE = [(18, 505), (12, 440), (20, 292), (28, 250), (42, 232), (90, 200),
           (115, 196), (380, 195), (392, 192), (495, 190), (556, 166),
           (640, 158), (730, 153), (860, 149), (999, 148)]


def along(points, x):
    for (x0, y0), (x1, y1) in zip(points, points[1:]):
        if x <= x1:
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0)
    return points[-1][1]


def patch(image, box, rows=True, columns=True, grain=1.5):
    """Fill `box` from the pixels just outside it."""
    x0, y0, x1, y1 = box
    px = image.load()
    left, right, top, bottom = x0 - 1, x1, y0 - 1, y1
    corner = [[px[x, y] for x in (left, right)] for y in (top, bottom)]
    noise = random.Random(x0 * 7919 + y0)
    out = {}
    for y in range(y0, y1):
        v = (y - top) / (bottom - top)
        for x in range(x0, x1):
            u = (x - left) / (right - left)
            across = [px[left, y][c] * (1 - u) + px[right, y][c] * u for c in range(3)]
            down = [px[x, top][c] * (1 - v) + px[x, bottom][c] * v for c in range(3)]
            if rows and columns:
                both = [
                    (corner[0][0][c] * (1 - u) + corner[0][1][c] * u) * (1 - v)
                    + (corner[1][0][c] * (1 - u) + corner[1][1][c] * u) * v
                    for c in range(3)
                ]
                value = [across[c] + down[c] - both[c] for c in range(3)]
            else:
                value = across if rows else down
            n = noise.uniform(-grain, grain)
            out[x, y] = tuple(max(0, min(255, round(c + n))) for c in value)
    for at, colour in out.items():
        px[at] = colour


def flat(image, box, top, bottom, radius=6, grain=1.2):
    """A plain dark face, shading from `top` to `bottom`."""
    x0, y0, x1, y1 = box
    noise = random.Random(x0 * 7919 + y0)
    face = Image.new("RGB", (x1 - x0, y1 - y0))
    px = face.load()
    for y in range(face.height):
        t = y / max(1, face.height - 1)
        for x in range(face.width):
            n = noise.uniform(-grain, grain)
            px[x, y] = tuple(
                max(0, min(255, round(a * (1 - t) + b * t + n))) for a, b in zip(top, bottom)
            )
    mask = Image.new("L", (face.width * 4, face.height * 4), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, mask.width - 1, mask.height - 1), radius * 4, fill=255
    )
    image.paste(face, (x0, y0), mask.resize(face.size, Image.LANCZOS))


def key_screen(image):
    """One long dark glass screen along the brow."""
    k = 4
    left, right, depth, tip = 536, 1464, (7, 56), 18
    xs = list(range(left + tip, right - tip + 1, 8)) + [right - tip]
    top = [(x, along(CYAN, x) + depth[0]) for x in xs]
    bottom = [(x, along(CYAN, x) + depth[1]) for x in reversed(xs)]
    middle = sum(depth) / 2
    shape = (top + [(right, along(CYAN, right) + middle)] + bottom
             + [(left, along(CYAN, left) + middle)])
    mask = Image.new("L", (SIZE[0] * k, SIZE[1] * k), 0)
    ImageDraw.Draw(mask).polygon([(x * k, y * k) for x, y in shape], fill=255)
    mask = mask.resize(SIZE, Image.LANCZOS)
    glass = Image.new("RGB", SIZE)
    draw = ImageDraw.Draw(glass)
    for x in range(left, right + 1):
        start = along(CYAN, x) + depth[0]
        for step in range(depth[1] - depth[0] + 3):
            t = step / (depth[1] - depth[0])
            sheen = max(0.0, 1 - t * 3) * 10
            colour = (11 - 7 * t + sheen * 0.6, 19 - 12 * t + sheen, 27 - 17 * t + sheen)
            draw.point((x, round(start) + step - 1), fill=tuple(int(max(0, c)) for c in colour))
    image.paste(glass, (0, 0), mask)
    edge = Image.new("RGBA", (SIZE[0] * k, SIZE[1] * k), (0, 0, 0, 0))
    draw = ImageDraw.Draw(edge)
    closed = [(x * k, y * k) for x, y in shape + shape[:1]]
    draw.line(closed, fill=(60, 140, 175, 120), width=k * 2, joint="curve")
    edge = edge.resize(SIZE, Image.LANCZOS)
    image.paste(edge, (0, 0), edge)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    root = Path(__file__).resolve().parent.parent
    image = Image.open(sys.argv[1]).convert("RGB")
    if image.size != SIZE:
        sys.exit(f"the reference must be {SIZE[0]} x {SIZE[1]}, not {image.size}")

    patch(image, (63, 273, 211, 431))                       # our ship and missiles
    patch(image, (241, 257, 341, 422))                      # time chevrons
    for centre in (271, 309, 347, 385, 424):                # lamps and names
        patch(image, (367, centre - 15, 469, centre + 15), columns=False)
    patch(image, (499, 342, 558, 377), rows=False)          # thrust handle
    patch(image, (568, 334, 684, 353), columns=False)       # set speed
    patch(image, (565, 396, 684, 421), columns=False)       # actual speed
    patch(image, (878, 403, 937, 437), columns=False)       # contacts
    patch(image, (1001, 411, 1052, 437), columns=False)
    # The target brackets and label. By the brackets, take the clean rim from further
    # along, following its curve; the label's side mirrors the clean side.
    def rim(x):
        return 357 - 81 * (1 - ((x - 999) / 276) ** 2) ** 0.5

    source = image.copy()
    for x in range(966, 1014):
        for y in range(247, 283):
            image.putpixel((x, y), source.getpixel((x - 100, round(y - rim(x) + rim(x - 100)))))
    clean = image.crop((1998 - 1247, 247, 1998 - 1011, 272)).transpose(Image.FLIP_LEFT_RIGHT)
    image.paste(clean, (1012, 247))
    patch(image, (970, 283, 989, 295), columns=False)
    face = image.getpixel((1345, 330))
    flat(image, (1337, 290, 1478, 431), face, face)         # range readout
    flat(image, (1519, 268, 1808, 430), (23, 21, 18), (15, 11, 7), 10)   # target scan
    flat(image, (1848, 268, 1880, 409), (9, 9, 11), (12, 12, 14))        # energy bar
    flat(image, (1906, 268, 1938, 409), (9, 9, 11), (12, 12, 14))        # heat bar
    key_screen(image)

    k = 4
    outline = OUTLINE + [(1998 - x, y) for x, y in reversed(OUTLINE)]
    outline += [(1890, 510), (108, 510)]
    alpha = Image.new("L", (SIZE[0] * k, SIZE[1] * k), 0)
    ImageDraw.Draw(alpha).polygon([(x * k, y * k) for x, y in outline], fill=255)
    image = image.convert("RGBA")
    image.putalpha(alpha.resize(SIZE, Image.LANCZOS))

    box = (0, (FIRST_ROW + 26.4) / SCALE, SIZE[0], (LAST_ROW + 26.4) / SCALE)
    out = image.resize(OUT_SIZE, Image.LANCZOS, box=box)
    target = root / "assets" / "Dashboard" / "glass" / "console-flight.png"
    target.parent.mkdir(parents=True, exist_ok=True)
    out.save(target, optimize=True)
    print(f"{target}: {out.size[0]} x {out.size[1]}, {target.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main()
