"""Draws the app icon: a chip, with a route across it like one on a map.

Run `python make_icon.py` here to remake icon.png and icon.ico. Needs only
Python itself. Sizes are in a 256 by 256 square.
"""

import math
import struct
import zlib

BLUE, WHITE, COPPER, PIN = (20, 69, 140), (255, 255, 255), (214, 108, 44), (240, 166, 114)


def rounded_square(low, high, radius):
    middle, half = (low + high) / 2, (high - low) / 2 - radius

    def distance(x, y):
        dx, dy = abs(x - middle) - half, abs(y - middle) - half
        return math.hypot(max(dx, 0), max(dy, 0)) + min(max(dx, dy), 0) - radius
    return distance


def line(points, width):
    def distance(x, y):
        best = math.inf
        for (ax, ay), (bx, by) in zip(points, points[1:]):
            dx, dy = bx - ax, by - ay
            t = max(0, min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
            best = min(best, math.hypot(x - ax - t * dx, y - ay - t * dy))
        return best - width / 2
    return distance


def dot(cx, cy, radius):
    return lambda x, y: math.hypot(x - cx, y - cy) - radius


def shapes(small):
    low, high, body = (4, 252, 64) if small else (8, 248, 70)
    yield rounded_square(low, high, 54), BLUE
    # Two thick pins a side when small, or they would blur together.
    for at in (100, 156) if small else (96, 128, 160):
        ends = (38, 218) if small else (46, 210)
        width = 20 if small else 13
        yield line([(at, ends[0]), (at, ends[1])], width), PIN
        yield line([(ends[0], at), (ends[1], at)], width), PIN
    yield rounded_square(body, 256 - body, 14), WHITE
    route = [(94, 152), (116, 152), (140, 104), (162, 104)]
    yield line(route, 20 if small else 10), COPPER
    for cx, cy in (route[0], route[-1]):
        yield dot(cx, cy, 17 if small else 14), COPPER
        if not small:
            yield dot(cx, cy, 5.5), WHITE


def draw(size):
    """Rows of (red, green, blue, alpha)."""
    scale = 256 / size
    layers = list(shapes(size <= 32))
    rows = []
    for py in range(size):
        row = []
        for px in range(size):
            x, y = (px + 0.5) * scale, (py + 0.5) * scale
            r = g = b = alpha = 0.0
            for distance, color in layers:
                cover = max(0.0, min(1.0, 0.5 - distance(x, y) / scale))
                total = cover + alpha * (1 - cover)
                if total:
                    r, g, b = ((new * cover + old * alpha * (1 - cover)) / total
                               for new, old in zip(color, (r, g, b)))
                alpha = total
            row.append((round(r), round(g), round(b), round(alpha * 255)))
        rows.append(row)
    return rows


def png(rows):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    size = len(rows)
    raw = b"".join(b"\0" + bytes(v for pixel in row for v in pixel) for row in rows)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def bitmap(rows):
    """The older image form, which every Windows program can read."""
    size = len(rows)
    head = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = b"".join(bytes((b, g, r, a)) for row in rows[::-1] for r, g, b, a in row)
    return head + pixels + bytes((size + 31) // 32 * 4 * size)


def ico(images):
    head, body = struct.pack("<HHH", 0, 1, len(images)), b""
    start = 6 + 16 * len(images)
    for size, data in images:
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), start + len(body))
        body += data
    return head + body


if __name__ == "__main__":
    large = png(draw(256))
    with open("icon.png", "wb") as f:
        f.write(large)
    sizes = [16, 20, 24, 32, 40, 48, 64]
    with open("icon.ico", "wb") as f:
        f.write(ico([(s, bitmap(draw(s))) for s in sizes] + [(256, large)]))
