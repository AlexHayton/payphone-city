"""Generate clean standard roof tiles and iconic Chicago landmark tiles.

Creates 7 new 64x64 lid tiles and 3 new 64x64 side tiles under
`campaigns/windy_city/src/tiles/`, matching the palette and art style of the
existing Windy City tileset.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from png_io import Image, clamp8, rgb

ROOT = Path(__file__).resolve().parents[2]
TILES_DIR = ROOT / "campaigns" / "windy_city" / "src" / "tiles"
MANIFEST_PATH = TILES_DIR / "manifest.json"


def h2(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def make_tar_plain() -> Image:
    """Seamless weathered warm dark-brown/charcoal tar-and-gravel roof."""
    img = Image(64, 64)
    for y in range(64):
        seam_y = (y % 32 == 0)
        for x in range(64):
            n1 = (h2(x, y, 101) & 255) / 255.0 - 0.5
            n2 = (h2(x // 4, y // 4, 102) & 255) / 255.0 - 0.5
            n3 = (h2(x // 16, y // 16, 103) & 255) / 255.0 - 0.5
            delta = n1 * 12 + n2 * 8 + n3 * 5
            if seam_y:
                delta -= 7
            r = clamp8(78 + delta)
            g = clamp8(68 + delta * 0.92)
            b = clamp8(60 + delta * 0.85)
            img.put(x, y, (r, g, b, 255))
    return img


def make_dark_plain() -> Image:
    """Seamless dark slate-charcoal EPDM/asphalt skyscraper roof."""
    img = Image(64, 64)
    for y in range(64):
        for x in range(64):
            n1 = (h2(x, y, 201) & 255) / 255.0 - 0.5
            n2 = (h2(x // 8, y // 8, 202) & 255) / 255.0 - 0.5
            delta = n1 * 6 + n2 * 5
            if x % 32 == 0 or y % 32 == 0:
                delta -= 5
            r = clamp8(53 + delta)
            g = clamp8(55 + delta)
            b = clamp8(60 + delta * 1.05)
            img.put(x, y, (r, g, b, 255))
    return img


def make_concrete_plain() -> Image:
    """Seamless weathered warm light-grey limestone/concrete slab roof."""
    img = Image(64, 64)
    for y in range(64):
        for x in range(64):
            n1 = (h2(x, y, 301) & 255) / 255.0 - 0.5
            n2 = (h2(x // 4, y // 4, 302) & 255) / 255.0 - 0.5
            n3 = (h2(x // 16, y // 16, 303) & 255) / 255.0 - 0.5
            delta = n1 * 7 + n2 * 8 + n3 * 7
            if x % 32 == 0 or y % 32 == 0:
                delta -= 10
            elif x % 32 == 1 or y % 32 == 1:
                delta += 4
            r = clamp8(138 + delta)
            g = clamp8(126 + delta * 0.94)
            b = clamp8(109 + delta * 0.86)
            img.put(x, y, (r, g, b, 255))
    return img


def make_white_plain() -> Image:
    """Seamless pale off-white/cream rolled-membrane roof."""
    img = Image(64, 64)
    for y in range(64):
        seam = (y % 16 == 0)
        for x in range(64):
            n1 = (h2(x, y, 401) & 255) / 255.0 - 0.5
            n2 = (h2(x // 8, y // 8, 402) & 255) / 255.0 - 0.5
            delta = n1 * 5 + n2 * 6
            if seam:
                delta -= 9
            elif y % 16 == 1:
                delta += 3
            r = clamp8(226 + delta)
            g = clamp8(223 + delta)
            b = clamp8(207 + delta * 0.95)
            img.put(x, y, (r, g, b, 255))
    return img


def make_diamond() -> Image:
    """Crain Communications ('The Diamond Building') angled white diamond crown."""
    img = make_white_plain()
    # Dark parapet border
    img.draw_rect(0, 0, 64, 64, (120, 122, 128, 255))
    img.draw_rect(1, 1, 62, 62, (165, 168, 174, 255))
    # Drop shadow SE of diamond crown
    shadow_pts = [(35, 8), (59, 34), (35, 60), (11, 34)]
    img.fill_poly(shadow_pts, (70, 74, 82, 110), blend=True)
    # Outer diamond roof slope (lit bright white/silver-blue)
    outer = [(32, 4), (58, 32), (32, 60), (6, 32)]
    img.fill_poly(outer, (238, 242, 248, 255))
    # Faceted skylight slopes (NW bright, SE cool slate)
    img.fill_poly([(32, 4), (32, 32), (6, 32)], (250, 252, 255, 255))
    img.fill_poly([(32, 4), (58, 32), (32, 32)], (215, 224, 236, 255))
    img.fill_poly([(6, 32), (32, 32), (32, 60)], (195, 206, 220, 255))
    img.fill_poly([(32, 32), (58, 32), (32, 60)], (162, 178, 198, 255))
    # Mullion ribs across the diamond glass
    for t in (0.25, 0.5, 0.75):
        px = int(6 + t * 52)
        img.draw_line(32, 4, px, 32, (120, 134, 152, 255))
        img.draw_line(32, 60, px, 32, (104, 118, 138, 255))
    img.draw_line(32, 4, 58, 32, (110, 120, 135, 255))
    img.draw_line(58, 32, 32, 60, (90, 102, 118, 255))
    img.draw_line(32, 60, 6, 32, (105, 118, 134, 255))
    img.draw_line(6, 32, 32, 4, (130, 140, 154, 255))
    # Ridge spire highlight
    img.fill_circle(32, 32, 2.5, (255, 255, 255, 255))
    return img


def make_chevron() -> Image:
    """Two Prudential Plaza stepped granite chevron/pyramid spire crown."""
    img = make_concrete_plain()
    img.draw_rect(0, 0, 64, 64, (74, 72, 70, 255))
    # Stepped granite setbacks
    img.fill_rect(6, 6, 52, 52, (130, 124, 116, 255))
    img.draw_rect(6, 6, 52, 52, (82, 78, 72, 255))
    img.fill_rect(12, 12, 40, 40, (152, 145, 136, 255))
    img.draw_rect(12, 12, 40, 40, (92, 86, 80, 255))
    # Sloped pyramid facets converging to central spire
    img.fill_poly([(16, 16), (48, 16), (32, 32)], (196, 190, 182, 255))
    img.fill_poly([(16, 16), (32, 32), (16, 48)], (176, 170, 162, 255))
    img.fill_poly([(48, 16), (48, 48), (32, 32)], (140, 134, 126, 255))
    img.fill_poly([(16, 48), (32, 32), (48, 48)], (114, 108, 102, 255))
    # Diagonal chevron ribs
    img.draw_line(16, 16, 48, 48, (76, 72, 68, 255))
    img.draw_line(48, 16, 16, 48, (76, 72, 68, 255))
    # Spire shadow & mast
    img.draw_line(32, 32, 42, 42, (48, 46, 44, 160), thickness=2, blend=True)
    img.fill_circle(32, 32, 3.0, (220, 224, 232, 255))
    img.fill_circle(32, 32, 1.5, (255, 255, 255, 255))
    return img


FONT_5X7 = {
    "D": ["11110", "10001", "10001", "10001", "10001", "10001", "11110"],
    "R": ["11110", "10001", "10001", "11110", "10100", "10010", "10001"],
    "A": ["01110", "10001", "10001", "11111", "10001", "10001", "10001"],
    "K": ["10001", "10010", "10100", "11000", "10100", "10010", "10001"],
    "E": ["11111", "10000", "10000", "11110", "10000", "10000", "11111"],
}


def make_drake_sign() -> Image:
    """Drake Hotel limestone roof with iconic pink/red rooftop 'DRAKE' sign."""
    img = make_concrete_plain()
    # Steel truss shadow on roof
    img.fill_rect(8, 28, 50, 18, (48, 44, 40, 130), blend=True)
    # Dark steel sign frame
    img.fill_rect(6, 20, 52, 19, (46, 36, 36, 255))
    img.draw_rect(6, 20, 52, 19, (84, 70, 68, 255))
    # Crisp glowing coral-pink neon letters: DRAKE
    x_cur = 11
    for ch in "DRAKE":
        glyph = FONT_5X7[ch]
        for gy, row in enumerate(glyph):
            for gx, bit in enumerate(row):
                if bit == "1":
                    # 1px wide + 1px right bolding = 2px stroke, 2px tall
                    img.fill_rect(x_cur + gx, 22 + gy * 2, 2, 2, (245, 92, 112, 255))
                    img.put(x_cur + gx, 22 + gy * 2, (255, 165, 178, 255))
        x_cur += 9
    return img


def make_post_office() -> Image:
    """Monumental 1920s Art Deco limestone facade with strong vertical piers."""
    img = Image(64, 64)
    # Base limestone ashlar
    for y in range(64):
        for x in range(64):
            n = ((h2(x, y, 501) & 255) / 255.0 - 0.5) * 8
            c = (clamp8(168 + n), clamp8(158 + n * 0.95), clamp8(140 + n * 0.88), 255)
            img.put(x, y, c)
    # Top cornice band
    img.fill_rect(0, 0, 64, 7, (124, 116, 102, 255))
    img.fill_rect(0, 7, 64, 2, (86, 78, 68, 255))
    # Vertical Art Deco window bays (4 columns across 64px: 16px pitch)
    for bx in (4, 20, 36, 52):
        # Pier shadow
        img.fill_rect(bx - 1, 9, 10, 55, (72, 66, 58, 255))
        # Dark recessed window column across 2 floors
        for wy in (12, 30, 48):
            img.fill_rect(bx, wy, 8, 12, (38, 46, 54, 255))
            # Mullion & warm interior glint
            img.fill_rect(bx + 3, wy + 1, 2, 10, (66, 72, 80, 255))
            img.fill_rect(bx + 1, wy + 2, 2, 4, (92, 108, 124, 255))
            # Cast-iron spandrel panel
            img.fill_rect(bx, wy + 12, 8, 6, (96, 94, 90, 255))
    return img


def make_monadnock() -> Image:
    """Deep oxblood-brown Chicago masonry with rhythmic projecting bay windows."""
    img = Image(64, 64)
    # Rich dark oxblood/brown brick
    for y in range(64):
        mortar = (y % 4 == 0)
        for x in range(64):
            n = ((h2(x, y, 601) & 255) / 255.0 - 0.5) * 10
            base = (102, 50, 42) if not mortar else (76, 38, 32)
            img.put(x, y, (clamp8(base[0] + n), clamp8(base[1] + n * 0.6), clamp8(base[2] + n * 0.5), 255))
    # Subtle corbeled top parapet (Monadnock's famous clean masonry flare)
    img.fill_rect(0, 0, 64, 4, (122, 62, 52, 255))
    img.fill_rect(0, 4, 64, 2, (64, 30, 26, 255))
    # Three projecting vertical bay-window stacks
    for bx in (5, 25, 45):
        # Bay projection shading
        img.fill_rect(bx, 6, 14, 58, (118, 58, 48, 255))
        img.fill_rect(bx + 13, 6, 2, 58, (54, 26, 22, 255))
        for wy in (10, 28, 46):
            # Center & angled side panes
            img.fill_rect(bx + 1, wy, 3, 12, (34, 40, 48, 255))
            img.fill_rect(bx + 5, wy, 4, 12, (48, 58, 70, 255))
            img.fill_rect(bx + 10, wy, 3, 12, (34, 40, 48, 255))
            # Sill
            img.fill_rect(bx, wy + 12, 14, 2, (82, 40, 34, 255))
    return img


def make_dearborn_station() -> Image:
    """Romanesque Revival red-brick and terracotta arched facade."""
    img = Image(64, 64)
    for y in range(64):
        for x in range(64):
            n = ((h2(x, y, 701) & 255) / 255.0 - 0.5) * 12
            img.put(x, y, (clamp8(146 + n), clamp8(68 + n * 0.6), clamp8(50 + n * 0.5), 255))
    # Terracotta cornice & string courses
    img.fill_rect(0, 0, 64, 5, (182, 118, 86, 255))
    img.fill_rect(0, 5, 64, 2, (92, 42, 30, 255))
    img.fill_rect(0, 33, 64, 3, (176, 124, 92, 255))
    # Arched Romanesque windows (3 bays per floor, 2 floors)
    for bx in (6, 26, 46):
        for wy in (12, 40):
            # Sandstone/terracotta arch trim
            img.fill_circle(bx + 6, wy + 5, 6.5, (186, 146, 112, 255))
            img.fill_rect(bx, wy + 5, 12, 14, (186, 146, 112, 255))
            # Dark arched glass interior
            img.fill_circle(bx + 6, wy + 5, 4.5, (38, 42, 48, 255))
            img.fill_rect(bx + 2, wy + 5, 8, 12, (38, 42, 48, 255))
            # Warm ground-floor lobby glow on lower row
            if wy == 40:
                img.fill_rect(bx + 3, wy + 6, 6, 10, (170, 126, 70, 255))
            # Stone sill
            img.fill_rect(bx - 1, wy + 17, 14, 2, (162, 134, 108, 255))
    return img


NEW_LIDS = [
    ("lid_roof_tar_plain.png", make_tar_plain),
    ("lid_roof_dark_plain.png", make_dark_plain),
    ("lid_roof_concrete_plain.png", make_concrete_plain),
    ("lid_roof_white_plain.png", make_white_plain),
    ("lid_roof_diamond.png", make_diamond),
    ("lid_roof_chevron.png", make_chevron),
    ("lid_roof_drake_sign.png", make_drake_sign),
]

NEW_SIDES = [
    ("side_post_office.png", make_post_office),
    ("side_monadnock.png", make_monadnock),
    ("side_dearborn_station.png", make_dearborn_station),
]


def register_entries(entries: list[dict], new_files: list[str]) -> None:
    existing = {e["file"] for e in entries}
    next_idx = max((e["index"] for e in entries), default=-1) + 1
    for fname in new_files:
        if fname not in existing:
            entries.append({"index": next_idx, "file": fname, "has_alpha": False})
            next_idx += 1


def main() -> int:
    for fname, fn in NEW_LIDS + NEW_SIDES:
        img = fn()
        img.write_png(TILES_DIR / fname, overwrite=True)
        print(f"Wrote {fname}")

    manifest = json.loads(MANIFEST_PATH.read_text())
    register_entries(manifest["lid"], [f for f, _ in NEW_LIDS])
    register_entries(manifest["side"], [f for f, _ in NEW_SIDES])
    MANIFEST_PATH.write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"Updated manifest: {len(manifest['side'])} side, {len(manifest['lid'])} lid")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
