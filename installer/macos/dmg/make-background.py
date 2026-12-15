"""Draws the Mac disk image's window background: background.png (660 x 400) and background@2x.png (1320 x 800).

Kiln's light paper colour with a dark arrow from the app (left) to Applications (right), centred between the two icon
positions in settings.py. Finder draws the icons and their labels, so the image has no text. Needs Pillow, which the
repository does not: run it from a throwaway venv and commit the two PNGs.

    python3 installer/macos/dmg/make-background.py
"""

import os

from PIL import Image, ImageDraw

WIDTH, HEIGHT = 660, 400
# design/macos/glass/kiln-tokens.json: color.light.surface.paper (opaque) and color.light.ink.muted.
PAPER = (0xFC, 0xF9, 0xF3)
INK = (0x5C, 0x54, 0x49)
# The icons' centres in settings.py are (165, 190) and (495, 190); the arrow sits between their 128 px icons.
CENTRE_Y = 190
SHAFT_FROM, TIP = 286, 374
HEAD = 22  # how far the arrowhead's arms reach back and out from the tip
STROKE = 6
SUPERSAMPLE = 8  # drawn large and scaled down, for smooth edges


def draw(scale: int) -> Image.Image:
    big = scale * SUPERSAMPLE
    image = Image.new("RGB", (WIDTH * big, HEIGHT * big), PAPER)
    pen = ImageDraw.Draw(image)
    width = STROKE * big

    def line(a: tuple[float, float], b: tuple[float, float]) -> None:
        a = (a[0] * big, a[1] * big)
        b = (b[0] * big, b[1] * big)
        pen.line([a, b], fill=INK, width=width)
        # Round caps and joins.
        for x, yy in (a, b):
            pen.ellipse([x - width / 2, yy - width / 2, x + width / 2, yy + width / 2], fill=INK)

    line((SHAFT_FROM, CENTRE_Y), (TIP, CENTRE_Y))
    line((TIP - HEAD, CENTRE_Y - HEAD), (TIP, CENTRE_Y))
    line((TIP - HEAD, CENTRE_Y + HEAD), (TIP, CENTRE_Y))
    return image.resize((WIDTH * scale, HEIGHT * scale), Image.Resampling.LANCZOS)


def main() -> None:
    here = os.path.dirname(os.path.abspath(__file__))
    for scale, name in ((1, "background.png"), (2, "background@2x.png")):
        image = draw(scale)
        # 72 and 144 dpi, so tiffutil -cathidpicheck (dmgbuild) accepts the pair as one HiDPI image.
        dpi = 72 * scale
        image.save(os.path.join(here, name), optimize=True, dpi=(dpi, dpi))
        print(os.path.join(here, name))


if __name__ == "__main__":
    main()
