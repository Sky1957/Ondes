"""Dessine assets/ondes-icons.ttf : les pictogrammes du panneau pour Linux, aux mêmes codes que « Segoe Fluent Icons »
(police de Windows, absente et non redistribuable ailleurs). Grille de 24, traits arrondis.

    python assets/make-icons.py
"""
import math, os, struct

EM, W = 2400, 1.7
S = EM / 24


def ccw(p):
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(p, p[1:] + p[:1])) < 0


def solid(p):  # tous les pleins tournent dans le même sens : ils s'additionnent
    return p[::-1] if ccw(p) else p


def line(x1, y1, x2, y2, w=W):
    a = math.atan2(y2 - y1, x2 - x1)
    pt = lambda x, y, k: (x + w / 2 * math.cos(k), y + w / 2 * math.sin(k))
    return [solid([pt(x2, y2, a + math.radians(d)) for d in range(-90, 91, 15)] + [pt(x1, y1, a + math.radians(d)) for d in range(90, 271, 15)])]


def poly(*pts, w=W, close=False):
    pts = list(pts) + ([pts[0]] if close else [])
    return [c for a, b in zip(pts, pts[1:]) for c in line(*a, *b, w)]


def disc(x, y, r):
    return [solid([(x + r * math.cos(math.radians(d)), y + r * math.sin(math.radians(d))) for d in range(0, 360, 12)])]


def arc(x, y, r, start, end, w=W):
    n = max(2, int(abs(end - start) / 8))
    at = lambda q, i: (x + q * math.cos(math.radians(start + (end - start) * i / n)), y + q * math.sin(math.radians(start + (end - start) * i / n)))
    band = [at(r + w / 2, i) for i in range(n + 1)] + [at(r - w / 2, i) for i in range(n, -1, -1)]
    return [solid(band)] + (disc(*at(r, 0), w / 2) + disc(*at(r, n), w / 2) if abs(end - start) < 360 else [])


def rounded(x1, y1, x2, y2, r):
    return (line(x1 + r, y1, x2 - r, y1) + line(x1 + r, y2, x2 - r, y2) + line(x1, y1 + r, x1, y2 - r) + line(x2, y1 + r, x2, y2 - r)
            + arc(x1 + r, y1 + r, r, 180, 270) + arc(x2 - r, y1 + r, r, 270, 360) + arc(x2 - r, y2 - r, r, 0, 90) + arc(x1 + r, y2 - r, r, 90, 180))


fill = lambda *p: [solid(list(p))]
speaker = fill((2, 9), (6, 9), (11, 4.5), (11, 19.5), (6, 15), (2, 15))
waves = [arc(11, 12, r, -42, 42) for r in (4, 7, 10)]
bell = arc(12, 10, 6, 180, 360) + line(6, 10, 6, 17) + line(18, 10, 18, 17) + line(4, 17, 20, 17) + arc(12, 19, 2, 0, 180)
pin = poly((8, 3), (16, 3)) + poly((9.2, 3), (9.2, 9), (6, 14), (18, 14), (14.8, 9), (14.8, 3)) + line(12, 14, 12, 21)
slash = line(3.5, 3.5, 20.5, 20.5)
repeat = (poly((4, 11), (4, 8.5), (6.5, 6), (20, 6)) + poly((17, 3), (20, 6), (17, 9)) + poly((20, 13), (20, 15.5), (17.5, 18), (4, 18)) + poly((7, 15), (4, 18), (7, 21)))
cell = lambda k: rounded(1.5, 7, 19.5, 17, 2) + line(22, 10.5, 22, 13.5) + (fill((3.7, 9.2), (3.7 + 13.6 * k, 9.2), (3.7 + 13.6 * k, 14.8), (3.7, 14.8)) if k else [])

GLYPHS = {
    0xE702: poly((6.5, 7), (17, 17), (12, 22), (12, 2), (17, 7), (6.5, 17)),
    0xE72B: line(4, 12, 20, 12) + poly((11, 5), (4, 12), (11, 19)),
    0xE710: line(12, 4, 12, 20) + line(4, 12, 20, 12),
    0xE713: arc(12, 12, 3, 0, 360) + arc(12, 12, 6.6, 0, 360) + [c for d in range(0, 360, 45) for c in line(12 + 7.4 * math.cos(math.radians(d)), 12 + 7.4 * math.sin(math.radians(d)), 12 + 9.4 * math.cos(math.radians(d)), 12 + 9.4 * math.sin(math.radians(d)), 2.6)],
    0xE718: pin,
    0xE77A: pin + slash,
    0xE720: line(12, 5.5, 12, 11, 6) + arc(12, 11, 6.5, 0, 180) + line(12, 17.5, 12, 21.5),
    0xE73E: poly((4.5, 12.5), (9.5, 17.5), (19.5, 6.5), w=2.2),
    0xE74F: speaker + line(15, 9, 21, 15) + line(21, 9, 15, 15),
    0xE993: speaker + waves[0],
    0xE994: speaker + waves[0] + waves[1],
    0xE995: speaker + waves[0] + waves[1] + waves[2],
    0xE768: fill((7, 4), (20, 12), (7, 20)) + poly((7, 4), (20, 12), (7, 20), w=1.4, close=True),
    0xE769: line(8.2, 5.2, 8.2, 18.8, 3) + line(15.8, 5.2, 15.8, 18.8, 3),
    0xE7BA: poly((12, 3.5), (22, 20.5), (2, 20.5), close=True) + line(12, 10, 12, 14.5) + disc(12, 17.6, 1.1),
    0xE7E8: arc(12, 13, 8, -55, 235) + line(12, 3, 12, 12),
    0xEA8F: bell,
    0xE7ED: bell + slash,
    0xE892: fill((19, 5), (9, 12), (19, 19)) + poly((19, 5), (9, 12), (19, 19), w=1.2, close=True) + line(5.5, 5, 5.5, 19),
    0xE893: fill((5, 5), (15, 12), (5, 19)) + poly((5, 5), (15, 12), (5, 19), w=1.2, close=True) + line(18.5, 5, 18.5, 19),
    0xE895: arc(12, 12, 8, 190, 335) + arc(12, 12, 8, 10, 155) + poly((19.8, 3.8), (19.4, 8.4), (14.8, 8)) + poly((4.2, 20.2), (4.6, 15.6), (9.2, 16)),
    0xE8A7: poly((10, 4.5), (4.5, 4.5), (4.5, 19.5), (19.5, 19.5), (19.5, 14)) + poly((14, 3.5), (20.5, 3.5), (20.5, 10)) + line(20.5, 3.5, 11.5, 12.5),
    0xE8A5: poly((5.5, 2.5), (14, 2.5), (18.5, 7), (18.5, 21.5), (5.5, 21.5), close=True) + poly((13.5, 2.5), (13.5, 7.5), (18.5, 7.5)),
    0xE8B1: poly((3, 7), (7, 7), (15.5, 17), (21, 17)) + poly((3, 17), (7, 17), (15.5, 7), (21, 7)) + poly((18, 4), (21, 7), (18, 10)) + poly((18, 14), (21, 17), (18, 20)),
    0xE8D6: disc(6.5, 18, 3) + disc(17, 16, 3) + line(8.7, 18, 8.7, 6) + line(19.2, 16, 19.2, 4) + line(8.7, 6, 19.2, 4, 2.6),
    0xE8EA: rounded(6.5, 2, 17.5, 22, 2.5) + line(10.8, 18.6, 13.2, 18.6),
    0xE8EE: repeat,
    0xE8ED: repeat + poly((10.9, 10.4), (12.3, 9.5), (12.3, 14.5), w=1.5),
    0xE946: arc(12, 12, 9.2, 0, 360) + line(12, 11, 12, 16.5) + disc(12, 7.6, 1.1),
    0xE83F: cell(1),
    **{0xE850 + i: cell(i / 10) for i in range(10)},
}


def glyf(contours):
    if not contours:
        return b''
    pts = [[(round(x * S), round(EM - y * S)) for x, y in c] for c in contours]
    flat = [p for c in pts for p in c]
    xs, ys = [p[0] for p in flat], [p[1] for p in flat]
    out = struct.pack('>hhhhh', len(pts), min(xs), min(ys), max(xs), max(ys))
    n = -1
    for c in pts:
        n += len(c)
        out += struct.pack('>H', n)
    out += struct.pack('>H', 0) + b'\x01' * len(flat)
    for axis in (0, 1):
        prev = 0
        for p in flat:
            out += struct.pack('>h', p[axis] - prev)
            prev = p[axis]
    return out + b'\0' * (-len(out) % 4)


def build():
    codes = sorted(GLYPHS)
    glyphs = [b''] + [glyf(GLYPHS[c]) for c in codes]
    loca, off = b'', 0
    for g in glyphs:
        loca += struct.pack('>I', off)
        off += len(g)
    loca += struct.pack('>I', off)
    n = len(glyphs)
    points = max(sum(map(len, c)) for c in GLYPHS.values())
    contours = max(map(len, GLYPHS.values()))
    seg = [(c, c, (i + 1 - c) & 0xFFFF) for i, c in enumerate(codes)] + [(0xFFFF, 0xFFFF, 1)]
    k = len(seg)
    power = 2 ** int(math.log2(k))
    sub = struct.pack('>HHHH', k * 2, power * 2, int(math.log2(power)), (k - power) * 2)
    sub += b''.join(struct.pack('>H', s[1]) for s in seg) + b'\0\0' + b''.join(struct.pack('>H', s[0]) for s in seg)
    sub += b''.join(struct.pack('>H', s[2]) for s in seg) + b'\0\0' * k
    sub = struct.pack('>HHH', 4, len(sub) + 6, 0) + sub
    names = {1: 'Ondes Icons', 2: 'Regular', 3: 'Ondes Icons 1', 4: 'Ondes Icons', 5: 'Version 1.0', 6: 'OndesIcons'}
    data, recs = b'', b''
    for i, t in names.items():
        t = t.encode('utf-16-be')
        recs += struct.pack('>HHHHHH', 3, 1, 0x409, i, len(t), len(data))
        data += t
    os2 = struct.pack('>HhHHH', 4, EM, 400, 5, 0) + struct.pack('>11h', *[0] * 11) + b'\0' * 10 + struct.pack('>4I', 0, 0, 0, 0) + b'ONDE'
    os2 += struct.pack('>HHHhhhHH', 0x40, codes[0], codes[-1], EM, 0, 0, EM, 0) + struct.pack('>II', 0, 0) + struct.pack('>hhHHH', EM, EM, 0, 32, 1)
    tables = {
        b'OS/2': os2,
        b'cmap': struct.pack('>HHHHI', 0, 1, 3, 1, 12) + sub,
        b'glyf': b''.join(glyphs),
        b'head': struct.pack('>IIIIHHqqhhhhHHhhh', 0x10000, 0x10000, 0, 0x5F0F3CF5, 3, EM, 0, 0, 0, 0, EM, EM, 0, 8, 2, 1, 0),
        b'hhea': struct.pack('>IhhhHhhhhhhhhhhhH', 0x10000, EM, 0, 0, EM, 0, 0, EM, 1, 0, 0, 0, 0, 0, 0, 0, 1),
        b'hmtx': struct.pack('>Hh', EM, 0) + b''.join(g[2:4] for g in glyphs[1:]),  # marge gauche = xMin du dessin
        b'loca': loca,
        b'maxp': struct.pack('>IHHHHHHHHHHHHHH', 0x10000, n, points, contours, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0),
        b'name': struct.pack('>HHH', 0, len(names), 6 + len(recs)) + recs + data,
        b'post': struct.pack('>IIhhIIIII', 0x30000, 0, 0, 0, 1, 0, 0, 0, 0),
    }
    checksum = lambda b: sum(struct.unpack(f'>{len(b) // 4}I', b)) & 0xFFFFFFFF
    k = len(tables)
    head = struct.pack('>IHHHH', 0x10000, k, 128, 3, k * 16 - 128)
    pos, body = 12 + 16 * k, b''
    for tag, t in tables.items():
        padded = t + b'\0' * (-len(t) % 4)
        head += tag + struct.pack('>III', checksum(padded), pos + len(body), len(t))
        body += padded
    font = bytearray(head + body)
    at = 12 + 16 * k + sum(len(t) + (-len(t) % 4) for tag, t in tables.items() if tag < b'head')
    struct.pack_into('>I', font, at + 8, (0xB1B0AFBA - checksum(bytes(font))) & 0xFFFFFFFF)
    return bytes(font)


if __name__ == '__main__':
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'ondes-icons.ttf')
    with open(path, 'wb') as f:
        f.write(build())
    print(path, os.path.getsize(path), 'octets')
