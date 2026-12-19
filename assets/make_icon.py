"""Draws the app icon: a blue rounded square with a small white QR-style mark.
Writes assets/icon.ico (Windows sizes) and assets/icon64.rgba (raw RGBA for the window)."""
from pathlib import Path
from PIL import Image, ImageDraw

HERE = Path(__file__).parent
S = 1024  # draw big, scale down


def draw() -> Image.Image:
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # background: rounded square, top-to-bottom blue gradient
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle([40, 40, S - 40, S - 40], radius=220, fill=255)
    grad = Image.new("RGBA", (S, S))
    gd = ImageDraw.Draw(grad)
    top, bottom = (64, 156, 255), (10, 96, 230)
    for y in range(S):
        t = y / (S - 1)
        gd.line([(0, y), (S, y)], fill=tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3)) + (255,))
    img.paste(grad, (0, 0), mask)

    # QR mark: 7x7 grid of modules inside the square
    white = (255, 255, 255, 255)
    blue = (24, 112, 240, 255)
    m = 84  # module size
    ox = oy = (S - 7 * m) // 2

    def finder(cx, cy):
        d.rounded_rectangle([cx, cy, cx + 3 * m, cy + 3 * m], radius=40, fill=white)
        d.rounded_rectangle([cx + m * 0.55, cy + m * 0.55, cx + m * 2.45, cy + m * 2.45], radius=22, fill=blue)
        d.rounded_rectangle([cx + m, cy + m, cx + 2 * m, cy + 2 * m], radius=14, fill=white)

    finder(ox, oy)
    finder(ox + 4 * m, oy)
    finder(ox, oy + 4 * m)
    # a few data modules in the remaining corner
    for gx, gy in [(4, 4), (6, 4), (5, 5), (4, 6), (6, 6)]:
        x, y = ox + gx * m, oy + gy * m
        d.rounded_rectangle([x + 6, y + 6, x + m - 6, y + m - 6], radius=14, fill=white)
    return img


img = draw()
img.save(HERE / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
small = img.resize((64, 64), Image.LANCZOS)
(HERE / "icon64.rgba").write_bytes(small.tobytes())
img.resize((256, 256), Image.LANCZOS).save(HERE / "icon_preview.png")
print("ok")
