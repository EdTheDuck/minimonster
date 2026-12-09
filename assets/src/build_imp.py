"""Builds the monster sprite sheet from its six reference poses.

imp_poses.png holds the poses at native pixel size, one per 64x64 cell, feet on the
bottom row: front, side facing left, side facing right, back, sitting, sleeping.
Each animation frame is one pose with a few edits: squash or stretch of the lower
body, feet stepping, tail wag, eyes closed, mouth opened, arms raised, z's added.

Writes assets/imp.png (64x64 frames in one row) and assets/imp.json in Aseprite's
json-array format, which the game loads. Needs Pillow and numpy.
Run: python assets/src/build_imp.py
"""
import json, os
import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
FRAME = 64
CLEAR = np.zeros(4, np.uint8)


def color(rgb):
    return np.array([*rgb, 255], np.uint8)


DARKEST = color((71, 40, 105))     # eyes, z outline
DARK = color((108, 66, 143))       # outline
FUR = color((224, 180, 245))       # main fur
TONGUE = color((220, 147, 211))
WHITE = color((255, 255, 255))


def load_poses():
    sheet = np.asarray(Image.open(os.path.join(HERE, "imp_poses.png")).convert("RGBA"))
    names = ["front", "side_left", "side_right", "back", "sit", "sleep"]
    poses = {}
    for i, n in enumerate(names):
        cell = sheet[:, i * FRAME:(i + 1) * FRAME]
        ys, xs = np.where(cell[..., 3] > 0)
        poses[n] = cell[ys.min():, xs.min():xs.max() + 1].copy()  # bottom stays the feet row
    return poses


POSES = load_poses()
PALETTE = np.unique(np.concatenate([p[p[..., 3] > 0] for p in POSES.values()]), axis=0)


def is_color(img, c):
    return (img == c).all(axis=-1)


def eye_boxes(img):
    """Boxes around the darkest blobs in the upper half: the eyes."""
    dark = is_color(img, DARKEST)
    dark[img.shape[0] // 2:] = False
    cols = np.where(dark.any(axis=0))[0]
    groups, start = [], cols[0]
    for a, b in zip(cols, cols[1:]):
        if b - a > 3:
            groups.append((start, a)); start = b
    groups.append((start, cols[-1]))
    boxes = []
    for x0, x1 in groups:
        ys = np.where(dark[:, x0:x1 + 1].any(axis=1))[0]
        boxes.append((ys.min() - 1, ys.max() + 2, x0 - 1, x1 + 2))
    return boxes


# Regions, in each pose's own coordinates (row0, row1, col0, col1), read off the poses.
FRONT_ARMS = [(35, 48, 0, 8), (33, 48, 51, 59)]
SIDE_FOOT = (55, 61, 18, 39)
SIDE_TAIL = (43, 53, 0, 11)


def mouth_box(img):
    eyes = eye_boxes(img)
    y = max(b[1] for b in eyes)
    return (y + 1, y + 7, min(b[3] for b in eyes) - 1, max(b[2] for b in eyes) + 1)


def clear_features(img, box):
    """Paint fur over a facial feature (anything that isn't fur or empty)."""
    y0, y1, x0, x1 = box
    part = img[y0:y1, x0:x1]
    keep = is_color(part, FUR) | (part[..., 3] == 0)
    part[~keep] = FUR


def shift_box(img, box, dx, dy, fill=CLEAR, recolor=None):
    y0, y1, x0, x1 = box
    part = img[y0:y1, x0:x1].copy()
    img[y0:y1, x0:x1] = fill
    paste(img, part, x0 + dx, y0 + dy, recolor)


def paste(img, part, x, y, recolor=None):
    for py in range(part.shape[0]):
        for px in range(part.shape[1]):
            c = part[py, px]
            ty, tx = y + py, x + px
            if c[3] and 0 <= ty < img.shape[0] and 0 <= tx < img.shape[1]:
                img[ty, tx] = recolor(c) if recolor else c


def shade(c):
    """The palette color nearest to 85% brightness: for the far foot."""
    target = c[:3].astype(float) * 0.85
    return PALETTE[np.argmin(((PALETTE[:, :3] - target) ** 2).sum(1))]


def close_eyes(img):
    for box in eye_boxes(img):
        clear_features(img, box)
        y0, y1, x0, x1 = box
        cy, cx = (y0 + y1) // 2, (x0 + x1) // 2
        half = max((x1 - x0) // 2 - 1, 2)
        for x in range(cx - half, cx + half + 1):
            img[cy + (0 if abs(x - cx) == half else 1), x] = DARKEST  # a closed, content curve


def open_mouth(img, size):
    """An oval mouth, size 1 to 3, centered where the smile was."""
    box = mouth_box(img)
    clear_features(img, box)
    cy, cx = (box[0] + box[1]) / 2, (box[2] + box[3]) / 2
    rx, ry = 2.0 + 0.8 * (size - 1), 1.5 + 0.8 * (size - 1)
    for y in range(int(cy - ry) - 1, int(cy + ry) + 2):
        for x in range(int(cx - rx) - 1, int(cx + rx) + 2):
            d = ((x + 0.5 - cx) / rx) ** 2 + ((y + 0.5 - cy) / ry) ** 2
            if d <= 1:
                img[y, x] = TONGUE if (y > cy and d < 0.5 and size > 1) else DARK
            elif d <= 1.6:
                img[y, x] = DARKEST


def raise_arms(img, left, right):
    shift_box(img, FRONT_ARMS[0], 0, -left)
    shift_box(img, FRONT_ARMS[1], 0, -right)


def step(img, front_dx, front_lift, back_dx, back_lift):
    """Side view: the visible foot plus a shaded copy behind it, at stride offsets."""
    y0, y1, x0, x1 = SIDE_FOOT
    foot = img[y0:y1, x0:x1].copy()
    img[y0:y1, x0:x1] = CLEAR
    paste(img, foot, x0 + back_dx, y0 - back_lift, shade)
    paste(img, foot, x0 + front_dx, y0 - front_lift)


def wag(img, dy):
    shift_box(img, SIDE_TAIL, 0, dy)


def squash(img, rows, at):
    """Remove `rows` body rows at `at`; everything above moves down."""
    keep = list(range(0, at)) + list(range(at + rows, img.shape[0]))
    out = np.zeros_like(img)
    out[img.shape[0] - len(keep):] = img[keep]
    return out


def stretch(img, rows, at):
    """Repeat body row `at`; everything above moves up. Adds `rows` to the height."""
    return np.concatenate([img[:at], np.repeat(img[at:at + 1], rows, 0), img[at:]])


def frame(pose, edit=None, squash_rows=0, stretch_rows=0, zs=()):
    img = POSES[pose].copy()
    at = int(img.shape[0] * 0.78)  # lower belly, below the arms
    if edit:
        edit(img)
    if squash_rows:
        img = squash(img, squash_rows, at)
    if stretch_rows:
        img = stretch(img, stretch_rows, at)
    canvas = np.zeros((FRAME, FRAME, 4), np.uint8)
    h, w = img.shape[:2]
    x0 = (FRAME - w) // 2
    canvas[FRAME - h:, x0:x0 + w] = img[max(h - FRAME, 0):]  # feet on the bottom row
    for zx, zy in zs:
        draw_z(canvas, zx, zy)
    return canvas


Z = ["####", "..#.", ".#..", "####"]


def draw_z(canvas, zx, zy):
    pts = [(zx + x, zy + y) for y, row in enumerate(Z) for x, ch in enumerate(row) if ch == "#"]
    for x, y in pts:
        for ox in (-1, 0, 1):
            for oy in (-1, 0, 1):
                tx, ty = x + ox, y + oy
                if 0 <= tx < FRAME and 0 <= ty < FRAME and canvas[ty, tx, 3] == 0:
                    canvas[ty, tx] = DARKEST
    for x, y in pts:
        canvas[y, x] = WHITE


def combo(*fns):
    def run(img):
        for f in fns:
            f(img)
    return run


def walking(front_dx, front_lift, back_dx, back_lift, tail):
    return combo(lambda i: step(i, front_dx, front_lift, back_dx, back_lift), lambda i: wag(i, tail))


SIT = 4
mouth = lambda size: (lambda i: open_mouth(i, size))
arms = lambda l, r: (lambda i: raise_arms(i, l, r))

ANIMS = [
    # name, [(frame, ms)]. Walk frames face right; the game mirrors them.
    ("walk", [
        (frame("side_right", walking(2, 0, -4, 0, 0)), 110),
        (frame("side_right", walking(0, 0, -2, 2, -1), stretch_rows=1), 110),
        (frame("side_right", walking(-2, 0, 0, 1, 0)), 110),
        (frame("side_right", walking(-4, 0, 2, 0, 1)), 110),
        (frame("side_right", walking(-2, 2, 0, 0, 0), stretch_rows=1), 110),
        (frame("side_right", walking(0, 1, -2, 0, -1)), 110),
    ]),
    ("idle", [
        (frame("front"), 400),
        (frame("front", stretch_rows=1), 350),
        (frame("front", stretch_rows=1), 350),
        (frame("front"), 400),
        (frame("front", close_eyes), 120),
        (frame("front"), 400),
    ]),
    ("look", [  # turns all the way around
        (frame("front"), 250),
        (frame("side_left"), 500),
        (frame("back"), 350),
        (frame("side_right"), 500),
        (frame("front"), 200),
        (frame("front", close_eyes), 120),
    ]),
    ("sit_down", [(frame("front", squash_rows=2), 90), (frame("front", squash_rows=4), 90), (frame("sit"), 90)]),
    ("sit", [(frame("sit"), 600), (frame("sit", stretch_rows=1), 500)]),
    ("yawn", [
        (frame("sit", mouth(1)), 120),
        (frame("sit", combo(close_eyes, mouth(2))), 140),
        (frame("sit", combo(close_eyes, mouth(3)), stretch_rows=1), 500),
        (frame("sit", combo(close_eyes, mouth(2))), 140),
        (frame("sit", mouth(1)), 120),
    ]),
    ("sleep", [
        (frame("sleep", zs=[(22, 18)]), 450),
        (frame("sleep", stretch_rows=1, zs=[(25, 12)]), 450),
        (frame("sleep", stretch_rows=1, zs=[(28, 6), (22, 18)]), 450),
        (frame("sleep", zs=[(25, 12)]), 450),
    ]),
    ("dragged", [
        (frame("front", combo(mouth(1), arms(6, 2)), stretch_rows=2), 110),
        (frame("front", combo(mouth(1), arms(4, 4)), stretch_rows=2), 110),
        (frame("front", combo(mouth(1), arms(2, 6)), stretch_rows=2), 110),
        (frame("front", combo(mouth(1), arms(4, 4)), stretch_rows=2), 110),
    ]),
    ("fall", [
        (frame("front", combo(mouth(2), arms(6, 6)), stretch_rows=2), 100),
        (frame("front", combo(mouth(2), arms(7, 7)), stretch_rows=2), 100),
    ]),
    ("land", [(frame("front", close_eyes, squash_rows=5), 90), (frame("front", squash_rows=3), 90), (frame("front", squash_rows=1), 90)]),
]


def main():
    frames, tags = [], []
    for name, fs in ANIMS:
        tags.append({"name": name, "from": len(frames), "to": len(frames) + len(fs) - 1, "direction": "forward"})
        frames += fs
    sheet = np.zeros((FRAME, FRAME * len(frames), 4), np.uint8)
    for i, (img, _) in enumerate(frames):
        sheet[:, i * FRAME:(i + 1) * FRAME] = img
    out = os.path.join(HERE, "..")
    Image.fromarray(sheet).save(os.path.join(out, "imp.png"))
    meta = {
        "frames": [
            {"filename": f"imp {i}.aseprite", "frame": {"x": i * FRAME, "y": 0, "w": FRAME, "h": FRAME}, "duration": ms}
            for i, (_, ms) in enumerate(frames)
        ],
        "meta": {"app": "build_imp.py", "image": "imp.png", "format": "RGBA8888",
                 "size": {"w": FRAME * len(frames), "h": FRAME}, "frameTags": tags},
    }
    with open(os.path.join(out, "imp.json"), "w") as f:
        json.dump(meta, f, indent=1)
    print(f"{len(frames)} frames, {len(tags)} tags")
    for n in ("front", "sit"):
        print(n, "eyes", [tuple(int(v) for v in b) for b in eye_boxes(POSES[n])], "mouth", tuple(int(v) for v in mouth_box(POSES[n])))


if __name__ == "__main__":
    main()
