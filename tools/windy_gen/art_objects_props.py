"""Generate Windy City bashable bench and smashable fire hydrant sprite frames.

Writes crisp top-down RGBA sprites (0/255 alpha) under
campaigns/windy_city/src/sprites/objects/:
  - bench.png, bench_roll_1..6.png         (32x16, 7 frames)
  - hydrant.png, hydrant_tumble_1..6.png   (16x16, 7 frames)

    python3 tools/windy_gen/art_objects_props.py
"""

from __future__ import annotations

from pathlib import Path
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
OBJ_DIR = ROOT / "campaigns" / "windy_city" / "src" / "sprites" / "objects"

OUTLINE = (20, 22, 26, 255)
IRON_HI = (112, 118, 128, 255)
IRON_MID = (64, 68, 76, 255)
IRON_DK = (34, 38, 44, 255)

WOOD_HI = (204, 146, 86, 255)
WOOD_MID = (168, 112, 58, 255)
WOOD_DK = (122, 76, 36, 255)

RED_HI = (248, 88, 68, 255)
RED_MID = (212, 36, 30, 255)
RED_DK = (144, 20, 18, 255)

STEEL_HI = (224, 230, 238, 255)
STEEL_MID = (164, 172, 182, 255)
STEEL_DK = (98, 106, 118, 255)


def rect(img: Image.Image, x0: int, y0: int, x1: int, y1: int, col: tuple[int, int, int, int]) -> None:
    w, h = img.size
    for y in range(max(0, y0), min(h, y1 + 1)):
        for x in range(max(0, x0), min(w, x1 + 1)):
            img.putpixel((x, y), col)


def add_subtle_noise(img: Image.Image, seed: int, amp: int = 5) -> None:
    w, h = img.size
    for y in range(h):
        for x in range(w):
            r, g, b, a = img.getpixel((x, y))
            if a == 0:
                continue
            n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
            n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
            d = ((n >> 16) % (2 * amp + 1)) - amp
            img.putpixel(
                (x, y),
                (
                    max(0, min(255, r + d)),
                    max(0, min(255, g + d)),
                    max(0, min(255, b + d)),
                    255,
                ),
            )


def make_bench_frame(frame: int) -> Image.Image:
    """Create 32x16 bench sprite: frame 0 upright (back North, seat South), 1..6 rolling."""
    img = Image.new("RGBA", (32, 16), (0, 0, 0, 0))
    if frame == 0:
        # Upright Chicago park bench: backrest y=1..5, seat y=6..14, cast-iron arms at ends
        rect(img, 1, 1, 30, 14, OUTLINE)
        # Wooden backrest planks (North)
        rect(img, 3, 2, 28, 5, WOOD_DK)
        rect(img, 3, 2, 28, 3, WOOD_HI)
        # Gap between backrest & seat
        rect(img, 3, 5, 28, 6, IRON_DK)
        # Three oak seat slats
        rect(img, 3, 7, 28, 8, WOOD_HI)
        rect(img, 3, 9, 28, 9, WOOD_DK)
        rect(img, 3, 10, 28, 11, WOOD_MID)
        rect(img, 3, 12, 28, 12, WOOD_DK)
        rect(img, 3, 13, 28, 13, WOOD_MID)
        # Cast-iron side armrests & center frame strap
        for ax0, ax1 in ((1, 3), (28, 30)):
            rect(img, ax0, 2, ax1, 14, OUTLINE)
            rect(img, ax0 + 1, 3, ax1 - 1, 13, IRON_MID)
            rect(img, ax0 + 1, 3, ax0 + 1, 12, IRON_HI)
        rect(img, 15, 3, 16, 13, IRON_DK)
        for bx in (15, 16):
            img.putpixel((bx, 7), IRON_HI)
            img.putpixel((bx, 11), IRON_HI)
    elif frame == 1:
        # Tipping backward onto backrest edge
        rect(img, 2, 0, 29, 11, OUTLINE)
        rect(img, 3, 1, 28, 4, WOOD_MID)
        rect(img, 3, 5, 28, 9, WOOD_DK)
        rect(img, 3, 10, 28, 10, WOOD_HI)
        for ax0, ax1 in ((2, 4), (27, 29)):
            rect(img, ax0, 1, ax1, 10, IRON_MID)
        rect(img, 15, 2, 16, 9, IRON_HI)
    elif frame == 2:
        # Upside down mid-roll: cast-iron underside legs & diagonal X-braces exposed
        rect(img, 2, 2, 29, 13, OUTLINE)
        rect(img, 3, 3, 28, 12, WOOD_DK)
        d = ImageDraw.Draw(img)
        d.line([(4, 4), (15, 11), (27, 4)], fill=IRON_HI, width=1)
        d.line([(4, 11), (15, 4), (27, 11)], fill=IRON_MID, width=1)
        for lx0 in (3, 15, 26):
            rect(img, lx0, 2, lx0 + 2, 13, IRON_HI)
    elif frame == 3:
        # Narrow mid-air flip edge-on
        rect(img, 2, 4, 29, 11, OUTLINE)
        rect(img, 3, 5, 28, 7, WOOD_HI)
        rect(img, 3, 8, 28, 10, WOOD_DK)
        for lx0 in (3, 15, 26):
            rect(img, lx0, 4, lx0 + 2, 11, IRON_MID)
    elif frame == 4:
        # Pitched forward onto front legs
        rect(img, 2, 4, 29, 15, OUTLINE)
        rect(img, 3, 5, 28, 9, WOOD_HI)
        rect(img, 3, 10, 28, 14, WOOD_MID)
        for ax0, ax1 in ((2, 4), (27, 29)):
            rect(img, ax0, 5, ax1, 14, IRON_MID)
        rect(img, 15, 5, 16, 13, IRON_DK)
    elif frame == 5:
        # Skewed 3/4 tumble
        d = ImageDraw.Draw(img)
        d.polygon([(3, 1), (28, 4), (26, 14), (1, 11)], fill=WOOD_MID, outline=OUTLINE)
        d.line([(4, 2), (27, 5)], fill=WOOD_HI, width=2)
        d.line([(3, 6), (26, 9)], fill=IRON_DK, width=1)
        d.line([(2, 1), (1, 11)], fill=IRON_HI, width=2)
        d.line([(28, 4), (26, 14)], fill=IRON_HI, width=2)
    else:  # frame == 6
        # Nearly flat bounce before settling back upright
        rect(img, 1, 2, 30, 14, OUTLINE)
        rect(img, 3, 3, 28, 6, WOOD_MID)
        rect(img, 3, 7, 28, 13, WOOD_HI)
        rect(img, 3, 10, 28, 10, WOOD_DK)
        for ax0, ax1 in ((1, 3), (28, 30)):
            rect(img, ax0, 3, ax1, 13, IRON_MID)
        rect(img, 15, 3, 16, 13, IRON_HI)

    add_subtle_noise(img, 800 + frame, 4)
    return img


def make_hydrant_frame(frame: int) -> Image.Image:
    """Create 16x16 fire hydrant sprite: frame 0 intact, 1..6 sheared & tumbling (2 resting)."""
    img = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
    if frame == 0:
        # Intact upright top-down Chicago fire hydrant
        # Dark cast-iron flange base
        rect(img, 4, 4, 11, 11, OUTLINE)
        # Twin side 2.5" silver hose nozzles (W & E)
        rect(img, 1, 6, 3, 9, OUTLINE)
        rect(img, 2, 7, 3, 8, STEEL_HI)
        rect(img, 12, 6, 14, 9, OUTLINE)
        rect(img, 12, 7, 13, 8, STEEL_MID)
        # Front pumper steamer nozzle (+Y facing street)
        rect(img, 6, 11, 9, 14, OUTLINE)
        rect(img, 7, 12, 8, 13, STEEL_MID)
        # Dome body in bright fire-engine red
        rect(img, 4, 4, 11, 11, RED_DK)
        rect(img, 5, 5, 10, 10, RED_MID)
        rect(img, 5, 5, 7, 7, RED_HI)
        # Silver pentagonal bonnet nut on top center
        rect(img, 7, 6, 8, 9, STEEL_MID)
        rect(img, 6, 7, 9, 8, STEEL_HI)
    elif frame in (1, 3, 5):
        # Diagonal / end-over-end tumble
        d = ImageDraw.Draw(img)
        if frame == 1:
            d.polygon([(3, 4), (11, 2), (13, 10), (5, 13)], fill=RED_MID, outline=OUTLINE)
            rect(img, 8, 3, 11, 6, STEEL_HI)
            rect(img, 4, 10, 7, 12, STEEL_DK)
        elif frame == 3:
            # Tilted bonnet-up showing nozzles
            rect(img, 4, 2, 11, 13, OUTLINE)
            rect(img, 5, 3, 10, 10, RED_MID)
            rect(img, 5, 3, 7, 6, RED_HI)
            rect(img, 6, 11, 9, 13, STEEL_DK)
            rect(img, 2, 5, 4, 7, STEEL_HI)
            rect(img, 11, 5, 13, 7, STEEL_MID)
        else:
            d.polygon([(2, 9), (10, 3), (13, 7), (5, 13)], fill=RED_MID, outline=OUTLINE)
            rect(img, 9, 4, 12, 6, STEEL_HI)
            rect(img, 3, 9, 5, 11, IRON_DK)
    elif frame == 2:
        # Settled resting frame: sheared-off hydrant lying flat on its side
        rect(img, 1, 5, 14, 10, OUTLINE)
        # Jagged sheared iron pipe fracture on left (x=1..3)
        rect(img, 2, 6, 3, 9, STEEL_DK)
        img.putpixel((2, 7), IRON_DK)
        # Ribbed red body (x=4..10)
        rect(img, 4, 6, 10, 9, RED_MID)
        rect(img, 4, 6, 10, 7, RED_HI)
        rect(img, 7, 6, 7, 9, RED_DK)
        # Side nozzles sticking top/bottom
        rect(img, 8, 4, 10, 5, OUTLINE)
        rect(img, 9, 4, 9, 5, STEEL_HI)
        rect(img, 8, 10, 10, 11, OUTLINE)
        rect(img, 9, 10, 9, 11, STEEL_MID)
        # Domed silver bonnet cap on right (x=11..13)
        rect(img, 11, 6, 13, 9, STEEL_MID)
        rect(img, 12, 6, 13, 7, STEEL_HI)
    elif frame == 4:
        # Inverted underside fracture visible
        rect(img, 4, 4, 11, 11, OUTLINE)
        rect(img, 5, 5, 10, 10, IRON_DK)
        rect(img, 6, 6, 9, 9, STEEL_DK)
        img.putpixel((7, 7), IRON_DK)
        img.putpixel((8, 8), IRON_DK)
        rect(img, 2, 7, 3, 8, STEEL_MID)
        rect(img, 12, 7, 13, 8, STEEL_HI)
    else:  # frame == 6
        # Lying vertically before resting
        rect(img, 5, 1, 10, 14, OUTLINE)
        rect(img, 6, 2, 9, 4, STEEL_HI)
        rect(img, 6, 5, 9, 11, RED_MID)
        rect(img, 6, 5, 7, 11, RED_HI)
        rect(img, 4, 7, 5, 9, STEEL_MID)
        rect(img, 10, 7, 11, 9, STEEL_MID)
        rect(img, 6, 12, 9, 13, IRON_DK)

    add_subtle_noise(img, 900 + frame, 4)
    return img


def main() -> int:
    OBJ_DIR.mkdir(parents=True, exist_ok=True)
    bench_files = ["bench.png"] + [f"bench_roll_{i}.png" for i in range(1, 7)]
    for i, name in enumerate(bench_files):
        make_bench_frame(i).save(OBJ_DIR / name)

    hydrant_files = ["hydrant.png"] + [f"hydrant_tumble_{i}.png" for i in range(1, 7)]
    for i, name in enumerate(hydrant_files):
        make_hydrant_frame(i).save(OBJ_DIR / name)

    print(f"Wrote {len(bench_files)} bench frames and {len(hydrant_files)} hydrant frames to {OBJ_DIR}.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
