"""Generate crisp 64x64 alpha-cutout vertical side textures for Windy City.

Synthesizes 9 RGBA vertical textures (with crisp binary alpha 0/255 for clean
palette-index-0 cutout rendering and real sun shadows in `city_shadow.wgsl`),
writes them under campaigns/windy_city/src/tiles/, and registers them under
"side" with `"has_alpha": true` in manifest.json:
  - side_traffic_arm_pole_l.png  (cantilever traffic signal pole near u=0 + streetlamp luminaire + arm + sign + corner signal)
  - side_traffic_arm_pole_r.png  (mirrored cantilever pole near u=63)
  - side_traffic_arm_tip_l.png   (outer mast arm continuation from u=0 with hanging yellow signals + end cap)
  - side_traffic_arm_tip_r.png   (mirrored outer mast arm from u=63)
  - side_streetlight_post.png    (boulevard fluted streetlamp gooseneck post)
  - side_bridge_railing.png      (Chicago River riveted steel truss guardrail)
  - side_river_railing.png       (Riverwalk limestone & wrought-iron balustrade)
  - side_wacker_guardrail.png    (Lower Wacker concrete parapet + W-beam rail)
  - side_park_railing.png        (Grant/Lincoln Park green spear-top iron fence)

    python3 tools/windy_gen/art_tiles_vertical.py
"""

from __future__ import annotations

import json
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
TILES_DIR = ROOT / "campaigns" / "windy_city" / "src" / "tiles"
MANIFEST_PATH = TILES_DIR / "manifest.json"


def blank_rgba() -> Image.Image:
    return Image.new("RGBA", (64, 64), (0, 0, 0, 0))


def rect(img: Image.Image, x0: int, y0: int, x1: int, y1: int, col: tuple[int, int, int, int]) -> None:
    for y in range(max(0, y0), min(64, y1 + 1)):
        for x in range(max(0, x0), min(64, x1 + 1)):
            img.putpixel((x, y), col)


def line_thick(
    img: Image.Image,
    p0: tuple[int, int],
    p1: tuple[int, int],
    width: int,
    col: tuple[int, int, int, int],
) -> None:
    d = ImageDraw.Draw(img)
    d.line([p0, p1], fill=col, width=width)


def add_noise(img: Image.Image, seed: int, amp: int = 8) -> None:
    for y in range(64):
        for x in range(64):
            r, g, b, a = img.getpixel((x, y))
            if a == 0:
                continue
            n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
            n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
            d = (((n >> 16) % (2 * amp + 1)) - amp)
            img.putpixel(
                (x, y),
                (
                    max(0, min(255, r + d)),
                    max(0, min(255, g + d)),
                    max(0, min(255, b + d)),
                    255,
                ),
            )


def _draw_hanging_signal(img: Image.Image, cx: int, arm_y_bot: int = 18) -> None:
    """Draw a hanging Chicago yellow 3-lens signal head centered around `cx`."""
    outline = (22, 24, 28, 255)
    y_lit = (242, 198, 56, 255)
    y_mid = (214, 166, 36, 255)
    y_dark = (148, 108, 18, 255)
    visor = (32, 36, 42, 255)

    # Suspension bracket gripping mast arm
    rect(img, cx - 1, arm_y_bot - 3, cx + 1, arm_y_bot, (58, 64, 72, 255))
    # Yellow housing body (9x12)
    x0, x1 = cx - 4, cx + 4
    y0, y1 = arm_y_bot + 1, arm_y_bot + 12
    rect(img, x0, y0, x1, y1, outline)
    rect(img, x0 + 1, y0 + 1, x1 - 1, y1 - 1, y_mid)
    rect(img, x0 + 1, y0 + 1, x0 + 2, y1 - 2, y_lit)
    rect(img, x1 - 1, y0 + 2, x1 - 1, y1 - 1, y_dark)
    # Three dark recessed visor cavities (unlit, so live overhead lenses lead)
    for ly in (y0 + 2, y0 + 5, y0 + 8):
        rect(img, cx - 2, ly, cx + 2, ly + 2, outline)
        rect(img, cx - 1, ly + 1, cx + 1, ly + 1, visor)


def _draw_lane_sign(img: Image.Image, x0: int, y0: int) -> None:
    """White regulatory lane-control sign ('<- ONLY') mounted on the mast arm."""
    border = (32, 36, 42, 255)
    white = (232, 236, 242, 255)
    shadow = (184, 190, 200, 255)
    ink = (28, 30, 36, 255)
    rect(img, x0, y0, x0 + 7, y0 + 8, border)
    rect(img, x0 + 1, y0 + 1, x0 + 6, y0 + 7, white)
    rect(img, x0 + 1, y0 + 7, x0 + 6, y0 + 7, shadow)
    # Arrow glyph
    rect(img, x0 + 3, y0 + 2, x0 + 4, y0 + 5, ink)
    img.putpixel((x0 + 2, y0 + 3), ink)
    img.putpixel((x0 + 5, y0 + 3), ink)


def make_traffic_arm_pole_l() -> Image.Image:
    """Galvanized steel cantilever pole near u=0 with top luminaire, mast arm, signs & corner signal."""
    img = blank_rgba()
    outline = (24, 28, 34, 255)
    galv_hi = (206, 214, 224, 255)
    galv_lit = (168, 178, 190, 255)
    galv_mid = (122, 132, 144, 255)
    galv_dark = (68, 74, 84, 255)

    # Bolted steel base pedestal & flange at corner (u=0..8, v=56..63)
    rect(img, 0, 58, 8, 63, galv_dark)
    rect(img, 1, 56, 7, 60, galv_mid)
    rect(img, 1, 56, 3, 59, galv_lit)
    rect(img, 1, 60, 2, 61, galv_hi)
    rect(img, 6, 60, 7, 61, galv_hi)

    # Tapered vertical galvanized pole shaft (u=1..6, v=4..56)
    rect(img, 1, 5, 6, 56, galv_mid)
    rect(img, 1, 5, 2, 56, galv_hi)
    rect(img, 5, 5, 6, 56, galv_dark)
    rect(img, 1, 4, 6, 5, galv_hi)

    # Curved top luminaire arm arching right over intersection (u=5..24, v=2..7)
    line_thick(img, (4, 7), (12, 3), 2, galv_dark)
    line_thick(img, (4, 6), (12, 2), 2, galv_lit)
    line_thick(img, (12, 2), (21, 4), 2, galv_lit)
    # LED cobrahead luminaire housing
    rect(img, 19, 3, 25, 5, galv_mid)
    rect(img, 20, 3, 24, 4, galv_hi)
    rect(img, 20, 6, 24, 6, (246, 242, 214, 255))

    # Corner signal head bolted to the side of the pole (u=7..12, v=33..45)
    rect(img, 6, 35, 8, 36, galv_dark)
    rect(img, 6, 42, 8, 43, galv_dark)
    rect(img, 7, 33, 12, 45, outline)
    rect(img, 8, 34, 11, 44, (226, 178, 40, 255))
    for ly in (35, 38, 41):
        rect(img, 9, ly, 11, ly + 1, (30, 34, 40, 255))
    # Lower pedestrian walk/dont-walk box on pole (v=47..52)
    rect(img, 7, 47, 11, 52, outline)
    rect(img, 8, 48, 10, 51, (48, 52, 58, 255))

    # Heavy mast-arm collar clamp on pole (u=1..9, v=13..21)
    rect(img, 1, 13, 9, 21, galv_dark)
    rect(img, 1, 14, 8, 20, galv_mid)
    rect(img, 2, 14, 7, 16, galv_hi)

    # Tapered horizontal cantilever mast arm extending cleanly right to u=63 (v=15..19)
    rect(img, 9, 15, 42, 19, galv_mid)
    rect(img, 9, 15, 42, 16, galv_hi)
    rect(img, 9, 19, 42, 19, galv_dark)
    rect(img, 43, 15, 63, 18, galv_mid)
    rect(img, 43, 15, 63, 16, galv_hi)
    rect(img, 43, 18, 63, 18, galv_dark)

    # Blue Chicago street-name plaque clamped on mast arm (u=11..30, v=14..20)
    rect(img, 11, 14, 30, 20, (242, 246, 252, 255))
    rect(img, 12, 15, 29, 19, (28, 84, 164, 255))
    rect(img, 14, 16, 20, 17, (236, 240, 248, 255))
    rect(img, 22, 16, 27, 17, (236, 240, 248, 255))

    # White lane sign (u=35..42) and inner hanging signal head (cx=50)
    _draw_lane_sign(img, 35, 14)
    _draw_hanging_signal(img, 51, arm_y_bot=18)

    add_noise(img, 101, 4)
    return img


def make_traffic_arm_pole_r() -> Image.Image:
    """Mirrored cantilever pole near u=63 extending arm toward u=0."""
    return make_traffic_arm_pole_l().transpose(Image.Transpose.FLIP_LEFT_RIGHT)


def make_traffic_arm_tip_l() -> Image.Image:
    """Outer mast arm entering at u=0 with two hanging yellow signal heads & end cap at u=48."""
    img = blank_rgba()
    galv_hi = (206, 214, 224, 255)
    galv_mid = (122, 132, 144, 255)
    galv_dark = (68, 74, 84, 255)

    # Outer tapered horizontal mast arm (u=0..46, v=15..18 tapering to v=16..18)
    rect(img, 0, 15, 23, 18, galv_mid)
    rect(img, 0, 15, 23, 16, galv_hi)
    rect(img, 0, 18, 23, 18, galv_dark)
    rect(img, 24, 16, 46, 18, galv_mid)
    rect(img, 24, 16, 46, 16, galv_hi)
    rect(img, 24, 18, 46, 18, galv_dark)
    # Bolted steel end cap (u=47..48, v=15..19)
    rect(img, 47, 15, 48, 19, galv_dark)
    rect(img, 47, 16, 47, 17, galv_hi)

    # Two hanging yellow signal heads + center white lane sign
    _draw_hanging_signal(img, 12, arm_y_bot=18)
    _draw_lane_sign(img, 21, 14)
    _draw_hanging_signal(img, 36, arm_y_bot=18)

    add_noise(img, 102, 4)
    return img


def make_traffic_arm_tip_r() -> Image.Image:
    """Mirrored outer mast arm entering at u=63 terminating near u=15."""
    return make_traffic_arm_tip_l().transpose(Image.Transpose.FLIP_LEFT_RIGHT)


def make_streetlight_post() -> Image.Image:
    """Classic Chicago boulevard fluted cast-iron streetlamp post."""
    img = blank_rgba()
    iron_lit = (88, 96, 104, 255)
    iron_mid = (52, 58, 66, 255)
    iron_dark = (26, 30, 36, 255)

    # Fluted cast-iron base pedestal (x=26..37, y=51..63)
    rect(img, 26, 56, 37, 63, iron_dark)
    rect(img, 27, 56, 35, 62, iron_mid)
    rect(img, 27, 56, 29, 61, iron_lit)
    rect(img, 28, 51, 35, 56, iron_mid)
    rect(img, 28, 51, 30, 55, iron_lit)
    rect(img, 27, 50, 36, 51, iron_lit)

    # Slim vertical fluted shaft (x=30..33, y=7..50)
    rect(img, 30, 7, 33, 50, iron_mid)
    rect(img, 30, 7, 31, 50, iron_lit)
    rect(img, 33, 7, 33, 50, iron_dark)

    # Sweeping curved gooseneck arm arching right (y=3..11, x=29..46)
    line_thick(img, (31, 9), (36, 5), 3, iron_mid)
    line_thick(img, (36, 5), (42, 5), 3, iron_lit)
    line_thick(img, (42, 5), (46, 7), 2, iron_mid)
    rect(img, 29, 7, 34, 9, iron_lit)

    # Cobra-head luminaire hood + warm glowing lens underside
    rect(img, 40, 6, 49, 9, iron_dark)
    rect(img, 41, 5, 48, 8, iron_lit)
    rect(img, 41, 9, 48, 11, (245, 224, 152, 255))
    rect(img, 42, 10, 47, 12, (255, 244, 198, 255))

    add_noise(img, 202, 4)
    return img


def make_bridge_railing() -> Image.Image:
    """Chicago River bascule bridge riveted steel truss guardrail."""
    img = blank_rgba()
    st_lit = (128, 138, 148, 255)
    st_mid = (84, 92, 102, 255)
    st_dark = (42, 48, 56, 255)
    rivet = (176, 184, 192, 255)

    # Diagonal X-bracing struts across bays (x=4..30 and x=33..59, y=30..57)
    for bx0, bx1 in [(4, 30), (33, 59)]:
        line_thick(img, (bx0, 30), (bx1, 57), 3, st_dark)
        line_thick(img, (bx0, 30), (bx1, 57), 2, st_mid)
        line_thick(img, (bx1, 30), (bx0, 57), 3, st_dark)
        line_thick(img, (bx1, 30), (bx0, 57), 2, st_lit)
        # Center gusset plate
        cx = (bx0 + bx1) // 2
        rect(img, cx - 2, 42, cx + 2, 45, st_mid)
        img.putpixel((cx, 43), rivet)

    # Heavy top chord (y=26..30) and lower steel curb beam (y=57..63)
    rect(img, 0, 26, 63, 30, st_dark)
    rect(img, 0, 26, 63, 28, st_lit)
    rect(img, 0, 29, 63, 29, st_mid)

    rect(img, 0, 57, 63, 63, st_dark)
    rect(img, 0, 57, 63, 59, st_mid)
    rect(img, 0, 57, 63, 57, st_lit)

    # Vertical riveted stanchions (x=0..4, 30..33, 59..63)
    for sx0, sx1 in [(0, 4), (30, 33), (59, 63)]:
        rect(img, sx0, 25, sx1, 63, st_dark)
        rect(img, sx0, 25, sx1 - 1, 62, st_mid)
        rect(img, sx0, 25, sx0 + 1, 62, st_lit)
        for ry in (28, 36, 44, 52, 59):
            img.putpixel((sx0 + 1, ry), rivet)

    add_noise(img, 303, 6)
    return img


def make_river_railing() -> Image.Image:
    """Chicago Riverwalk ornamental wrought-iron & limestone balustrade."""
    img = blank_rgba()
    stone_lit = (206, 198, 178, 255)
    stone_mid = (168, 160, 142, 255)
    stone_dark = (112, 106, 94, 255)
    iron_lit = (68, 74, 82, 255)
    iron_mid = (36, 40, 46, 255)
    iron_dark = (18, 20, 24, 255)

    # Iron horizontal rails (y=36..38, 43..44, 53..55)
    rect(img, 5, 36, 58, 38, iron_dark)
    rect(img, 5, 36, 58, 37, iron_lit)
    rect(img, 5, 43, 58, 44, iron_mid)
    rect(img, 5, 53, 58, 55, iron_dark)
    rect(img, 5, 53, 58, 53, iron_lit)

    # Evenly spaced vertical iron pickets + decorative frieze rings
    for px in (9, 14, 19, 24, 29, 34, 39, 44, 49, 54):
        rect(img, px, 38, px + 1, 53, iron_mid)
        rect(img, px, 38, px, 53, iron_lit)
        # Decorative upper ring motif between y=39..42
        if px + 4 < 57:
            rect(img, px + 2, 39, px + 3, 39, iron_lit)
            rect(img, px + 2, 42, px + 3, 42, iron_dark)
            img.putpixel((px + 1, 40), iron_mid)
            img.putpixel((px + 4, 41), iron_mid)

    # Weathered limestone base curb (y=56..63)
    rect(img, 0, 56, 63, 63, stone_dark)
    rect(img, 0, 56, 63, 60, stone_mid)
    rect(img, 0, 56, 63, 57, stone_lit)
    # Stone mortar joints
    for jx in (21, 42):
        rect(img, jx, 57, jx, 63, stone_dark)

    # Limestone end piers (x=0..4, 59..63, y=32..63) with bevelled capstones
    for px0, px1 in [(0, 4), (59, 63)]:
        rect(img, px0, 34, px1, 63, stone_dark)
        rect(img, px0, 34, px1 - 1, 62, stone_mid)
        rect(img, px0, 34, px0 + 1, 61, stone_lit)
        # Capstone
        rect(img, px0, 32, px1, 35, stone_lit)
        rect(img, px0, 35, px1, 35, stone_dark)

    add_noise(img, 404, 5)
    return img


def make_wacker_guardrail() -> Image.Image:
    """Lower Wacker trench concrete parapet + corrugated galvanized W-beam guardrail."""
    img = blank_rgba()
    conc_lit = (176, 172, 162, 255)
    conc_mid = (138, 134, 126, 255)
    conc_dark = (88, 86, 80, 255)
    galv_lit = (188, 194, 202, 255)
    galv_mid = (132, 138, 146, 255)
    galv_dark = (72, 76, 84, 255)

    # Steel I-beam posts (x=6..9, 29..32, 54..57, y=34..46)
    for px0, px1 in [(6, 9), (29, 32), (54, 57)]:
        rect(img, px0, 34, px1, 46, galv_dark)
        rect(img, px0 + 1, 34, px1 - 1, 45, galv_mid)

    # Corrugated W-beam highway guardrail (y=34..42)
    rect(img, 0, 34, 63, 42, galv_dark)
    rect(img, 0, 35, 63, 36, galv_lit)
    rect(img, 0, 37, 63, 38, galv_mid)
    rect(img, 0, 39, 63, 40, galv_lit)
    rect(img, 0, 41, 63, 41, galv_dark)

    # Hazard reflector tabs at post positions
    for rx in (7, 30, 55):
        rect(img, rx, 36, rx + 1, 38, (242, 198, 42, 255))

    # Concrete Jersey parapet base (y=46..63)
    rect(img, 0, 46, 63, 63, conc_dark)
    rect(img, 0, 46, 63, 59, conc_mid)
    rect(img, 0, 46, 63, 48, conc_lit)
    rect(img, 0, 49, 63, 49, conc_dark)
    for sx in (0, 32):
        rect(img, sx, 47, sx, 63, conc_dark)

    add_noise(img, 505, 5)
    return img


def make_park_railing() -> Image.Image:
    """Grant Park / Lincoln Park dark-green wrought-iron spear-top fence."""
    img = blank_rgba()
    stone_lit = (196, 190, 174, 255)
    stone_mid = (152, 146, 134, 255)
    stone_dark = (102, 98, 90, 255)
    grn_lit = (62, 114, 78, 255)
    grn_mid = (34, 72, 48, 255)
    grn_dark = (18, 40, 26, 255)

    # Horizontal twin iron rails (y=39..41, 54..56)
    rect(img, 0, 39, 63, 41, grn_dark)
    rect(img, 0, 39, 63, 40, grn_lit)
    rect(img, 0, 54, 63, 56, grn_dark)
    rect(img, 0, 54, 63, 55, grn_lit)

    # Vertical spear-top pickets every 5px
    for px in range(6, 60, 5):
        rect(img, px, 36, px + 1, 58, grn_mid)
        rect(img, px, 36, px, 58, grn_lit)
        # Spear finial tip
        img.putpixel((px, 34), grn_lit)
        img.putpixel((px, 35), grn_lit)
        img.putpixel((px + 1, 35), grn_dark)

    # End posts (x=0..3, 60..63, y=34..58)
    for px0, px1 in [(0, 3), (60, 63)]:
        rect(img, px0, 34, px1, 58, grn_dark)
        rect(img, px0, 35, px1 - 1, 57, grn_mid)
        rect(img, px0, 34, px0 + 1, 57, grn_lit)

    # Low limestone curb (y=58..63)
    rect(img, 0, 58, 63, 63, stone_dark)
    rect(img, 0, 58, 63, 61, stone_mid)
    rect(img, 0, 58, 63, 59, stone_lit)

    add_noise(img, 606, 4)
    return img


NEW_SIDES = [
    ("side_traffic_arm_pole_l.png", make_traffic_arm_pole_l),
    ("side_traffic_arm_pole_r.png", make_traffic_arm_pole_r),
    ("side_traffic_arm_tip_l.png", make_traffic_arm_tip_l),
    ("side_traffic_arm_tip_r.png", make_traffic_arm_tip_r),
    ("side_streetlight_post.png", make_streetlight_post),
    ("side_bridge_railing.png", make_bridge_railing),
    ("side_river_railing.png", make_river_railing),
    ("side_wacker_guardrail.png", make_wacker_guardrail),
    ("side_park_railing.png", make_park_railing),
]
OBSOLETE_SIDES = {"side_traffic_post.png"}


def register_sides(files: list[str]) -> int:
    manifest = json.loads(MANIFEST_PATH.read_text())
    entries = [e for e in manifest["side"] if e["file"] not in OBSOLETE_SIDES]
    by_file = {e["file"]: e for e in entries}
    added = 0
    for fname in files:
        if fname in by_file:
            by_file[fname]["has_alpha"] = True
        else:
            entry = {"index": len(entries), "file": fname, "has_alpha": True}
            entries.append(entry)
            by_file[fname] = entry
            added += 1
    for i, entry in enumerate(entries):
        entry["index"] = i
    manifest["side"] = entries
    assert len(entries) <= 255, f"Side count {len(entries)} exceeds 255!"
    MANIFEST_PATH.write_text(json.dumps(manifest, indent=2) + "\n")
    for old_name in OBSOLETE_SIDES:
        old_path = TILES_DIR / old_name
        if old_path.exists():
            old_path.unlink()
    return added


def main() -> int:
    for fname, fn in NEW_SIDES:
        fn().save(TILES_DIR / fname)
    added = register_sides([f for f, _ in NEW_SIDES])
    print(f"Wrote {len(NEW_SIDES)} vertical alpha-cutout side tiles ({added} newly registered).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
