"""Draws icon.ico: a white question mark on a violet disc. Needs only Python."""
import math, struct, zlib

def cover(x, y):
    """(disc, mark) coverage at a point of the unit square."""
    disc = math.hypot(x - .5, y - .5) <= .49
    cx, cy, r, w = .5, .375, .155, .062
    a = math.degrees(math.atan2(y - cy, x - cx))
    arc = abs(math.hypot(x - cx, y - cy) - r) <= w and not (75 < a < 180)
    stem = abs(x - .5) <= w and .53 - w <= y <= .645
    dot = math.hypot(x - .5, y - .775) <= .075
    return disc, disc and (arc or stem or dot)

def png(n):
    s, rows = 6, b""
    for j in range(n):
        rows += b"\0"
        for i in range(n):
            hits = [cover((i + (a + .5) / s) / n, (j + (b + .5) / s) / n) for a in range(s) for b in range(s)]
            d, m = sum(h[0] for h in hits), sum(h[1] for h in hits)
            k = m / d if d else 0
            rows += bytes(round(c + (255 - c) * k) for c in (0x6D, 0x5A, 0xE6)) + bytes([round(255 * d / s / s)])
    part = lambda t, b: struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">2I5B", n, n, 8, 6, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows, 9)) + part(b"IEND", b"")

sizes = [16, 20, 24, 32, 40, 48, 64, 256]
images = [png(n) for n in sizes]
at = 6 + 16 * len(sizes)
out = struct.pack("<3H", 0, 1, len(sizes))
for n, d in zip(sizes, images):
    out += struct.pack("<4B2H2I", n % 256, n % 256, 0, 0, 1, 32, len(d), at)
    at += len(d)
open("icon.ico", "wb").write(out + b"".join(images))
open("icon.png", "wb").write(images[-1])
