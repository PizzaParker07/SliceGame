#!/usr/bin/env python3
"""Uygulama simgesini çizer: koyu yeşil zemin üstünde üç dilime ayrılmış bir küp.

Kullanım: python3 tools/paket/simge.py   (Pillow ister; çıktılar depoda durur)
"""

from pathlib import Path

from PIL import Image, ImageDraw

OUT = Path(__file__).parent / "simge"
SIDE = 1024
FINE = 4  # Kenarlar yumuşasın diye büyük çizilip küçültülür.
# (üst, sol, sağ) yüzler; üstteki dilimden alttakine.
SLICES = [
    ((0xE9, 0xF7, 0xC8), (0xA9, 0xD8, 0x6B), (0x7F, 0xB8, 0x4A)),
    ((0xB6, 0xE0, 0x7E), (0x6F, 0xB8, 0x55), (0x4B, 0x95, 0x42)),
    ((0x84, 0xC9, 0x68), (0x45, 0x93, 0x4B), (0x2F, 0x73, 0x3C)),
]


def draw(margin: float) -> Image.Image:
    """`margin`: zeminin kenardan uzaklığı. macOS simgeleri kenarda boşluk bırakır."""
    big = SIDE * FINE
    ground = Image.new("RGB", (1, big))
    for y in range(big):
        t = y / big
        ground.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip((38, 82, 48), (13, 36, 23))))
    mask = Image.new("L", (big, big), 0)
    edge = margin * FINE
    ImageDraw.Draw(mask).rounded_rectangle(
        (edge, edge, big - edge - 1, big - edge - 1), radius=(big - 2 * edge) * 0.225, fill=255
    )
    image = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    image.paste(ground.resize((big, big)), (0, 0), mask)

    pen = ImageDraw.Draw(image)
    unit = (big - 2 * edge) / 100
    half, slope = 29 * unit, 29 * unit * 0.56
    thick, gap = 9.5 * unit, 4.2 * unit
    total = 2 * slope + 3 * thick + 2 * gap
    top = big / 2 - total / 2
    # Alttan üste; en üstteki dilim biraz kaymıştır.
    for i in (2, 1, 0):
        x = big / 2 + (3.5 * unit if i == 0 else 0)
        y = top + i * (thick + gap) - (2 * unit if i == 0 else 0)
        light, left, right = SLICES[i]
        mid = y + slope
        pen.polygon([(x - half, mid), (x, mid + slope), (x, mid + slope + thick), (x - half, mid + thick)], fill=left)
        pen.polygon([(x + half, mid), (x, mid + slope), (x, mid + slope + thick), (x + half, mid + thick)], fill=right)
        pen.polygon([(x, y), (x + half, mid), (x, mid + slope), (x - half, mid)], fill=light)
    return image.resize((SIDE, SIDE), Image.LANCZOS)


def main() -> None:
    OUT.mkdir(exist_ok=True)
    mac = draw(100)
    mac.save(OUT / "slicegame.icns")
    full = draw(20)
    full.resize((256, 256), Image.LANCZOS).save(OUT / "slicegame.png")
    full.save(OUT / "slicegame.ico", sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])


if __name__ == "__main__":
    main()
