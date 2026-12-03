"""
Draws the FS5D Data Viewer icon and writes it as a multi-size .ico (+ a preview PNG).
Needs numpy only. Run:  python make_icon.py <out.ico> [preview.png]

Design (plant DataViewer colours): a grey glass panel cut in 3 by two pink inner length cuts, yellow outer
length cuts, white cross cuts, and a few defects coloured by class (red bubble = class 8, cyan, yellow, green).
"""
import sys, struct, zlib
import numpy as np

N = 2304                                   # drawing resolution (divisible by every size), box-filtered down
SIZES = [256, 128, 64, 48, 32, 24, 16]
y, x = np.mgrid[0:N, 0:N].astype(np.float32) / N + 0.5 / N


def hexrgb(h):
    h = h.lstrip('#'); return np.array([int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)], np.float32)


def rrect(x0, y0, x1, y1, r):
    cx = np.clip(x, x0 + r, x1 - r); cy = np.clip(y, y0 + r, y1 - r)
    return ((x - cx) ** 2 + (y - cy) ** 2 <= r * r) & (x >= x0) & (x <= x1) & (y >= y0) & (y <= y1)


def rect(x0, y0, x1, y1):
    return (x >= x0) & (x <= x1) & (y >= y0) & (y <= y1)


def disc(cx, cy, r):
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def draw():
    rgb = np.zeros((N, N, 3), np.float32); a = np.zeros((N, N), np.float32)

    def paint(mask, col):
        rgb[mask] = hexrgb(col); a[mask] = 1.0
    paint(rrect(0.02, 0.02, 0.98, 0.98, 0.20), '#1b1f27')            # tile
    paint(rrect(0.13, 0.10, 0.87, 0.90, 0.05), '#8c8c8c')            # glass panel
    lw = 0.026
    for xx in (0.205, 0.795):
        paint(rect(xx - lw / 2, 0.10, xx + lw / 2, 0.90), '#f0dc00')  # outer length cuts
    for xx in (0.40, 0.60):
        paint(rect(xx - lw / 2, 0.10, xx + lw / 2, 0.90), '#ff8fe8')  # inner length cuts -> 3 plates
    for yy in (0.37, 0.63):
        paint(rect(0.205, yy - 0.012, 0.795, yy + 0.012), '#ffffff')  # cross cuts
    # defects, colour = class
    paint(disc(0.50, 0.50, 0.135), '#1b1f27')                       # dark ring so the red bubble reads at 16 px
    paint(disc(0.50, 0.50, 0.105), '#ff2a2a')
    paint(disc(0.305, 0.235, 0.058), '#00e5ff')
    paint(disc(0.695, 0.765, 0.058), '#ffe100')
    paint(disc(0.305, 0.775, 0.050), '#20e020')
    paint(disc(0.695, 0.235, 0.044), '#ffffff')
    return rgb, a


def downscale(rgb, a, s):
    f = N // s
    a2 = a.reshape(s, f, s, f).mean(axis=(1, 3))
    c = (rgb * a[..., None]).reshape(s, f, s, f, 3).mean(axis=(1, 3))
    c = np.where(a2[..., None] > 0, c / np.maximum(a2[..., None], 1e-6), 0)
    return np.dstack([c, a2])


def png(img):
    h, w, _ = img.shape
    px = (np.clip(img, 0, 1) * 255 + 0.5).astype(np.uint8)
    raw = b''.join(b'\x00' + px[r].tobytes() for r in range(h))

    def chunk(t, b):
        return struct.pack('>I', len(b)) + t + b + struct.pack('>I', zlib.crc32(t + b) & 0xffffffff)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b''))


def ico(images):
    """ICO with PNG-compressed entries (Windows Vista and later)."""
    head = struct.pack('<HHH', 0, 1, len(images))
    off = 6 + 16 * len(images); dirs = b''; data = b''
    for s, p in images:
        dirs += struct.pack('<BBBBHHII', s % 256, s % 256, 0, 0, 1, 32, len(p), off + len(data))
        data += p
    return head + dirs + data


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else 'fs5d.ico'
    rgb, a = draw()
    imgs = {s: downscale(rgb, a, s) for s in SIZES}
    open(out, 'wb').write(ico([(s, png(imgs[s])) for s in SIZES]))
    if len(sys.argv) > 2:                     # preview: every size on a dark and a light strip
        W = sum(SIZES) + 20 * (len(SIZES) + 1); H = 2 * (256 + 40)
        can = np.zeros((H, W, 4), np.float32)
        can[:H // 2] = [0.13, 0.13, 0.13, 1]; can[H // 2:] = [0.93, 0.93, 0.93, 1]
        for row in (0, 1):
            xo = 20
            for s in SIZES:
                im = imgs[s]; yo = row * (H // 2) + 20 + (256 - s)
                al = im[..., 3:4]
                can[yo:yo + s, xo:xo + s, :3] = im[..., :3] * al + can[yo:yo + s, xo:xo + s, :3] * (1 - al)
                xo += s + 20
        open(sys.argv[2], 'wb').write(png(can))
    print('ok', out)


if __name__ == '__main__':
    main()
