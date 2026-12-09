"""Renders assets/icons/yarumi.png and yarumi.svg from the logo strokes (stdlib only)."""
import math, struct, sys, zlib
from pathlib import Path

N = 256
BG = (0, 0, 0, 255)
ACCENT = (139, 92, 246)
# Same strokes as Icons.logo in crates/ui/ui/icons.slint (16-unit viewbox).
SEGS = [((2, 2), (8, 9)), ((8, 9), (14, 2)), ((8, 9), (8, 14.5)), ((5.5, 14.5), (10.5, 14.5))]
WIDTH = 2.2

def dist(px, py, a, b):
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    t = max(0, min(1, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - ax - t * dx, py - ay - t * dy)

def render():
    rows = []
    s = 16 / N
    radius = N * 0.18
    for y in range(N):
        row = bytearray([0])
        for x in range(N):
            # rounded-square background
            cx, cy = min(x, N - 1 - x), min(y, N - 1 - y)
            inside = not (cx < radius and cy < radius and math.hypot(radius - cx, radius - cy) > radius)
            if not inside:
                row += bytes(4)
                continue
            u, v = (x + 0.5) * s * 0.8 + 1.6, (y + 0.5) * s * 0.8 + 1.6
            d = min(dist(u, v, a, b) for a, b in SEGS)
            cov = max(0.0, min(1.0, (WIDTH / 2 - d) / (s * 0.8) + 0.5))
            row += bytes([round(c * cov + b * (1 - cov)) for c, b in zip(ACCENT, BG[:3])] + [255])
        rows.append(bytes(row))
    raw = zlib.compress(b"".join(rows), 9)
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0)) + chunk(b"IDAT", raw) + chunk(b"IEND", b"")

out = Path(sys.argv[1] if len(sys.argv) > 1 else "assets/icons")
(out / "yarumi.png").write_bytes(render())
path = " ".join(f"M {a[0]} {a[1]} L {b[0]} {b[1]}" for a, b in SEGS)
(out / "yarumi.svg").write_text(
    f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" rx="2.9" fill="#000"/>'
    f'<g transform="translate(1.6 1.6) scale(0.8)"><path d="{path}" stroke="#8b5cf6" stroke-width="{WIDTH}" stroke-linecap="round" fill="none"/></g></svg>\n'
)
print("wrote", out)
