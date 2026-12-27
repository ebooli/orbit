"""Draws the Orbit icon: a window tile circled by a tilted orbit. Needs Pillow."""
from pathlib import Path
from PIL import Image, ImageDraw

INK, TILE, AMBER = (27, 30, 42, 255), (236, 238, 245, 255), (240, 180, 90, 255)

def draw(n):
    s = 8 if n < 64 else 4
    k = n * s
    im = Image.new("RGBA", (k, k))
    d = ImageDraw.Draw(im)
    u = k / 64
    d.rounded_rectangle((0, 0, k - 1, k - 1), 15 * u, fill=INK)
    ring = Image.new("RGBA", (k, k))
    w = (4.2 if n >= 32 else 6) * u
    ImageDraw.Draw(ring).ellipse((5 * u, 20 * u, 59 * u, 44 * u), outline=AMBER, width=round(w))
    ring = ring.rotate(28, Image.BICUBIC)
    im.alpha_composite(ring)
    d.rounded_rectangle((20 * u, 20 * u, 44 * u, 44 * u), 5 * u, fill=TILE)
    if n >= 24:
        d.rectangle((24 * u, 27 * u, 40 * u, 29.6 * u), fill=INK)
    # The front half of the orbit passes over the tile.
    front = ring.copy()
    mask = Image.new("L", (k, k), 0)
    ImageDraw.Draw(mask).rectangle((0, k / 2, k, k), fill=255)
    front.putalpha(Image.composite(ring.getchannel("A"), Image.new("L", (k, k), 0), mask.rotate(28)))
    im.alpha_composite(front)
    return im.resize((n, n), Image.LANCZOS)

out = Path(__file__).parent.parent / "app" / "assets"
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
imgs = [draw(n) for n in sizes]
imgs[-1].save(out / "orbit.ico", append_images=imgs[:-1], sizes=[(n, n) for n in sizes])
imgs[-1].save(out / "orbit.png")
