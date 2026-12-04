#!/usr/bin/env python3
"""Draws Tjommie's mark for the Mac's menu bar: the app icon's three agents without its tile.

It is a template image: black, with the shape in the alpha, so macOS colours it for a light or a dark menu bar. The
menu bar shows it at 18 pt; this draws 36 px for a 2x screen, and macOS halves it for a 1x one. The art fills 16 pt
of the 18. The eyes are cut out of the agents; at the icon's own width they would be 0.6 pt here and close up, so
they are drawn half as wide again.

    python3 design/scripts/gen-menubar-mark.py          # from tjommie-rs: writes design/menubar-mark@2x.png
    python3 design/scripts/gen-menubar-mark.py --check  # exits 1 if that file is not what this draws

No dependencies: it fills the icon's own outlines (packages/desktop/assets/icon.svg) and writes the PNG itself.
"""
import os
import struct
import sys
import zlib

OUT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "menubar-mark@2x.png")
POINTS = 18  # the image's size in the menu bar
ART = 16.0  # the three agents' size inside it
PIXELS = 36  # 2x
EYES = 1.5  # the eyes' stroke, against the icon's
SAMPLES = 12  # per pixel, each way

# The icon's agents: each one's outline in its own 40 x 40 box, where its box sits on the 64 x 64 icon (at 0.6 of its
# size), and its two eyes (strokes 3 wide with round ends).
CLOUD = [(11, 34), (5, 34, 2, 29.5, 3.5, 25), (2, 19, 7.5, 15, 12.5, 16.5), (14, 10, 21, 7, 26, 11),
         (32, 9.5, 37, 14, 35.5, 20), (39, 23.5, 37, 32, 30.5, 34)]
AGENTS = [
    ("circle", (7, 7), [((17, 14), (16, 20)), ((24.5, 14), (23.5, 20))]),
    ("cloud", (33, 9), [((17.5, 19), (16.7, 25)), ((24.5, 19), (23.7, 25))]),
    ("square", (20, 33), [((17, 14), (16, 20)), ((24.5, 14), (23.5, 20))]),
]
SCALE = 0.6
EYE = 3.0


def flatten(path, steps=24):
    """The cloud's curves as a polygon."""
    points = [path[0]]
    for x1, y1, x2, y2, x3, y3 in path[1:]:
        x0, y0 = points[-1]
        for i in range(1, steps + 1):
            t = i / steps
            u = 1 - t
            points.append((u**3 * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t**3 * x3,
                           u**3 * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t**3 * y3))
    return points


CLOUD_POLYGON = flatten(CLOUD)


def in_polygon(x, y, polygon):
    inside = False
    j = len(polygon) - 1
    for i in range(len(polygon)):
        (xi, yi), (xj, yj) = polygon[i], polygon[j]
        if (yi > y) != (yj > y) and x < (xj - xi) * (y - yi) / (yj - yi) + xi:
            inside = not inside
        j = i
    return inside


def in_body(kind, x, y):
    if kind == "circle":  # centre 20 20, radius 18
        return (x - 20) ** 2 + (y - 20) ** 2 <= 18 * 18
    if kind == "square":  # 4 to 36, corners of 7
        dx, dy = max(abs(x - 20) - 9, 0), max(abs(y - 20) - 9, 0)
        return abs(x - 20) <= 16 and abs(y - 20) <= 16 and dx * dx + dy * dy <= 49
    return in_polygon(x, y, CLOUD_POLYGON)


def near(x, y, a, b, reach):
    """Within `reach` of the stroke from a to b (round ends)."""
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    t = max(0, min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
    return (x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2 <= reach * reach


def bounds():
    """What the three agents cover on the icon."""
    xs, ys = [], []
    for kind, (tx, ty), _ in AGENTS:
        box = CLOUD_POLYGON if kind == "cloud" else [(2, 2), (38, 38)] if kind == "circle" else [(4, 4), (36, 36)]
        xs += [tx + SCALE * x for x, _ in box]
        ys += [ty + SCALE * y for _, y in box]
    return min(xs), min(ys), max(xs), max(ys)


def draw():
    """The alpha of each pixel, row by row."""
    left, top, right, bottom = bounds()
    fit = ART / max(right - left, bottom - top)
    ox = (POINTS - fit * (right - left)) / 2 - fit * left
    oy = (POINTS - fit * (bottom - top)) / 2 - fit * top
    per = PIXELS / POINTS
    alpha = []
    for py in range(PIXELS):
        for px in range(PIXELS):
            hit = 0
            for sy in range(SAMPLES):
                for sx in range(SAMPLES):
                    # this sample, on the 64 x 64 icon
                    ix = ((px + (sx + 0.5) / SAMPLES) / per - ox) / fit
                    iy = ((py + (sy + 0.5) / SAMPLES) / per - oy) / fit
                    for kind, (tx, ty), eyes in AGENTS:
                        x, y = (ix - tx) / SCALE, (iy - ty) / SCALE
                        if in_body(kind, x, y):
                            if not any(near(x, y, a, b, EYE * EYES / 2) for a, b in eyes):
                                hit += 1
                            break
            alpha.append(round(255 * hit / (SAMPLES * SAMPLES)))
    return alpha


def rows(alpha):
    """The PNG's rows before it stores them: a filter byte of 0, then black with each pixel's alpha."""
    return b"".join(
        b"\x00" + b"".join(b"\x00\x00\x00" + bytes([a]) for a in alpha[y * PIXELS:(y + 1) * PIXELS])
        for y in range(PIXELS)
    )


def png(alpha):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", PIXELS, PIXELS, 8, 6, 0, 0, 0)  # 8 bits, RGBA
    packed = zlib.compress(rows(alpha), 0)  # stored, not packed: tray.rs's test reads the pixels with no decoder
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", packed) + chunk(b"IEND", b"")


def kept_rows(path):
    """The rows of the PNG at `path` (as this script writes one), or nothing if it isn't there."""
    if not os.path.exists(path):
        return b""
    data = open(path, "rb").read()
    at, packed = 8, b""
    while at + 12 <= len(data):
        (length,) = struct.unpack(">I", data[at:at + 4])
        if data[at + 4:at + 8] == b"IDAT":
            packed += data[at + 8:at + 8 + length]
        at += 12 + length
    try:
        return zlib.decompress(packed)
    except zlib.error:
        return b""


if __name__ == "__main__":
    alpha = draw()
    if "--check" in sys.argv[1:]:
        # The pixels, not the file's bytes: another zlib may frame the same rows differently.
        if kept_rows(OUT) != rows(alpha):
            sys.exit(f"{OUT} is not what this script draws: run it again without --check")
    else:
        with open(OUT, "wb") as out:
            out.write(png(alpha))
