"""Placeholder imp sprite sheet until the Aseprite art lands.

Writes assets/imp.png (horizontal strip of 32x32 frames) and assets/imp.json
in Aseprite's json-array format, so the game loader reads real exports unchanged.
Run: python assets/src/placeholder_imp.py
"""
import json, os, struct, zlib

W = H = 32
OUT = (42, 15, 30, 255)
SKIN = (200, 54, 75, 255)
SHADE = (150, 34, 56, 255)
HI = (236, 104, 110, 255)
HORN = (240, 226, 190, 255)
WHITE = (255, 255, 255, 255)
PUPIL = (26, 10, 16, 255)
MOUTH = (90, 15, 30, 255)
ZCOL = (225, 225, 255, 255)

LEFT_HORN = [(10, 9), (11, 9), (12, 9), (10, 8), (11, 8), (12, 8), (10, 7), (11, 7), (9, 6), (10, 6), (9, 5)]
RIGHT_HORN = [(32 - x, y) for x, y in LEFT_HORN]  # mirrored around head center x=16.5
Z_GLYPH = [(0, 0), (1, 0), (2, 0), (1, 1), (0, 2), (1, 2), (2, 2)]


def frame(dy=0, legs=None, arms="down", eyes="open", look=1, mouth="smile", tail=0, zs=()):
    px = [[None] * W for _ in range(H)]

    def put(x, y, c):
        if 0 <= x < W and 0 <= y < H:
            px[y][x] = c

    def ellipse(cx, cy, rx, ry, top, bottom):
        for y in range(H):
            for x in range(W):
                ex, ey = (x + 0.5 - cx) / rx, (y + 0.5 - cy) / ry
                if ex * ex + ey * ey <= 1:
                    put(x, y, bottom if ey > 0.35 else (HI if ey < -0.55 and ex < -0.1 else top))

    # tail (behind everything), 1px line, tip sways with phase
    sway = [0, 1, 0, -1][tail % 4]
    for x, y in [(11, 25), (10, 26), (9, 26), (8, 26), (7, 26), (6, 25), (5, 24), (4, 23), (4, 22)]:
        put(x, y + dy, SKIN)
    for x, y in [(4, 21), (5, 20), (5, 19)]:
        put(x + sway, y + dy, SKIN)
    for x, y in [(4, 18), (5, 18), (6, 18), (5, 17)]:
        put(x + sway, y + dy, SKIN)

    # legs: (x0, x1, bottom); top always tucks under the body
    for x0, x1, bottom in legs or [(11, 13, 30), (17, 19, 30)]:
        for y in range(24 + dy, bottom + 1):
            for x in range(x0, x1 + 1):
                put(x, y, SHADE)

    ellipse(15.5, 23.5 + dy, 5, 4, SKIN, SHADE)   # body
    ellipse(16.5, 14 + dy, 8, 6.5, SKIN, SHADE)   # head
    for x, y in LEFT_HORN + RIGHT_HORN:
        put(x, y + dy, HORN)

    if arms == "down":
        nubs = [(9, 22), (21, 22)]
        for ax, ay in nubs:
            for x in (ax, ax + 1):
                for y in (ay, ay + 1):
                    put(x, y + dy, SKIN)
    else:  # raised, arms is the lift amount 0/1
        lift = 1 if arms == "up1" else 0
        for ax in (8, 24):
            for x in (ax, ax + 1):
                for y in range(17 - lift, 21 - lift):
                    put(x, y + dy, SKIN)

    # eyes at x 17-18 and 21-22, rows 12-14
    for ex in (17, 21):
        if eyes == "closed":
            put(ex, 14 + dy, OUT); put(ex + 1, 14 + dy, OUT)
            continue
        for x in (ex, ex + 1):
            for y in (12, 13, 14):
                put(x, y + dy, WHITE)
        if eyes == "wide":
            put(ex + look, 13 + dy, PUPIL)
        else:
            put(ex + look, 13 + dy, PUPIL); put(ex + look, 14 + dy, PUPIL)

    if mouth == "smile":
        for x in range(19, 23):
            put(x, 17 + dy, MOUTH)
        put(21, 18 + dy, WHITE)  # fang
    else:
        x0, x1, y0, y1 = {"o1": (19, 22, 16, 17), "o2": (19, 22, 15, 18), "o3": (18, 23, 15, 19)}[mouth]
        for x in range(x0, x1 + 1):
            for y in range(y0, y1 + 1):
                put(x, y + dy, MOUTH)

    for zx, zy in zs:
        for gx, gy in Z_GLYPH:
            put(zx + gx, zy + gy, ZCOL)

    # 1px outline around the whole silhouette
    filled = [[c is not None for c in row] for row in px]
    for y in range(H):
        for x in range(W):
            if not filled[y][x] and any(
                0 <= x + ox < W and 0 <= y + oy < H and filled[y + oy][x + ox]
                for ox, oy in ((1, 0), (-1, 0), (0, 1), (0, -1))
            ):
                px[y][x] = OUT
    return px


SIT_LEGS = [(18, 22, 30)]
ANIMS = [
    ("walk", 100, [
        frame(),
        frame(dy=-1, legs=[(11, 13, 30), (18, 20, 29)], tail=1),
        frame(legs=[(10, 12, 30), (18, 20, 30)], tail=2),
        frame(tail=2),
        frame(dy=-1, legs=[(12, 14, 29), (17, 19, 30)], tail=3),
        frame(legs=[(12, 14, 30), (16, 18, 30)], tail=0),
    ]),
    ("idle", 200, [frame(), frame(tail=1), frame(dy=-1, tail=1), frame(tail=3)]),
    ("look", 150, [frame(), frame(), frame(look=0), frame(look=0, tail=1), frame(look=0), frame()]),
    ("sit_down", 100, [
        frame(dy=1, legs=[(11, 13, 30), (17, 19, 30)]),
        frame(dy=2, legs=[(12, 14, 30), (18, 21, 30)]),
        frame(dy=3, legs=SIT_LEGS),
    ]),
    ("sit", 400, [frame(dy=3, legs=SIT_LEGS), frame(dy=3, legs=SIT_LEGS, tail=1)]),
    ("yawn", 120, [
        frame(dy=3, legs=SIT_LEGS, mouth="o1"),
        frame(dy=3, legs=SIT_LEGS, mouth="o2", eyes="closed"),
        frame(dy=3, legs=SIT_LEGS, mouth="o3", eyes="closed"),
        frame(dy=3, legs=SIT_LEGS, mouth="o2", eyes="closed"),
        frame(dy=3, legs=SIT_LEGS, mouth="o1"),
    ]),
    ("sleep", 300, [
        frame(dy=3, legs=SIT_LEGS, eyes="closed", zs=[(25, 6)]),
        frame(dy=3, legs=SIT_LEGS, eyes="closed", zs=[(26, 4)]),
        frame(dy=4, legs=SIT_LEGS, eyes="closed", zs=[(27, 2), (25, 7)]),
        frame(dy=4, legs=SIT_LEGS, eyes="closed", zs=[(26, 5)]),
    ]),
    ("dragged", 100, [
        frame(legs=[(12, 13, 30), (18, 19, 29)], arms="up0", eyes="wide", mouth="o1"),
        frame(legs=[(12, 13, 29), (18, 19, 30)], arms="up1", eyes="wide", mouth="o1", tail=1),
        frame(legs=[(12, 13, 30), (18, 19, 29)], arms="up0", eyes="wide", mouth="o1", tail=2),
        frame(legs=[(12, 13, 29), (18, 19, 30)], arms="up1", eyes="wide", mouth="o1", tail=3),
    ]),
    ("fall", 100, [
        frame(legs=[(10, 12, 29), (19, 21, 29)], arms="up0", eyes="wide", mouth="o2"),
        frame(legs=[(10, 12, 30), (19, 21, 30)], arms="up1", eyes="wide", mouth="o2", tail=2),
    ]),
    ("land", 80, [
        frame(dy=2, legs=[(10, 13, 30), (17, 20, 30)], eyes="closed"),
        frame(dy=1, legs=[(11, 13, 30), (17, 19, 30)]),
        frame(),
    ]),
]


def write_png(path, w, h, rows):
    raw = b"".join(b"\x00" + bytes(v for px in row for v in px) for row in rows)
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)))
        f.write(chunk(b"IDAT", zlib.compress(raw, 9)))
        f.write(chunk(b"IEND", b""))


def main():
    frames, tags = [], []
    for name, ms, fs in ANIMS:
        tags.append({"name": name, "from": len(frames), "to": len(frames) + len(fs) - 1, "direction": "forward"})
        frames += [(f, ms) for f in fs]
    sheet_w = W * len(frames)
    rows = [[(0, 0, 0, 0)] * sheet_w for _ in range(H)]
    for i, (f, _) in enumerate(frames):
        for y in range(H):
            for x in range(W):
                if f[y][x]:
                    rows[y][i * W + x] = f[y][x]
    out = os.path.join(os.path.dirname(__file__), "..")
    write_png(os.path.join(out, "imp.png"), sheet_w, H, rows)
    meta = {
        "frames": [
            {"filename": f"imp {i}.aseprite", "frame": {"x": i * W, "y": 0, "w": W, "h": H}, "duration": ms}
            for i, (_, ms) in enumerate(frames)
        ],
        "meta": {"app": "placeholder_imp.py", "image": "imp.png", "format": "RGBA8888",
                 "size": {"w": sheet_w, "h": H}, "frameTags": tags},
    }
    with open(os.path.join(out, "imp.json"), "w") as f:
        json.dump(meta, f, indent=1)
    print(f"{len(frames)} frames, {len(tags)} tags")


if __name__ == "__main__":
    main()
