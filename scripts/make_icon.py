"""Builds Yarumi's icons: assets/icons/yarumi.png (256 px), yarumi-512.png and yarumi.ico (16-256 px).

    python scripts/make_icon.py               the Yarumi logo (violet Y on black), standard library only
    python scripts/make_icon.py --art FILE    a square picture you have the rights to, with rounded
                                              corners (needs the ffmpeg CLI to scale it)

yarumi.png is the window icon and goes into the macOS / Linux packages; yarumi.ico is embedded in the
Windows .exe files (assets/icons/yarumi.rc).
"""
import math
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

ICONS = Path(__file__).resolve().parent.parent / "assets" / "icons"
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
RADIUS = 0.18  # corner radius as a share of the size

BG = (0, 0, 0)
ACCENT = (139, 92, 246)
# Same strokes as Icons.logo in crates/ui/ui/icons.slint and assets/icons/yarumi.svg (16-unit viewbox).
SEGS = [((2, 2), (8, 9)), ((8, 9), (14, 2)), ((8, 9), (8, 14.5)), ((5.5, 14.5), (10.5, 14.5))]
WIDTH = 2.2
SAMPLES = 4  # per axis, for antialiasing


def dist(px, py, a, b):
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    t = max(0, min(1, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - ax - t * dx, py - ay - t * dy)


def corner_alpha(x, y, n):
    """Coverage of the rounded square at pixel centre (x, y)."""
    r = n * RADIUS
    d = math.hypot(max(0, abs(x + 0.5 - n / 2) - (n / 2 - r)), max(0, abs(y + 0.5 - n / 2) - (n / 2 - r)))
    return max(0.0, min(1.0, r - d + 0.5))


def png(n, rgba_rows):
    raw = zlib.compress(b"".join(b"\x00" + bytes(r) for r in rgba_rows), 9)

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    head = struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", raw) + chunk(b"IEND", b"")


def logo_png(n):
    s = 16 / n
    rows = []
    for y in range(n):
        row = bytearray()
        for x in range(n):
            a = corner_alpha(x, y, n)
            if a == 0:
                row += bytes(4)
                continue
            cov = 0.0
            for j in range(SAMPLES):
                for i in range(SAMPLES):
                    # The SVG draws the logo at translate(1.6) scale(0.8); map icon units back to logo units.
                    u = ((x + (i + 0.5) / SAMPLES) * s - 1.6) / 0.8
                    v = ((y + (j + 0.5) / SAMPLES) * s - 1.6) / 0.8
                    if min(dist(u, v, p, q) for p, q in SEGS) <= WIDTH / 2:
                        cov += 1
            cov /= SAMPLES * SAMPLES
            row += bytes([round(c * cov + b * (1 - cov)) for c, b in zip(ACCENT, BG)] + [round(255 * a)])
        rows.append(row)
    return png(n, rows)


def art_png(art, n, out):
    r = n * RADIUS
    d = f"hypot(max(0,abs(X+0.5-W/2)-(W/2-{r})),max(0,abs(Y+0.5-H/2)-(H/2-{r})))"
    vf = (
        f"crop='min(iw,ih)':'min(iw,ih)',scale={n}:{n}:flags=lanczos,format=rgba,"
        f"geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='255*clip({r}-{d}+0.5,0,1)'"
    )
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", str(art), "-vf", vf, "-frames:v", "1", str(out)], check=True)
    return out.read_bytes()


def ico(pngs):
    # ICONDIR, then one ICONDIRENTRY per size; entries may hold PNG data (Windows Vista and later).
    head = struct.pack("<HHH", 0, 1, len(pngs))
    offset = 6 + 16 * len(pngs)
    entries, data = b"", b""
    for size, data_png in sorted(pngs.items()):
        dim = 0 if size >= 256 else size  # 0 means 256
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data_png), offset + len(data))
        data += data_png
    return head + entries + data


def main(argv):
    art = None
    if argv[:1] == ["--art"] and len(argv) == 2:
        art = Path(argv[1])
        if not art.is_file():
            print(f"missing {art}", file=sys.stderr)
            return 1
    elif argv:
        print(__doc__, file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory() as tmp:
        make = (lambda n: art_png(art, n, Path(tmp) / f"{n}.png")) if art else logo_png
        pngs = {n: make(n) for n in ICO_SIZES}
        (ICONS / "yarumi.ico").write_bytes(ico(pngs))
        (ICONS / "yarumi.png").write_bytes(pngs[256])
        (ICONS / "yarumi-512.png").write_bytes(make(512))
    print(f"wrote yarumi.ico ({', '.join(map(str, ICO_SIZES))} px), yarumi.png and yarumi-512.png from "
          f"{art or 'the logo'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
