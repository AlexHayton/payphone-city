"""Generate fixed and new seamless layout lid tiles for Windy City.

All synthesized tiles derive strictly from unmodified interior regions:
  - x=12..53 of lid_road_lane.png, lid_road_lane_patched.png,
    lid_road_lane_manhole.png, lid_road_lane_arrow.png, lid_road_plate.png,
    lid_road_crosswalk_stop.png
  - y=0..47 of lid_kerb_gutter.png
  - lid_sidewalk.png, lid_hydrant.png, lid_storm_grate.png,
    lid_pavement_bench.png, lid_pavement_shadow_n.png

Re-running this script 1x or 10x produces byte-for-byte identical PNGs.

Fixes in-place:
  - Removes double-curb outer grey lips on all road edge tiles
  - Tightens two-way yellow centerline to x=2..3 (matching median double-yellow)
  - Matches lid_kerb_gutter.png's bottom asphalt strip (y=48..63) to road asphalt
  - Rebuilds lid_road_oneway_r, lid_road_oneway_l, lid_road_median_lane,
    lid_road_crosswalk_exit cleanly

Adds & registers in manifest.json:
  - lid_road_crosswalk_mid.png (centered 1-tile mid-block crosswalk)
  - lid_road_oneway_r_arrow.png, lid_road_oneway_l_arrow.png,
    lid_road_median_lane_arrow.png
  - lid_road_crosswalk_stop_r.png, lid_road_crosswalk_exit_r.png
  - lid_road_crosswalk_stop_l.png, lid_road_crosswalk_exit_l.png
  - lid_road_crosswalk_stop_med.png, lid_road_crosswalk_exit_med.png
  - lid_kerb_corner.png, lid_kerb_hydrant.png, lid_kerb_storm_grate.png,
    lid_kerb_bench.png, lid_pavement_shadow_nw.png

    python3 tools/windy_gen/art_tiles_layout.py
"""

from __future__ import annotations

import json
import math
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
TILES_DIR = ROOT / "campaigns" / "windy_city" / "src" / "tiles"
MANIFEST_PATH = TILES_DIR / "manifest.json"

YELLOW_CORE = (196, 156, 68)
YELLOW_AA = (134, 108, 52)
WHITE_LINE = (206, 206, 210)
WHITE_DASH = (206, 206, 210)
WHITE_DASH_AA = (128, 129, 134)


def load_rgb(name: str) -> Image.Image:
    return Image.open(TILES_DIR / name).convert("RGB")


def save_tile(img: Image.Image, name: str) -> None:
    img.convert("RGB").save(TILES_DIR / name)


def blend_rgb(a: tuple[int, int, int], b: tuple[int, int, int], t: float) -> tuple[int, int, int]:
    return (
        max(0, min(255, int(round(a[0] * (1.0 - t) + b[0] * t)))),
        max(0, min(255, int(round(a[1] * (1.0 - t) + b[1] * t)))),
        max(0, min(255, int(round(a[2] * (1.0 - t) + b[2] * t)))),
    )


def make_clean_asphalt_body(lane: Image.Image) -> Image.Image:
    """Build a 64x64 seamless clean asphalt canvas strictly from lid_road_lane x=12..53."""
    out = Image.new("RGB", (64, 64))
    for y in range(64):
        for x in range(64):
            sx = 12 + ((x + 14) % 42)
            out.putpixel((x, y), lane.getpixel((sx, y)))
    return out


def paint_right_shoulder(img: Image.Image, asphalt: Image.Image, y_start: int = 0, y_end: int = 64) -> None:
    """Paint clean asphalt (x=56..58), white shoulder line (x=59..60), asphalt (x=61..63)."""
    for y in range(64):
        for x in range(56, 64):
            base = asphalt.getpixel((x, y))
            if y_start <= y < y_end and x in (59, 60):
                img.putpixel((x, y), WHITE_LINE)
            elif y_start <= y < y_end and x in (58, 61):
                img.putpixel((x, y), blend_rgb(base, WHITE_LINE, 0.35))
            else:
                img.putpixel((x, y), base)


def paint_left_shoulder(img: Image.Image, asphalt: Image.Image, y_start: int = 0, y_end: int = 64) -> None:
    """Mirror of right shoulder: asphalt (x=0..2), white shoulder line (x=3..4), asphalt (x=5..7)."""
    for y in range(64):
        for x in range(0, 8):
            base = asphalt.getpixel((x, y))
            if y_start <= y < y_end and x in (3, 4):
                img.putpixel((x, y), WHITE_LINE)
            elif y_start <= y < y_end and x in (2, 5):
                img.putpixel((x, y), blend_rgb(base, WHITE_LINE, 0.35))
            else:
                img.putpixel((x, y), base)


def paint_left_yellow_centerline(
    img: Image.Image,
    asphalt: Image.Image,
    y_ranges: list[tuple[int, int]] | None = None,
) -> None:
    """Clean x=0..9 and draw tight single yellow centerline at x=2..3 (AA at x=1,4)."""
    if y_ranges is None:
        y_ranges = [(0, 64)]
    active = [False] * 64
    for a, b in y_ranges:
        for y in range(max(0, a), min(64, b)):
            active[y] = True
    for y in range(64):
        for x in range(0, 10):
            base = asphalt.getpixel((x, y))
            if active[y]:
                if x in (2, 3):
                    img.putpixel((x, y), YELLOW_CORE)
                elif x in (1, 4):
                    img.putpixel((x, y), blend_rgb(base, YELLOW_AA, 0.75))
                else:
                    img.putpixel((x, y), base)
            else:
                img.putpixel((x, y), base)


def paint_double_yellow(img: Image.Image, asphalt: Image.Image, y_ranges: list[tuple[int, int]] | None = None) -> None:
    """Draw tight double-yellow median line at x=2..3 and x=6..7."""
    if y_ranges is None:
        y_ranges = [(0, 64)]
    active = [False] * 64
    for a, b in y_ranges:
        for y in range(max(0, a), min(64, b)):
            active[y] = True
    for y in range(64):
        for x in range(0, 10):
            base = asphalt.getpixel((x, y))
            if active[y]:
                if x in (2, 3, 6, 7):
                    img.putpixel((x, y), YELLOW_CORE)
                elif x in (1, 4, 5, 8):
                    img.putpixel((x, y), blend_rgb(base, YELLOW_AA, 0.55))
                else:
                    img.putpixel((x, y), base)
            else:
                img.putpixel((x, y), base)


def draw_seam_dashed_white(img: Image.Image, asphalt: Image.Image, side: str) -> None:
    """Draw a dashed white lane divider hugging the far-left or far-right edge."""
    for y in range(64):
        phase = y % 16
        in_dash = 3 <= phase <= 12
        edge_soft = phase in (2, 13)
        cols = (0, 1, 2) if side == "left" else (63, 62, 61)
        for c in cols:
            img.putpixel((c, y), asphalt.getpixel((c, y)))
        if not (in_dash or edge_soft):
            continue
        col = WHITE_DASH if in_dash else WHITE_DASH_AA
        img.putpixel((cols[0], y), col)
        img.putpixel((cols[1], y), blend_rgb(asphalt.getpixel((cols[1], y)), col, 0.75))


def normalize_twoway_tile(src: Image.Image, asphalt: Image.Image) -> Image.Image:
    """Preserve untouched interior x=10..54 while tightening centerline and stripping outer curb."""
    out = src.copy()
    paint_left_yellow_centerline(out, asphalt)
    paint_right_shoulder(out, asphalt)
    return out


def extract_arrow_overlay(
    lane_arrow: Image.Image, lane: Image.Image
) -> list[tuple[int, int, tuple[int, int, int], float]]:
    """Extract upward arrow pixels from untouched interior x=18..45, y=18..47."""
    pxs: list[tuple[int, int, tuple[int, int, int], float]] = []
    for y in range(18, 48):
        for x in range(18, 46):
            pa = lane_arrow.getpixel((x, y))
            pb = lane.getpixel((x, y))
            la = (pa[0] + pa[1] + pa[2]) / 3.0
            lb = (pb[0] + pb[1] + pb[2]) / 3.0
            diff = la - lb
            if diff > 18:
                alpha = min(1.0, diff / 130.0)
                pxs.append((x, y, pa, alpha))
    return pxs


def apply_arrow(
    base: Image.Image, arrow_pxs: list[tuple[int, int, tuple[int, int, int], float]]
) -> Image.Image:
    out = base.copy()
    for x, y, col, alpha in arrow_pxs:
        if alpha > 0.85:
            out.putpixel((x, y), col)
        else:
            out.putpixel((x, y), blend_rgb(out.getpixel((x, y)), col, alpha))
    return out


def make_oneway_r(asphalt: Image.Image) -> Image.Image:
    out = asphalt.copy()
    draw_seam_dashed_white(out, asphalt, "left")
    paint_right_shoulder(out, asphalt)
    return out


def make_oneway_l(oneway_r: Image.Image) -> Image.Image:
    return oneway_r.transpose(Image.FLIP_LEFT_RIGHT)


def make_median_lane(asphalt: Image.Image) -> Image.Image:
    out = asphalt.copy()
    paint_double_yellow(out, asphalt)
    draw_seam_dashed_white(out, asphalt, "right")
    return out


def make_crosswalk_stop_twoway(cw_stop: Image.Image, asphalt: Image.Image) -> Image.Image:
    out = cw_stop.copy()
    paint_left_yellow_centerline(out, asphalt, [(22, 64)])
    paint_right_shoulder(out, asphalt, 17, 64)
    # Clean zebra bar edges at x=8..9 and x=55..56
    for y in range(17, 21):
        bar_col = cw_stop.getpixel((20, y))
        for x in (8, 9, 55, 56, 57):
            out.putpixel((x, y), bar_col)
    return out


def make_crosswalk_exit_twoway(cw_stop: Image.Image, asphalt: Image.Image) -> Image.Image:
    out = asphalt.copy()
    flipped = cw_stop.transpose(Image.FLIP_TOP_BOTTOM)
    for y in range(49, 64):
        for x in range(8, 56):
            out.putpixel((x, y), flipped.getpixel((x, y)))
    paint_left_yellow_centerline(out, asphalt, [(0, 49)])
    paint_right_shoulder(out, asphalt, 0, 49)
    return out


def make_crosswalk_mid_twoway(cw_stop: Image.Image, asphalt: Image.Image) -> Image.Image:
    """1-tile mid-block crosswalk: centered zebra bars (y=24..39), no stop bar."""
    out = asphalt.copy()
    for dy in range(16):
        sy = dy if dy < 15 else 14
        y = 24 + dy
        for x in range(8, 56):
            out.putpixel((x, y), cw_stop.getpixel((x, sy)))
    paint_left_yellow_centerline(out, asphalt, [(0, 22), (42, 64)])
    paint_right_shoulder(out, asphalt, 0, 64)
    return out


def make_crosswalk_variant(
    base_lane: Image.Image,
    cw_stop: Image.Image,
    asphalt: Image.Image,
    mode: str,
    profile: str,
) -> Image.Image:
    out = base_lane.copy()
    if mode == "stop":
        for y in range(0, 22):
            for x in range(8, 56):
                out.putpixel((x, y), cw_stop.getpixel((x, y)))
        if profile == "ow_r":
            for y in range(0, 17):
                for x in range(0, 8):
                    out.putpixel((x, y), asphalt.getpixel((x, y)))
            paint_right_shoulder(out, asphalt, 17, 64)
            for y in range(17, 21):
                bar_col = cw_stop.getpixel((20, y))
                for x in range(2, 8):
                    out.putpixel((x, y), bar_col)
                for x in range(55, 58):
                    out.putpixel((x, y), bar_col)
        elif profile == "ow_l":
            for y in range(0, 17):
                for x in range(56, 64):
                    out.putpixel((x, y), asphalt.getpixel((x, y)))
            paint_left_shoulder(out, asphalt, 17, 64)
            for y in range(17, 21):
                bar_col = cw_stop.getpixel((20, y))
                for x in range(6, 9):
                    out.putpixel((x, y), bar_col)
                for x in range(55, 62):
                    out.putpixel((x, y), bar_col)
        elif profile == "med":
            paint_double_yellow(out, asphalt, [(22, 64)])
            for y in range(0, 21):
                for x in range(56, 64):
                    out.putpixel((x, y), asphalt.getpixel((x, y)))
            for y in range(17, 21):
                bar_col = cw_stop.getpixel((20, y))
                for x in range(8, 10):
                    out.putpixel((x, y), bar_col)
                for x in range(55, 62):
                    out.putpixel((x, y), bar_col)
    else:
        flipped = cw_stop.transpose(Image.FLIP_TOP_BOTTOM)
        for y in range(49, 64):
            for x in range(8, 56):
                out.putpixel((x, y), flipped.getpixel((x, y)))
        if profile == "ow_r":
            for y in range(49, 64):
                for x in range(0, 8):
                    out.putpixel((x, y), asphalt.getpixel((x, y)))
            paint_right_shoulder(out, asphalt, 0, 49)
        elif profile == "ow_l":
            for y in range(49, 64):
                for x in range(56, 64):
                    out.putpixel((x, y), asphalt.getpixel((x, y)))
            paint_left_shoulder(out, asphalt, 0, 49)
        elif profile == "med":
            paint_double_yellow(out, asphalt, [(0, 49)])
            for y in range(49, 64):
                for x in range(56, 64):
                    out.putpixel((x, y), asphalt.getpixel((x, y)))
    return out


def make_kerb_gutter_matched(kerb: Image.Image, asphalt: Image.Image) -> Image.Image:
    """Keep untouched y=0..47 of lid_kerb_gutter.png, and match y=48..63 to road asphalt."""
    out = kerb.copy()
    for y in range(48, 64):
        for x in range(64):
            road_px = asphalt.getpixel((x, y))
            if y == 48:
                col = blend_rgb(kerb.getpixel((x, 47)), road_px, 0.55)
            elif y == 49:
                col = blend_rgb(kerb.getpixel((x, 47)), road_px, 0.82)
            else:
                col = road_px
            out.putpixel((x, y), col)
    return out


def make_kerb_corner(kerb: Image.Image, asphalt: Image.Image) -> Image.Image:
    """Rounded outer 90-degree corner curb with road on South and East."""
    out = Image.new("RGB", (64, 64))
    profile: list[tuple[int, int, int]] = []
    sample_xs = list(range(16, 29))
    for r in range(48):
        pxs = [kerb.getpixel((sx, r)) for sx in sample_xs]
        profile.append(tuple(sum(p[c] for p in pxs) // len(pxs) for c in range(3)))

    for y in range(64):
        for x in range(64):
            r = math.hypot(x, y)
            if r <= 30.0:
                out.putpixel((x, y), kerb.getpixel((x, min(y, 30))))
                continue
            if r >= 48.0:
                out.putpixel((x, y), asphalt.getpixel((x, y)))
                continue
            ri = int(math.floor(r))
            rf = r - ri
            if ri >= 47:
                col = blend_rgb(profile[47], asphalt.getpixel((x, y)), rf)
            else:
                col = blend_rgb(profile[ri], profile[ri + 1], rf)
            grain = (((x * 374761393 + y * 668265263) >> 16) & 7) - 3
            col = (
                max(0, min(255, col[0] + grain)),
                max(0, min(255, col[1] + grain)),
                max(0, min(255, col[2] + grain)),
            )
            out.putpixel((x, y), col)
    return out


def extract_prop_patch(
    src: Image.Image,
    ref: Image.Image,
    bbox: tuple[int, int, int, int],
    threshold: int = 24,
) -> Image.Image:
    x0, y0, x1, y1 = bbox
    w, h = x1 - x0 + 1, y1 - y0 + 1
    patch = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            p = src.getpixel((x, y))
            r = ref.getpixel((x, y))
            diff = max(abs(p[0] - r[0]), abs(p[1] - r[1]), abs(p[2] - r[2]))
            in_seam = (29 <= x <= 34) or (29 <= y <= 34)
            is_warm_or_dark = (p[0] - p[2] > 28) or (sum(p) // 3 < 105) or (sum(p) // 3 > 195)
            if diff > threshold and (not in_seam or is_warm_or_dark or diff > 55):
                alpha = 255 if diff > 42 else int(255 * (diff - threshold) / (42 - threshold))
                patch.putpixel((x - x0, y - y0), (p[0], p[1], p[2], max(0, min(255, alpha))))
    return patch


def make_kerb_hydrant(kerb: Image.Image, hydrant: Image.Image, sidewalk: Image.Image) -> Image.Image:
    out = kerb.copy().convert("RGBA")
    patch = extract_prop_patch(hydrant, sidewalk, (21, 21, 48, 47), threshold=22)
    scaled = patch.resize((23, 22), Image.Resampling.LANCZOS)
    out.alpha_composite(scaled, (20, 4))
    return out.convert("RGB")


def make_kerb_storm_grate(
    kerb: Image.Image, grate: Image.Image, sidewalk: Image.Image
) -> Image.Image:
    out = kerb.copy().convert("RGBA")
    patch = extract_prop_patch(grate, sidewalk, (15, 22, 48, 40), threshold=28)
    scaled = patch.resize((32, 13), Image.Resampling.LANCZOS)
    out.alpha_composite(scaled, (16, 35))
    return out.convert("RGB")


def make_kerb_bench(kerb: Image.Image, bench: Image.Image, sidewalk: Image.Image) -> Image.Image:
    out = kerb.copy().convert("RGBA")
    patch = extract_prop_patch(bench, sidewalk, (2, 7, 62, 30), threshold=22)
    out.alpha_composite(patch, (2, 5))
    return out.convert("RGB")


def make_shadow_nw(shadow_n: Image.Image) -> Image.Image:
    shadow_w = shadow_n.rotate(-270)
    out = Image.new("RGB", (64, 64))
    for y in range(64):
        for x in range(64):
            pn = shadow_n.getpixel((x, y))
            pw = shadow_w.getpixel((x, y))
            out.putpixel((x, y), (min(pn[0], pw[0]), min(pn[1], pw[1]), min(pn[2], pw[2])))
    return out


def register_lids(new_files: list[str]) -> int:
    manifest = json.loads(MANIFEST_PATH.read_text())
    entries = manifest["lid"]
    existing = {e["file"] for e in entries}
    next_idx = max((e["index"] for e in entries), default=-1) + 1
    added = 0
    for fname in new_files:
        if fname not in existing:
            entries.append({"index": next_idx, "file": fname, "has_alpha": False})
            next_idx += 1
            added += 1
    assert len(entries) <= 255, f"Lid count {len(entries)} exceeds 255!"
    MANIFEST_PATH.write_text(json.dumps(manifest, indent=2) + "\n")
    return added


def main() -> int:
    lane = load_rgb("lid_road_lane.png")
    lane_patched = load_rgb("lid_road_lane_patched.png")
    lane_manhole = load_rgb("lid_road_lane_manhole.png")
    lane_arrow = load_rgb("lid_road_lane_arrow.png")
    road_plate = load_rgb("lid_road_plate.png")
    cw_stop = load_rgb("lid_road_crosswalk_stop.png")
    kerb_raw = load_rgb("lid_kerb_gutter.png")
    sidewalk = load_rgb("lid_sidewalk.png")
    hydrant = load_rgb("lid_hydrant.png")
    grate = load_rgb("lid_storm_grate.png")
    bench = load_rgb("lid_pavement_bench.png")
    shadow_n = load_rgb("lid_pavement_shadow_n.png")

    asphalt = make_clean_asphalt_body(lane)
    arrow_pxs = extract_arrow_overlay(lane_arrow, lane)

    # 1. Standardize all two-way road tiles (tight yellow centerline, clean white shoulder, no outer curb)
    for fname, src in [
        ("lid_road_lane.png", lane),
        ("lid_road_lane_patched.png", lane_patched),
        ("lid_road_lane_manhole.png", lane_manhole),
        ("lid_road_lane_arrow.png", lane_arrow),
        ("lid_road_plate.png", road_plate),
    ]:
        save_tile(normalize_twoway_tile(src, asphalt), fname)

    cw_stop_clean = make_crosswalk_stop_twoway(cw_stop, asphalt)
    cw_exit_clean = make_crosswalk_exit_twoway(cw_stop, asphalt)
    save_tile(cw_stop_clean, "lid_road_crosswalk_stop.png")
    save_tile(cw_exit_clean, "lid_road_crosswalk_exit.png")

    # 2. Rebuild one-way & median road tiles (zero double curbs)
    ow_r = make_oneway_r(asphalt)
    ow_l = make_oneway_l(ow_r)
    med = make_median_lane(asphalt)
    save_tile(ow_r, "lid_road_oneway_r.png")
    save_tile(ow_l, "lid_road_oneway_l.png")
    save_tile(med, "lid_road_median_lane.png")

    # 3. Match kerb_gutter asphalt strip (y=48..63) to road asphalt
    kerb = make_kerb_gutter_matched(kerb_raw, asphalt)
    save_tile(kerb, "lid_kerb_gutter.png")

    # 4. New / derived road, kerb & shadow tiles (all derived from cw_stop_clean so 100% idempotent)
    new_tiles: list[tuple[str, Image.Image]] = [
        ("lid_road_crosswalk_mid.png", make_crosswalk_mid_twoway(cw_stop_clean, asphalt)),
        ("lid_road_oneway_r_arrow.png", apply_arrow(ow_r, arrow_pxs)),
        ("lid_road_oneway_l_arrow.png", apply_arrow(ow_l, arrow_pxs)),
        ("lid_road_median_lane_arrow.png", apply_arrow(med, arrow_pxs)),
        ("lid_road_crosswalk_stop_r.png", make_crosswalk_variant(ow_r, cw_stop_clean, asphalt, "stop", "ow_r")),
        ("lid_road_crosswalk_exit_r.png", make_crosswalk_variant(ow_r, cw_stop_clean, asphalt, "exit", "ow_r")),
        ("lid_road_crosswalk_stop_l.png", make_crosswalk_variant(ow_l, cw_stop_clean, asphalt, "stop", "ow_l")),
        ("lid_road_crosswalk_exit_l.png", make_crosswalk_variant(ow_l, cw_stop_clean, asphalt, "exit", "ow_l")),
        ("lid_road_crosswalk_stop_med.png", make_crosswalk_variant(med, cw_stop_clean, asphalt, "stop", "med")),
        ("lid_road_crosswalk_exit_med.png", make_crosswalk_variant(med, cw_stop_clean, asphalt, "exit", "med")),
        ("lid_kerb_corner.png", make_kerb_corner(kerb, asphalt)),
        ("lid_kerb_hydrant.png", make_kerb_hydrant(kerb, hydrant, sidewalk)),
        ("lid_kerb_storm_grate.png", make_kerb_storm_grate(kerb, grate, sidewalk)),
        ("lid_kerb_bench.png", make_kerb_bench(kerb, bench, sidewalk)),
        ("lid_pavement_shadow_nw.png", make_shadow_nw(shadow_n)),
    ]

    for fname, img in new_tiles:
        save_tile(img, fname)

    added = register_lids([fname for fname, _ in new_tiles])
    print(f"Updated 11 road/kerb tiles in-place, wrote {len(new_tiles)} derived tiles ({added} newly registered).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
