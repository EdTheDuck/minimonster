"""Builds the imp sprite sheet from the base sprite.

imp_base.png is the monster at its native pixel size, taken from the reference art.
Every animation frame is that base with a few edits: squash or stretch of the lower
body, feet lifted, eyes moved or closed, mouth opened, arms raised, z's added.

Writes assets/imp.png (64x64 frames in one row) and assets/imp.json in Aseprite's
json-array format, which the game loads. Needs Pillow and numpy.
Run: python assets/src/build_imp.py
"""
import json, os
import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
FRAME = 64
OFF_X, OFF_Y = 2, 3  # base placement: feet land on the frame's bottom row

base = np.asarray(Image.open(os.path.join(HERE, "imp_base.png")).convert("RGBA"))
H, W = base.shape[:2]
CLEAR = np.zeros(4, np.uint8)

def color(rgb):
    return np.array([*rgb, 255], np.uint8)

# Palette roles, read off the base sprite.
OUTLINE = color((72, 47, 102))
DARK = color((108, 72, 145))
FUR = color((221, 179, 240))
TONGUE = color((241, 182, 225))
WHITE = color((255, 255, 255))

def is_color(img, c):
    return (img == c).all(axis=-1)

def box_of(mask):
    ys, xs = np.where(mask)
    return ys.min(), ys.max() + 1, xs.min(), xs.max() + 1

# Part regions. Eyes and mouth are found from the darkest color in the face.
dark = is_color(base, OUTLINE)
face = np.zeros_like(dark); face[15:28, 10:50] = True
eye_l = box_of(dark & face & (np.arange(W) < W // 2)[None, :])
eye_r = box_of(dark & face & (np.arange(W) >= W // 2)[None, :])
mouth_area = np.zeros_like(dark); mouth_area[28:34, 20:40] = True
mouth = box_of(dark & mouth_area)

def pad(b, n):
    y0, y1, x0, x1 = b
    return max(y0 - n, 0), min(y1 + n, H), max(x0 - n, 0), min(x1 + n, W)

EYES = [pad(eye_l, 1), pad(eye_r, 1)]
MOUTH = (mouth[0] - 1, mouth[1] + 2, mouth[2] - 1, mouth[3] + 2)
ARMS = [(35, 47, 0, 8), (35, 47, W - 8, W)]
FEET = [(56, H, 13, 27), (56, H, 33, 48)]
SQUASH_ROWS = (47, 51)  # lower belly rows that squash removes, below the arms


def clear_features(img, box):
    """Paint fur over the dark, white and shading pixels of a facial feature."""
    y0, y1, x0, x1 = box
    part = img[y0:y1, x0:x1]
    keep = is_color(part, FUR) | (part[..., 3] == 0)
    part[~keep] = FUR


def shift_box(img, box, dx, dy, fill):
    y0, y1, x0, x1 = box
    part = img[y0:y1, x0:x1].copy()
    img[y0:y1, x0:x1] = fill
    for y in range(y1 - y0):
        for x in range(x1 - x0):
            ty, tx = y0 + y + dy, x0 + x + dx
            if part[y, x, 3] and 0 <= ty < img.shape[0] and 0 <= tx < img.shape[1]:
                img[ty, tx] = part[y, x]


def look(img, dx):
    for box in EYES:
        shift_box(img, box, dx, 0, FUR)


def close_eyes(img):
    for box in EYES:
        clear_features(img, box)
        y0, y1, x0, x1 = box
        cy, cx = (y0 + y1) // 2, (x0 + x1) // 2
        for x in range(cx - 3, cx + 4):
            img[cy + (0 if abs(x - cx) == 3 else 1), x] = OUTLINE  # a closed, content curve


def open_mouth(img, size):
    """An oval mouth, size 1 to 3, centered where the smile was."""
    clear_features(img, MOUTH)
    cy, cx = (mouth[0] + mouth[1]) / 2, (mouth[2] + mouth[3]) / 2
    rx, ry = 2.0 + 0.8 * (size - 1), 1.5 + 0.8 * (size - 1)
    for y in range(int(cy - ry) - 1, int(cy + ry) + 2):
        for x in range(int(cx - rx) - 1, int(cx + rx) + 2):
            d = ((x + 0.5 - cx) / rx) ** 2 + ((y + 0.5 - cy) / ry) ** 2
            if d <= 1:
                img[y, x] = TONGUE if (y > cy and d < 0.5 and size > 1) else DARK
            elif d <= 1.6:
                img[y, x] = OUTLINE


def raise_arm(img, side, rows):
    shift_box(img, ARMS[side], 0, -rows, CLEAR)


def lift_foot(img, side, rows):
    shift_box(img, FEET[side], 0, -rows, CLEAR)


def squash(img, rows):
    """Remove lower-belly rows; everything above moves down."""
    y0 = SQUASH_ROWS[0]
    keep = list(range(0, y0)) + list(range(y0 + rows, img.shape[0]))
    out = np.zeros_like(img)
    out[img.shape[0] - len(keep):] = img[keep]
    return out


def stretch(img, rows):
    """Repeat a lower-belly row; everything above moves up. Adds `rows` to the height."""
    y0 = SQUASH_ROWS[0]
    return np.concatenate([img[:y0], np.repeat(img[y0:y0 + 1], rows, 0), img[y0:]])


Z = ["####", "..#.", ".#..", "####"]


def frame(edit=None, squash_rows=0, stretch_rows=0, zs=()):
    img = base.copy()
    if edit:
        edit(img)
    if squash_rows:
        img = squash(img, squash_rows)
    if stretch_rows:
        img = stretch(img, stretch_rows)
    canvas = np.zeros((FRAME, FRAME, 4), np.uint8)
    bottom = OFF_Y + H  # feet stay on the frame's bottom row; stretch grows upward
    canvas[bottom - img.shape[0]:bottom, OFF_X:OFF_X + W] = img
    for zx, zy in zs:
        draw_z(canvas, zx, zy)
    return canvas


def draw_z(canvas, zx, zy):
    pts = [(zx + x, zy + y) for y, row in enumerate(Z) for x, ch in enumerate(row) if ch == "#"]
    for x, y in pts:
        for ox in (-1, 0, 1):
            for oy in (-1, 0, 1):
                tx, ty = x + ox, y + oy
                if 0 <= tx < FRAME and 0 <= ty < FRAME and canvas[ty, tx, 3] == 0:
                    canvas[ty, tx] = OUTLINE
    for x, y in pts:
        canvas[y, x] = WHITE


def combo(*fns):
    def run(img):
        for f in fns:
            f(img)
    return run


right = lambda img: look(img, 2)  # walk art faces right; the game mirrors it
SIT = 4

ANIMS = [
    # name, [(frame, ms)]
    ("walk", [
        (frame(right), 110),
        (frame(combo(right, lambda i: lift_foot(i, 1, 3)), stretch_rows=1), 110),
        (frame(combo(right, lambda i: lift_foot(i, 1, 1))), 110),
        (frame(right), 110),
        (frame(combo(right, lambda i: lift_foot(i, 0, 3)), stretch_rows=1), 110),
        (frame(combo(right, lambda i: lift_foot(i, 0, 1))), 110),
    ]),
    ("idle", [
        (frame(), 400),
        (frame(stretch_rows=1), 350),
        (frame(stretch_rows=1), 350),
        (frame(), 400),
        (frame(close_eyes), 120),
        (frame(), 400),
    ]),
    ("look", [
        (frame(lambda i: look(i, -2)), 400),
        (frame(lambda i: look(i, -2)), 300),
        (frame(), 150),
        (frame(lambda i: look(i, 2)), 400),
        (frame(lambda i: look(i, 2)), 300),
        (frame(), 150),
    ]),
    ("sit_down", [(frame(squash_rows=2), 90), (frame(squash_rows=3), 90), (frame(squash_rows=SIT), 90)]),
    ("sit", [(frame(squash_rows=SIT), 600), (frame(squash_rows=SIT - 1), 500)]),
    ("yawn", [
        (frame(lambda i: open_mouth(i, 1), squash_rows=SIT), 120),
        (frame(combo(close_eyes, lambda i: open_mouth(i, 2)), squash_rows=SIT), 140),
        (frame(combo(close_eyes, lambda i: open_mouth(i, 3)), squash_rows=SIT - 1), 500),
        (frame(combo(close_eyes, lambda i: open_mouth(i, 2)), squash_rows=SIT), 140),
        (frame(lambda i: open_mouth(i, 1), squash_rows=SIT), 120),
    ]),
    ("sleep", [
        (frame(close_eyes, squash_rows=SIT, zs=[(54, 12)]), 450),
        (frame(close_eyes, squash_rows=SIT, zs=[(56, 7)]), 450),
        (frame(close_eyes, squash_rows=SIT - 1, zs=[(58, 2), (54, 12)]), 450),
        (frame(close_eyes, squash_rows=SIT - 1, zs=[(56, 7)]), 450),
    ]),
    ("dragged", [
        (frame(combo(lambda i: open_mouth(i, 1), lambda i: raise_arm(i, 0, 6), lambda i: raise_arm(i, 1, 2)), stretch_rows=2), 110),
        (frame(combo(lambda i: open_mouth(i, 1), lambda i: raise_arm(i, 0, 4), lambda i: raise_arm(i, 1, 4)), stretch_rows=3), 110),
        (frame(combo(lambda i: open_mouth(i, 1), lambda i: raise_arm(i, 0, 2), lambda i: raise_arm(i, 1, 6)), stretch_rows=2), 110),
        (frame(combo(lambda i: open_mouth(i, 1), lambda i: raise_arm(i, 0, 4), lambda i: raise_arm(i, 1, 4)), stretch_rows=3), 110),
    ]),
    ("fall", [
        (frame(combo(lambda i: open_mouth(i, 2), lambda i: raise_arm(i, 0, 6), lambda i: raise_arm(i, 1, 6)), stretch_rows=3), 100),
        (frame(combo(lambda i: open_mouth(i, 2), lambda i: raise_arm(i, 0, 7), lambda i: raise_arm(i, 1, 7)), stretch_rows=3), 100),
    ]),
    ("land", [(frame(close_eyes, squash_rows=6), 90), (frame(squash_rows=3), 90), (frame(squash_rows=1), 90)]),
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
    print(f"{len(frames)} frames, {len(tags)} tags, eyes {EYES}, mouth {MOUTH}")


if __name__ == "__main__":
    main()
