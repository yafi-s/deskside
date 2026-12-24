"""Makes the pictures for the Microsoft Store package from the app icon.

    python packaging/make-assets.py
        writes the logos into packaging/assets

    python packaging/make-assets.py --listing one.png two.png
        also makes packaging/listing, for uploading by hand in Partner Center:
        the 300x300 icon, and the given pictures of the window on a plain
        1920x1080 background, because the Store refuses small screenshots

Needs Pillow (pip install pillow).
"""

import sys
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
ICON = Image.open(HERE.parent / "crates/app/assets/icon.png").convert("RGBA")
NIGHT = (0x1B, 0x1B, 0x1A, 255)


def save(folder: str, name: str, side: int, icon: float = 1.0) -> None:
    """The icon in the middle of an empty square; `icon` is its share of the width."""
    inner = round(side * icon)
    small = ICON.resize((inner, inner), Image.Resampling.LANCZOS)
    canvas = Image.new("RGBA", (side, side))
    canvas.paste(small, ((side - inner) // 2,) * 2)
    path = HERE / folder / name
    path.parent.mkdir(exist_ok=True)
    canvas.save(path, optimize=True)


for scale in (100, 200, 400):
    save("assets", f"StoreLogo.scale-{scale}.png", 50 * scale // 100)
    save("assets", f"Square44x44Logo.scale-{scale}.png", 44 * scale // 100)
    save("assets", f"Square150x150Logo.scale-{scale}.png", 150 * scale // 100, 0.5)
# Taskbar, Start and Search. The "unplated" ones keep Windows from putting a
# coloured square behind the icon, on dark and on light backgrounds.
for side in (16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256):
    for form in ("", "_altform-unplated", "_altform-lightunplated"):
        save("assets", f"Square44x44Logo.targetsize-{side}{form}.png", side)

if "--listing" in sys.argv:
    save("listing", "app-tile-icon.png", 300, 0.8)
    for name in sys.argv[sys.argv.index("--listing") + 1 :]:
        window = Image.open(name).convert("RGBA")
        page = Image.new("RGBA", (1920, 1080), NIGHT)
        if window.height > 1040:
            window.thumbnail((1880, 1040), Image.Resampling.LANCZOS)
        page.alpha_composite(window, ((1920 - window.width) // 2, (1080 - window.height) // 2))
        page.convert("RGB").save(HERE / "listing" / f"screenshot-{Path(name).stem}.png", optimize=True)
