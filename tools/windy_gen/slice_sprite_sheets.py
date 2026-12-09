"""Slice Nano Banana sprite sheets and generate Windy City cars, peds, and props.

Reads prompt specs from tools/windy_gen/sprite_prompts.json, locates the
generated Nano Banana sheets in the artifact directory (or --sheets-dir),
chroma-keys the #FF00FF magenta background cleanly, remaps quantized paint /
ped clothing bands to match campaigns/windy_city/src/sprites/*/manifest.json,
derives car dent/door/lightbar deltas and tumble/FX sequences, and writes
all PNGs directly into campaigns/windy_city/src/sprites/.

    python3 tools/windy_gen/slice_sprite_sheets.py
"""

from __future__ import annotations

import argparse
import colorsys
import json
import math
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parents[2]
PROMPTS_PATH = ROOT / "tools" / "windy_gen" / "sprite_prompts.json"
SPRITES_DIR = ROOT / "campaigns" / "windy_city" / "src" / "sprites"
CARS_DIR = SPRITES_DIR / "cars"
PEDS_DIR = SPRITES_DIR / "peds"
OBJ_DIR = SPRITES_DIR / "objects"

ARTIFACT_DIR = Path("/Users/alexhayton/.gemini/antigravity/brain/6ea70388-a589-43f0-a67d-d3e34a09097d")
DEFAULT_SHEETS_DIR = ARTIFACT_DIR / "scratch" / "sprite_sheets"
PREVIEW_DIR = ARTIFACT_DIR / "scratch"


def find_sheet_file(sheet_id: str, sheets_dir: Path) -> Path | None:
    search_dirs = [sheets_dir]
    if sheets_dir != ARTIFACT_DIR:
        search_dirs.append(ARTIFACT_DIR)
    for d in search_dirs:
        if not d.is_dir():
            continue
        for ext in (".png", ".jpg", ".jpeg"):
            exact = d / f"{sheet_id}{ext}"
            if exact.is_file():
                return exact
        matches = []
        for pat in (f"{sheet_id}*.png", f"{sheet_id}*.jpg", f"{sheet_id}*.jpeg"):
            matches.extend(d.glob(pat))
        if matches:
            matches.sort(key=lambda p: p.stat().st_mtime, reverse=True)
            return matches[0]
    return None


def chroma_key_magenta(im: Image.Image) -> Image.Image:
    """Remove #FF00FF background & JPEG magenta fringe without touching crimson reds."""
    im = im.convert("RGBA")
    px = im.load()
    w, h = im.size
    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            # Key out magenta/purple where both R and B strongly exceed G (pure red has low B!)
            if (b > 110 and r > 110 and g < 130 and min(r, b) - g > 30) or (
                min(r, b) - g > 48 and g < 150
            ):
                px[x, y] = (0, 0, 0, 0)
            elif b > g + 22 and r > g + 22 and min(r, b) > g + 18:
                # Neutralize residual purple/magenta edge spill
                cap = g + 12
                px[x, y] = (min(r, cap), g, min(b, cap), a)

    # Second pass: prune isolated 1px dark-magenta anti-alias fringe bordering transparency
    orig = im.copy()
    opx = orig.load()
    for y in range(h):
        for x in range(w):
            r, g, b, a = opx[x, y]
            if a == 0:
                continue
            if b > g + 18 and r > g + 18 and (r + b) > 2 * g + 48 and max(r, b) < 185:
                # Check if touching transparent pixel
                touch_trans = False
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = x + dx, y + dy
                    if 0 <= nx < w and 0 <= ny < h and opx[nx, ny][3] == 0:
                        touch_trans = True
                        break
                if touch_trans:
                    px[x, y] = (0, 0, 0, 0)
    return im


def largest_component_crop(im: Image.Image, min_component_px: int = 25) -> Image.Image:
    """Drop stray floating speckles and crop tightly to the main sprite bbox."""
    im = im.convert("RGBA")
    w, h = im.size
    px = im.load()
    visited = bytearray(w * h)
    comps: list[tuple[int, int, int, int, int, list[int]]] = []

    for sy in range(h):
        for sx in range(w):
            idx = sy * w + sx
            if visited[idx] or px[sx, sy][3] < 128:
                continue
            stack = [idx]
            visited[idx] = 1
            pts = []
            x0 = x1 = sx
            y0 = y1 = sy
            while stack:
                cur = stack.pop()
                cx = cur % w
                cy = cur // w
                pts.append(cur)
                if cx < x0:
                    x0 = cx
                if cx > x1:
                    x1 = cx
                if cy < y0:
                    y0 = cy
                if cy > y1:
                    y1 = cy
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    nx, ny = cx + dx, cy + dy
                    if 0 <= nx < w and 0 <= ny < h:
                        nidx = ny * w + nx
                        if not visited[nidx] and px[nx, ny][3] >= 128:
                            visited[nidx] = 1
                            stack.append(nidx)
            comps.append((len(pts), x0, y0, x1, y1, pts))

    if not comps:
        return im
    comps.sort(reverse=True, key=lambda c: c[0])
    biggest = comps[0][0]
    keep_thresh = max(min_component_px, int(biggest * 0.015))
    kx0, ky0, kx1, ky1 = w, h, 0, 0
    kept_any = False
    for area, x0, y0, x1, y1, pts in comps:
        if area < keep_thresh and area < biggest:
            for idx in pts:
                px[idx % w, idx // w] = (0, 0, 0, 0)
        else:
            kept_any = True
            kx0 = min(kx0, x0)
            ky0 = min(ky0, y0)
            kx1 = max(kx1, x1)
            ky1 = max(ky1, y1)
    if not kept_any:
        _, kx0, ky0, kx1, ky1, _ = comps[0]
    return im.crop((kx0, ky0, kx1 + 1, ky1 + 1))


def resize_contain(
    crop: Image.Image,
    target_w: int,
    target_h: int,
    pad: int = 0,
    scale_override: float | None = None,
) -> Image.Image:
    """Resize cropped RGBA sprite cleanly into (target_w, target_h) with binary alpha."""
    cw, ch = crop.size
    if cw == 0 or ch == 0:
        return Image.new("RGBA", (target_w, target_h), (0, 0, 0, 0))
    if scale_override is None:
        avail_w = max(1, target_w - pad * 2)
        avail_h = max(1, target_h - pad * 2)
        scale = min(avail_w / cw, avail_h / ch)
    else:
        scale = scale_override
    nw = max(1, min(target_w, round(cw * scale)))
    nh = max(1, min(target_h, round(ch * scale)))

    # Premultiply RGB by alpha so dark outlines don't bleed black into semi-transparent edges
    rgba = crop.convert("RGBA")
    r, g, b, a = rgba.split()
    scaled_a = a.resize((nw, nh), Image.Resampling.LANCZOS)
    scaled_rgb = Image.merge("RGB", (r, g, b)).resize((nw, nh), Image.Resampling.LANCZOS)

    out = Image.new("RGBA", (target_w, target_h), (0, 0, 0, 0))
    ox = (target_w - nw) // 2
    oy = (target_h - nh) // 2

    spx = scaled_rgb.load()
    apx = scaled_a.load()
    opx = out.load()
    for y in range(nh):
        for x in range(nw):
            alpha = apx[x, y]
            if alpha >= 115:
                rr, gg, bb = spx[x, y]
                opx[ox + x, oy + y] = (rr, gg, bb, 255)
    return out


def quantize_rgb_list(img: Image.Image, mask_keep_exact: list[list[bool]], max_other_colors: int) -> Image.Image:
    """Quantize non-reserved pixels to <= max_other_colors so CLUT never collides with reserved bands."""
    w, h = img.size
    px = img.load()
    other_img_pixels: list[tuple[int, int, int]] = []
    coords: list[tuple[int, int]] = []
    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            if a >= 128 and not mask_keep_exact[y][x]:
                other_img_pixels.append((r, g, b))
                coords.append((x, y))
    if len(set(other_img_pixels)) <= max_other_colors or not coords:
        return img

    strip = Image.new("RGB", (len(coords), 1))
    strip.putdata(other_img_pixels)
    qstrip = strip.quantize(colors=max_other_colors, method=Image.Quantize.MEDIANCUT).convert("RGB")
    qdata = list(qstrip.getdata())
    for (x, y), (qr, qg, qb) in zip(coords, qdata):
        px[x, y] = (qr, qg, qb, 255)
    return img


# ---------------------------------------------------------------------------
# Cars & El Train
# ---------------------------------------------------------------------------

def extract_fleet_cells(fleet_path: Path) -> dict[str, Image.Image]:
    """Handle sheet_cars_fleet (which has an extra 4th column full-height el_engine)."""
    im = chroma_key_magenta(Image.open(fleet_path))
    w, h = im.size
    px = im.load()

    # Check if column 4 exists by sampling x > 0.76 * w in bottom/top halves
    # Sheet is 4 columns visually (~0.0..0.25, 0.25..0.50, 0.50..0.75, 0.75..1.00)
    def crop_band(x0f: float, x1f: float, y0f: float, y1f: float) -> Image.Image:
        sub = im.crop((round(w * x0f), round(h * y0f), round(w * x1f), round(h * y1f)))
        return largest_component_crop(sub)

    # Check if 3 cols or 4 cols by looking at x around 0.75*w vs 0.66*w
    # Let's check vertical projection of opaque pixels to split columns automatically!
    col_has_px = []
    for x in range(w):
        cnt = sum(1 for y in range(h) if px[x, y][3] >= 128)
        col_has_px.append(cnt > 4)

    spans: list[tuple[int, int]] = []
    in_span = False
    start = 0
    for x, has in enumerate(col_has_px):
        if has and not in_span:
            in_span = True
            start = x
        elif not has and in_span:
            if x - start > w * 0.04:
                spans.append((start, x))
            in_span = False
    if in_span and w - start > w * 0.04:
        spans.append((start, w))

    print(f"  fleet column spans ({len(spans)}): {spans}")

    def split_col_rows(x0: int, x1: int) -> list[Image.Image]:
        row_has = [any(px[x, y][3] >= 128 for x in range(x0, x1)) for y in range(h)]
        yspans: list[tuple[int, int]] = []
        in_y = False
        ys = 0
        for y, has in enumerate(row_has):
            if has and not in_y:
                in_y = True
                ys = y
            elif not has and in_y:
                if y - ys > h * 0.05:
                    yspans.append((ys, y))
                in_y = False
        if in_y and h - ys > h * 0.05:
            yspans.append((ys, h))
        return [largest_component_crop(im.crop((x0, a, x1, b))) for a, b in yspans]

    if len(spans) == 4:
        c0 = split_col_rows(*spans[0])
        c1 = split_col_rows(*spans[1])
        c2 = split_col_rows(*spans[2])
        c3 = split_col_rows(*spans[3])
        return {
            "cpd.png": c0[0],
            "ambulance.png": c0[1],
            "taxi.png": c1[0],
            "fireengine.png": c1[1],
            "bus.png": c2[0],
            "el_engine.png": c3[0] if len(c3) == 1 else c2[1],
        }
    elif len(spans) == 3:
        c0 = split_col_rows(*spans[0])
        c1 = split_col_rows(*spans[1])
        c2 = split_col_rows(*spans[2])
        return {
            "cpd.png": c0[0],
            "ambulance.png": c0[1],
            "taxi.png": c1[0],
            "fireengine.png": c1[1],
            "bus.png": c2[0],
            "el_engine.png": c2[1],
        }
    raise RuntimeError(f"Unexpected column spans in {fleet_path}: {spans}")


def snap_car_paint_ramp(img: Image.Image, paint_ramp: list[tuple[int, int, int]]) -> Image.Image:
    """Snap crimson-red body pixels on remappable vehicles to paint_ramp_rgba."""
    w, h = img.size
    px = img.load()
    ramp_lums = [0.299 * r + 0.587 * g + 0.114 * b for r, g, b in paint_ramp]
    keep_exact = [[False] * w for _ in range(h)]

    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            if a < 128:
                continue
            # Leave taillights on very rear bumper edge (top 3px) alone if small/bright red-orange
            is_rear_edge = y <= 2 and g > 30
            # Paint detection: distinctly red-crimson hue (R dominates G and B)
            if not is_rear_edge and r >= 48 and r > g + 22 and r > b + 18 and g < 145:
                lum = 0.299 * r + 0.587 * g + 0.114 * b
                # Map intensity cleanly across the 8-step paint ramp (min lum ~27, max ~132)
                best_i = min(range(len(paint_ramp)), key=lambda i: abs(ramp_lums[i] - lum))
                rr, gg, bb = paint_ramp[best_i]
                px[x, y] = (rr, gg, bb, 255)
                keep_exact[y][x] = True

    return quantize_rgb_list(img, keep_exact, max_other_colors=180)


def build_car_deltas(
    base: Image.Image,
    name: str,
    paint_ramp: list[tuple[int, int, int]],
    remappable: bool,
) -> list[tuple[str, Image.Image]]:
    """Derive 11 (or 13) GTA1 car damage/door/windscreen/lightbar deltas matching base sprite."""
    w, h = base.size
    bpx = base.load()
    out: list[tuple[str, Image.Image]] = []

    def blank() -> Image.Image:
        return Image.new("RGBA", (w, h), (0, 0, 0, 0))

    # Sample body paint color for door & dent highlights
    if remappable:
        door_fill = paint_ramp[4] + (255,)
        door_hi = paint_ramp[6] + (255,)
        door_sh = paint_ramp[1] + (255,)
    else:
        cols = []
        for y in range(int(h * 0.2), int(h * 0.8)):
            for x in range(3, w - 3):
                r, g, b, a = bpx[x, y]
                if a >= 128 and (r + g + b) > 90:
                    cols.append((r, g, b))
        if cols:
            cols.sort(key=lambda c: c[0] + c[1] + c[2])
            door_sh = cols[len(cols) // 4] + (255,)
            door_fill = cols[len(cols) // 2] + (255,)
            door_hi = cols[(len(cols) * 3) // 4] + (255,)
        else:
            door_fill = (160, 168, 176, 255)
            door_hi = (220, 224, 232, 255)
            door_sh = (80, 84, 92, 255)

    # 6 dent overlays (0..5: fr, bl, ml, fl, br, mr)
    dent_boxes = [
        ("delta_0_fr", 1, w // 2, int(h * 0.72), h - 1),
        ("delta_1_bl", w // 2, w - 1, 0, int(h * 0.28)),
        ("delta_2_ml", w // 2, w - 1, int(h * 0.28), int(h * 0.72)),
        ("delta_3_fl", w // 2, w - 1, int(h * 0.72), h - 1),
        ("delta_4_br", 1, w // 2, 0, int(h * 0.28)),
        ("delta_5_mr", 1, w // 2, int(h * 0.28), int(h * 0.72)),
    ]
    for dname, x0, x1, y0, y1 in dent_boxes:
        d = blank()
        dpx = d.load()
        cx = (x0 + x1) / 2.0
        cy = (y0 + y1) / 2.0
        for y in range(max(1, y0), min(h - 1, y1)):
            for x in range(max(1, x0), min(w - 1, x1)):
                if bpx[x, y][3] < 128:
                    continue
                # Push outer edge inward & draw dark crumpled seam
                on_edge = any(
                    0 <= x + dx < w and 0 <= y + dy < h and bpx[x + dx, y + dy][3] < 128
                    for dx, dy in ((-2, 0), (2, 0), (0, -2), (0, 2))
                )
                dist = math.hypot(x - cx, y - cy)
                if on_edge and dist < max(w, h) * 0.32:
                    dpx[x, y] = (14, 16, 20, 255)
                elif ((x * 3 + y * 5) % 11 == 0) and dist < max(w, h) * 0.26:
                    dpx[x, y] = (26, 28, 34, 255)
                elif ((x * 5 + y * 2) % 17 == 0) and dist < max(w, h) * 0.22:
                    dpx[x, y] = door_sh
        out.append((dname, d))

    # 4 driver-door open frames (deltas 6..9) on +x right edge
    # Detect car edge x on right side near middle of cab
    hinge_y = int(h * 0.54) if name not in ("boxtruck", "bus", "fireengine") else int(h * 0.72)
    hinge_x = w - 4
    for x in range(w - 1, w // 2, -1):
        if bpx[x, hinge_y][3] >= 128:
            hinge_x = x
            break
    door_len = 11
    for step, deg in enumerate((18, 36, 54, 72), start=1):
        d = blank()
        draw = ImageDraw.Draw(d)
        ang = math.radians(deg)
        # Wing swings outward (+x) and slightly backward (-y) when south-facing
        tip_x = min(w - 1, int(round(hinge_x + math.sin(ang) * 5.0)))
        tip_y = max(2, int(round(hinge_y - math.cos(ang) * door_len)))
        draw.line([(hinge_x - 1, hinge_y), (tip_x, tip_y)], fill=(14, 16, 20, 255), width=3)
        draw.line([(hinge_x - 1, hinge_y), (tip_x, tip_y)], fill=door_fill, width=2)
        draw.line([(hinge_x - 1, hinge_y), (tip_x, tip_y)], fill=door_hi, width=1)
        out.append((f"delta_{5 + step}_door{step}", d))

    # Delta 10: smashed front windscreen centered over the base car's dark windshield rows
    ws = blank()
    # Find front windshield rows in lower half
    best_wy = int(h * 0.60)
    best_score = -1
    for y in range(int(h * 0.45), int(h * 0.85)):
        dark_glass = sum(
            1
            for x in range(6, w - 6)
            if bpx[x, y][3] >= 128 and 18 <= bpx[x, y][0] <= 75 and 22 <= bpx[x, y][1] <= 85 and 28 <= bpx[x, y][2] <= 105
        )
        if dark_glass > best_score:
            best_score = dark_glass
            best_wy = y
    wy0 = max(4, best_wy - 2)
    wy1 = min(h - 6, best_wy + 4)
    wdraw = ImageDraw.Draw(ws)
    wdraw.rectangle([7, wy0, w - 8, wy1], fill=(38, 52, 68, 255))
    wdraw.line([(7, wy0), (w - 8, wy1)], fill=(224, 240, 252, 255), width=1)
    wdraw.line([(w - 8, wy0), (7, wy1)], fill=(224, 240, 252, 255), width=1)
    wdraw.line([(w // 2, wy0), (w // 2 + 2, wy1)], fill=(250, 254, 255, 255), width=1)
    out.append(("delta_10_windscreen", ws))

    # Emergency lightbar deltas (11, 12) for cpd, ambulance, fireengine
    if name in ("cpd", "ambulance", "fireengine"):
        ly = {"cpd": int(h * 0.42), "ambulance": int(h * 0.64), "fireengine": int(h * 0.72)}[name]
        for phase in (1, 2):
            lb = blank()
            ldraw = ImageDraw.Draw(lb)
            red = (255, 42, 42, 255) if phase == 1 else (112, 20, 24, 255)
            if name == "cpd":
                sec = (48, 148, 255, 255) if phase == 2 else (24, 54, 118, 255)
            else:
                sec = (255, 248, 224, 255) if phase == 2 else (210, 108, 32, 255)
            ldraw.rectangle([6, ly, 12, ly + 3], fill=red)
            ldraw.rectangle([w - 13, ly, w - 7, ly + 3], fill=sec)
            ldraw.rectangle([13, ly + 1, w - 14, ly + 2], fill=(246, 250, 255, 255))
            if name in ("ambulance", "fireengine"):
                # Rear roof warning strobes
                ldraw.rectangle([5, 2, 8, 4], fill=sec if phase == 1 else red)
                ldraw.rectangle([w - 9, 2, w - 6, 4], fill=red if phase == 1 else sec)
            out.append((f"delta_{10 + phase}_lightbar{phase}", lb))

    return out


def process_cars(spec: dict, sheets_dir: Path) -> list[Path]:
    print("[Cars & El Train]")
    cars_manifest = json.loads((CARS_DIR / "manifest.json").read_text())
    paint_ramp = [tuple(c[:3]) for c in cars_manifest["paint_ramp_rgba"]]
    vmeta = {v["name"]: v for v in cars_manifest["vehicles"]}

    civ_path = find_sheet_file("sheet_cars_civilian", sheets_dir)
    fleet_path = find_sheet_file("sheet_cars_fleet", sheets_dir)
    if not civ_path or not fleet_path:
        raise FileNotFoundError(f"Missing car sheet(s): civ={civ_path}, fleet={fleet_path}")

    civ_im = chroma_key_magenta(Image.open(civ_path))
    cw, ch = civ_im.size
    civ_crops: dict[str, Image.Image] = {}
    civ_sheet = next(s for s in spec["sheets"] if s["id"] == "sheet_cars_civilian")
    cols, rows = civ_sheet["cols"], civ_sheet["rows"]
    inset = float(civ_sheet.get("inset", 0.02))
    cell_w, cell_h = cw / cols, ch / rows
    for idx, sp in enumerate(civ_sheet["sprites"]):
        r, c = idx // cols, idx % cols
        box = (
            round(c * cell_w + cell_w * inset),
            round(r * cell_h + cell_h * inset),
            round((c + 1) * cell_w - cell_w * inset),
            round((r + 1) * cell_h - cell_h * inset),
        )
        civ_crops[sp["file"]] = largest_component_crop(civ_im.crop(box))

    fleet_crops = extract_fleet_cells(fleet_path)
    all_crops = {**civ_crops, **fleet_crops}

    written: list[Path] = []
    target_sizes = {
        v["file"]: (v["width"], v["height"]) for v in cars_manifest["vehicles"]
    }
    for t in cars_manifest["train"]:
        if t["file"] in ("el_body.png", "el_engine.png"):
            target_sizes[t["file"]] = (t["width"], t["height"])

    for fname, (tw, th) in target_sizes.items():
        name = Path(fname).stem
        crop = all_crops[fname]
        is_remap = bool(vmeta.get(name, {}).get("remappable", False))
        # El train fills full height; stretch el_body & el_engine to matching 38x104 carbody inside 40x104
        if fname in ("el_body.png", "el_engine.png"):
            rgba = crop.convert("RGBA")
            r, g, b, a = rgba.split()
            sa = a.resize((38, th), Image.Resampling.LANCZOS)
            srgb = Image.merge("RGB", (r, g, b)).resize((38, th), Image.Resampling.LANCZOS)
            out = Image.new("RGBA", (tw, th), (0, 0, 0, 0))
            spx, apx, opx = srgb.load(), sa.load(), out.load()
            for y in range(th):
                for x in range(38):
                    if apx[x, y] >= 115:
                        opx[1 + x, y] = spx[x, y] + (255,)
        else:
            out = resize_contain(crop, tw, th, pad=1)
        if is_remap:
            out = snap_car_paint_ramp(out, paint_ramp)
        else:
            keep = [[False] * tw for _ in range(th)]
            out = quantize_rgb_list(out, keep, max_other_colors=220)
        out_path = CARS_DIR / fname
        out.save(out_path, format="PNG")
        written.append(out_path)
        print(f"  wrote {fname} ({tw}x{th}, remap={is_remap})")

        if name in vmeta:
            deltas = build_car_deltas(out, name, paint_ramp, is_remap)
            expected_deltas = vmeta[name]["deltas"]
            if len(deltas) != len(expected_deltas):
                raise RuntimeError(f"{name}: built {len(deltas)} deltas vs manifest {len(expected_deltas)}")
            for (dtag, dimg), mf_name in zip(deltas, expected_deltas):
                dp = CARS_DIR / mf_name
                dimg.save(dp, format="PNG")
                written.append(dp)
    return written


# ---------------------------------------------------------------------------
# Peds (189 frames in 20x20 RGBA)
# ---------------------------------------------------------------------------

def snap_ped_bands(img: Image.Image, bands: dict[str, list[tuple[int, int, int]]]) -> Image.Image:
    """Classify Nano Banana ped pixels into jacket / trousers / skin / hair remap bands."""
    w, h = img.size
    px = img.load()
    keep_exact = [[False] * w for _ in range(h)]

    jacket_c = bands["jacket"]    # 3 shades hi..lo
    trousers_c = bands["trousers"]  # 2 shades hi..lo
    skin_c = bands["skin"]        # 2 shades hi..lo
    hair_c = bands["hair"]        # 2 shades hi..lo

    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            if a < 128:
                continue
            h_f, s_f, v_f = colorsys.rgb_to_hsv(r / 255.0, g / 255.0, b / 255.0)
            hue = h_f * 360.0

            # Outlines & very dark shoes/gun -> fixed dark colors (never remap!)
            if v_f < 0.24:
                continue

            # Jacket: cyan / turquoise / bright medium blue (hue 170..225, lighter/more saturated)
            if 175.0 <= hue <= 218.0 and s_f >= 0.35 and v_f >= 0.32:
                if v_f >= 0.72:
                    rgb = jacket_c[0]
                elif v_f >= 0.52:
                    rgb = jacket_c[1]
                else:
                    rgb = jacket_c[2]
                px[x, y] = rgb + (255,)
                keep_exact[y][x] = True
            # Trousers: darker navy/indigo blue (hue 210..265)
            elif 212.0 <= hue <= 270.0 and s_f >= 0.22 and v_f >= 0.24:
                rgb = trousers_c[0] if v_f >= 0.40 else trousers_c[1]
                px[x, y] = rgb + (255,)
                keep_exact[y][x] = True
            # Skin: warm light peach/tan (red > blue, hue 10..45, high value)
            elif 8.0 <= hue <= 48.0 and r >= 165 and v_f >= 0.62 and s_f <= 0.62:
                rgb = skin_c[0] if v_f >= 0.78 else skin_c[1]
                px[x, y] = rgb + (255,)
                keep_exact[y][x] = True
            # Hair: warm brown (hue 12..46, lower value)
            elif 12.0 <= hue <= 50.0 and s_f >= 0.28 and 0.24 <= v_f < 0.65:
                rgb = hair_c[0] if v_f >= 0.42 else hair_c[1]
                px[x, y] = rgb + (255,)
                keep_exact[y][x] = True

    return quantize_rgb_list(img, keep_exact, max_other_colors=64)


def process_peds(spec: dict, sheets_dir: Path) -> list[Path]:
    print("[Peds]")
    peds_manifest = json.loads((PEDS_DIR / "manifest.json").read_text())
    bands = {
        k: [tuple(c[:3]) for c in v]
        for k, v in peds_manifest["colour_bands_rgba"].items()
    }

    loco_path = find_sheet_file("sheet_peds_locomotion", sheets_dir)
    act_path = find_sheet_file("sheet_peds_actions", sheets_dir)
    if not loco_path or not act_path:
        raise FileNotFoundError(f"Missing ped sheet(s): loco={loco_path}, act={act_path}")

    poses: dict[str, Image.Image] = {}
    for sid, spath in (("sheet_peds_locomotion", loco_path), ("sheet_peds_actions", act_path)):
        ss = next(s for s in spec["sheets"] if s["id"] == sid)
        im = chroma_key_magenta(Image.open(spath))
        w, h = im.size
        cols, rows = ss["cols"], ss["rows"]
        inset = float(ss.get("inset", 0.02))
        cw, ch = w / cols, h / rows
        for idx, pname in enumerate(ss["poses"]):
            r, c = idx // cols, idx % cols
            box = (
                round(c * cw + cw * inset),
                round(r * ch + ch * inset),
                round((c + 1) * cw - cw * inset),
                round((r + 1) * ch - ch * inset),
            )
            crop = largest_component_crop(im.crop(box), min_component_px=15)
            if pname == "body_facedown":
                # Rotate horizontal lying sprite 90 degrees CCW so head points up, legs down like body_faceup
                crop = crop.transpose(Image.Transpose.ROTATE_90)
            poses[pname] = crop

    # Fix walk_7 (which faced north in generated sheet) using mirrored walk_1 or stand
    poses["walk_7"] = poses["walk_3"]

    # Normalize scale across all standing/walking/action poses using stand/walk_0 reference height
    ref_h = max(poses["stand"].height, poses["walk_0"].height)
    base_scale = 17.5 / max(1, ref_h)

    scaled_poses: dict[str, Image.Image] = {}
    for pname, crop in poses.items():
        if pname in ("body_faceup", "body_facedown", "fall_2"):
            # Lying/wide poses fit nicely within 20x20
            scaled = resize_contain(crop, 20, 20, pad=0)
        else:
            # Clamp uniform scale if a wide arm pose exceeds 20px width
            s = min(base_scale, 19.0 / max(1, crop.width), 19.0 / max(1, crop.height))
            scaled = resize_contain(crop, 20, 20, pad=0, scale_override=s)
        scaled_poses[pname] = snap_ped_bands(scaled, bands)

    # Map all 189 ped frames from the Nano Banana poses
    def pick_pose(idx: int) -> Image.Image:
        if 0 <= idx <= 7:
            return scaled_poses[f"walk_{idx}"]
        if 8 <= idx <= 15:
            return scaled_poses[f"run_{idx - 8}"]
        if 16 <= idx <= 23:
            seq = ["enter_car_2", "enter_car_2", "enter_car_1", "enter_car_1", "walk_3", "walk_3", "stand", "stand"]
            return scaled_poses[seq[idx - 16]]
        if 24 <= idx <= 37:
            seq = [
                "stand", "walk_1", "enter_car_1", "enter_car_1", "enter_car_2",
                "enter_car_2", "enter_car_2", "sit_in_car", "sit_in_car", "sit_in_car",
                "sit_in_car", "sit_in_car", "sit_in_car", "sit_in_car",
            ]
            return scaled_poses[seq[idx - 24]]
        if 38 <= idx <= 41:
            seq = ["fall_1", "fall_1", "fall_2", "body_faceup"]
            return scaled_poses[seq[idx - 38]]
        if idx == 42:
            return scaled_poses["body_faceup"]
        if idx == 43:
            return scaled_poses["body_facedown"]
        if idx == 44:
            return scaled_poses["body_faceup"]
        if 45 <= idx <= 49:
            return scaled_poses["fall_1" if idx < 48 else "enter_car_1"]
        if 50 <= idx <= 55:
            seq = ["punch_windup", "punch_strike", "punch_strike", "punch_follow", "punch_follow", "stand"]
            return scaled_poses[seq[idx - 50]]
        if idx == 80:
            return scaled_poses["enter_car_1"]
        if 81 <= idx <= 88:
            return scaled_poses["bike_sit"]
        if 89 <= idx <= 90:
            return scaled_poses["armed_stand"]
        if 91 <= idx <= 96:
            return scaled_poses["vault"]
        if idx == 97:
            return scaled_poses["sit_in_car"]
        if idx == 98:
            return scaled_poses["stand"]
        if 99 <= idx <= 114:
            cycle = ["armed_walk_l", "armed_stand", "armed_walk_r", "armed_stand"]
            return scaled_poses[cycle[(idx - 99) % 4]]
        if 173 <= idx <= 188:
            cycle = ["punch_windup", "punch_strike", "punch_follow", "run_2"]
            return scaled_poses[cycle[(idx - 173) % 4]]
        # Intermediate action poses (56..79, 115..172)
        return scaled_poses[f"walk_{idx % 8}"]

    written: list[Path] = []
    for idx in range(189):
        fp = PEDS_DIR / f"ped_{idx:03d}.png"
        pick_pose(idx).save(fp, format="PNG")
        written.append(fp)
    print(f"  wrote {len(written)} ped frames (ped_000..ped_188)")
    return written


# ---------------------------------------------------------------------------
# Objects & Effects
# ---------------------------------------------------------------------------

def generate_effect_sprites(trash_knocked: Image.Image, trash_lid: Image.Image, barrel: Image.Image) -> list[Path]:
    """Generate clean decal/particle/tumble sequences for Style OBJ slots."""
    written: list[Path] = []

    def save(fname: str, im: Image.Image) -> None:
        p = OBJ_DIR / fname
        im.save(p, format="PNG")
        written.append(p)

    # 1. Tumble sequences derived directly from Nano Banana props
    # Trashcan tumble frames 1..6 (frame 1 is settled lying on its side per bins.rs:77)
    save("trashcan_tumble_1.png", trash_knocked)
    for k in range(2, 7):
        ang = (k - 1) * 58
        rot = trash_knocked.rotate(ang, resample=Image.Resampling.BICUBIC, expand=False)
        px = rot.load()
        for y in range(16):
            for x in range(16):
                r, g, b, a = px[x, y]
                px[x, y] = (r, g, b, 255 if a >= 115 else 0)
        save(f"trashcan_tumble_{k}.png", rot)

    # Trashcan lid tumble frames 1..6 (frame 3 is settled upside down per bins.rs:78)
    for k in range(1, 7):
        if k == 3:
            # Slightly darker concave underside of lid
            und = trash_lid.copy()
            px = und.load()
            for y in range(16):
                for x in range(16):
                    r, g, b, a = px[x, y]
                    if a >= 128:
                        px[x, y] = (max(0, r - 28), max(0, g - 28), max(0, b - 24), 255)
            save(f"trashcan_lid_tumble_{k}.png", und)
        else:
            tilt = trash_lid.resize((16, max(8, 16 - (k % 3) * 3)), Image.Resampling.NEAREST)
            canvas = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
            canvas.paste(tilt, (0, (16 - tilt.height) // 2))
            rot = canvas.rotate(k * 42, resample=Image.Resampling.NEAREST)
            save(f"trashcan_lid_tumble_{k}.png", rot)

    # Barrel tumble frames 1..6 (frame 2 is settled lying on its side per barrels.rs:51)
    side_barrel = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
    bdraw = ImageDraw.Draw(side_barrel)
    bdraw.rectangle([2, 4, 13, 12], fill=(42, 82, 124, 255), outline=(14, 16, 20, 255))
    bdraw.rectangle([4, 5, 11, 11], fill=(138, 86, 46, 255))
    bdraw.line([(6, 5), (6, 11)], fill=(68, 72, 80, 255))
    bdraw.line([(9, 5), (9, 11)], fill=(68, 72, 80, 255))
    for k in range(1, 7):
        if k == 2:
            save(f"barrel_tumble_{k}.png", side_barrel)
        else:
            rot = side_barrel.rotate((k - 2) * 52, resample=Image.Resampling.NEAREST)
            save(f"barrel_tumble_{k}.png", rot)

    _BAYER4 = (
        (0, 8, 2, 10),
        (12, 4, 14, 6),
        (3, 11, 1, 9),
        (15, 7, 13, 5),
    )

    # 2. Tyre skid marks (OBJ_MARK = 0x0b, 4 frames) & bloody marks (OBJ_BLOODY = 0x0c, 4 frames)
    # Drawn vertical (south-aligned) because scene.rs rotates by sim_angle(m.angle + 128).
    # Solid dark charcoal rubber strips fading smoothly via Bayer4 threshold across frames 0..3.
    skid_colors = [
        (16, 16, 18, 255),
        (24, 24, 26, 255),
        (34, 34, 38, 255),
        (46, 46, 50, 255),
    ]
    blood_colors = [
        (146, 14, 18, 255),
        (124, 16, 20, 255),
        (98, 20, 24, 255),
        (76, 24, 26, 255),
    ]
    skid_thresh = [16, 12, 8, 4]
    for fr in range(4):
        for prefix, col in (("skid_mark", skid_colors[fr]), ("bloody_mark", blood_colors[fr])):
            im = Image.new("RGBA", (12, 12), (0, 0, 0, 0))
            px = im.load()
            for y in range(1, 11):
                for x in range(4, 8):
                    if _BAYER4[y & 3][x & 3] < skid_thresh[fr]:
                        px[x, y] = col
            save(f"{prefix}_{fr}.png", im)

    # 3. Tyre smoke (OBJ_SMOKE = 0x0a, 11 frames 0..10)
    for fr in range(11):
        im = Image.new("RGBA", (24, 24), (0, 0, 0, 0))
        px = im.load()
        r_max = 3.0 + fr * 0.75
        for y in range(24):
            for x in range(24):
                d = math.hypot(x - 11.5, y - 11.5)
                if d <= r_max:
                    cov = (1.0 - (d / r_max) * 0.45) * (1.0 - fr * 0.075)
                    if cov * 16.0 > _BAYER4[y & 3][x & 3]:
                        v = max(110, min(230, 204 - fr * 6 - int(d * 5)))
                        px[x, y] = (v, v, v + 6, 255)
        save(f"tyre_smoke_{fr}.png", im)

    # 4. Explosion smoke cloud (OBJ_CLOUD = 0x33, 12 frames 0..11)
    for fr in range(12):
        im = Image.new("RGBA", (32, 32), (0, 0, 0, 0))
        px = im.load()
        r_max = 5.0 + fr * 0.9
        for y in range(32):
            for x in range(32):
                d = math.hypot(x - 15.5, y - 15.5)
                if d <= r_max:
                    cov = (1.0 - (d / r_max) * 0.45) * (1.0 - fr * 0.07)
                    if cov * 16.0 > _BAYER4[y & 3][x & 3]:
                        v = max(24, min(110, 78 - fr * 2 - int(d * 2)))
                        px[x, y] = (v + 4, v, v - 2, 255)
        save(f"explosion_cloud_{fr}.png", im)

    # 5. Water splash (OBJ_SPLASH = 0x36, 12 frames 0..11)
    for fr in range(12):
        im = Image.new("RGBA", (24, 24), (0, 0, 0, 0))
        px = im.load()
        r_outer = 3.5 + fr * 0.7
        r_inner = max(0.0, fr * 0.5 - 1.0)
        for y in range(24):
            for x in range(24):
                d = math.hypot(x - 11.5, y - 11.5)
                if r_inner <= d <= r_outer and (fr < 5 or ((x + y * 2 + fr) % 3 != 0)):
                    px[x, y] = (218, 242, 255, 255) if d > (r_inner + r_outer) * 0.5 else (130, 196, 236, 255)
        save(f"water_splash_{fr}.png", im)

    # 6. Blood pool (OBJ_POOL = 0x3f, 12 frames 0..11) & blood trail (OBJ_TRAIL = 0x4d)
    for fr in range(12):
        im = Image.new("RGBA", (20, 20), (0, 0, 0, 0))
        px = im.load()
        rad = 2.0 + fr * 0.55
        for y in range(20):
            for x in range(20):
                d = math.hypot(x - 9.5 + math.sin(y * 0.7) * 0.6, y - 9.5 + math.cos(x * 0.7) * 0.6)
                if d <= rad:
                    px[x, y] = (118, 10, 14, 255) if d > rad - 1.2 else (162, 16, 22, 255)
        save(f"blood_pool_{fr}.png", im)

    trail = Image.new("RGBA", (10, 10), (0, 0, 0, 0))
    tdraw = ImageDraw.Draw(trail)
    tdraw.ellipse([2, 1, 7, 4], fill=(142, 14, 18, 255))
    tdraw.ellipse([3, 5, 6, 8], fill=(116, 12, 16, 255))
    save("blood_trail.png", trail)

    # 7. Sparks (OBJ_SPARK = 0x0d)
    spark = Image.new("RGBA", (12, 12), (0, 0, 0, 0))
    sdraw = ImageDraw.Draw(spark)
    sdraw.line([(6, 1), (6, 10)], fill=(255, 224, 96, 255), width=1)
    sdraw.line([(2, 6), (10, 6)], fill=(255, 224, 96, 255), width=1)
    sdraw.point([(6, 6), (5, 5), (7, 7)], fill=(255, 255, 220, 255))
    save("spark.png", spark)

    # 8. Rubble (0x2b..=0x2d) & lumps (0x05, 3 frames)
    rubble_shapes = [
        [(3, 2), (10, 3), (12, 9), (7, 12), (2, 8)],
        [(2, 4), (8, 2), (12, 7), (9, 12), (3, 10)],
        [(4, 2), (11, 4), (10, 11), (4, 11), (2, 6)],
    ]
    for i, poly in enumerate(rubble_shapes):
        rim = Image.new("RGBA", (14, 14), (0, 0, 0, 0))
        rdraw = ImageDraw.Draw(rim)
        rdraw.polygon(poly, fill=(76, 72, 68, 255), outline=(22, 20, 20, 255))
        rdraw.point([(6, 6), (7, 5)], fill=(116, 110, 104, 255))
        save(f"rubble_{i}.png", rim)

    for i in range(3):
        lim = Image.new("RGBA", (10, 10), (0, 0, 0, 0))
        ldraw = ImageDraw.Draw(lim)
        ldraw.ellipse([2 + (i % 2), 2, 7, 7 + (i == 1)], fill=(62, 58, 54, 255), outline=(18, 18, 20, 255))
        save(f"lump_{i}.png", lim)

    # 9. Water jet (0x30, 0x31)
    wjet = Image.new("RGBA", (10, 18), (0, 0, 0, 0))
    wdraw = ImageDraw.Draw(wjet)
    wdraw.rectangle([3, 0, 6, 17], fill=(154, 218, 255, 255))
    wdraw.rectangle([4, 1, 5, 16], fill=(238, 250, 255, 255))
    save("water_jet_0.png", wjet)

    wend = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
    wedraw = ImageDraw.Draw(wend)
    wedraw.ellipse([2, 2, 13, 13], fill=(168, 226, 255, 255))
    wedraw.ellipse([5, 5, 10, 10], fill=(240, 252, 255, 255))
    save("water_jet_1.png", wend)

    return written


def process_objects(spec: dict, sheets_dir: Path) -> list[Path]:
    print("[Objects & FX]")
    obj_path = find_sheet_file("sheet_objects_props", sheets_dir)
    if not obj_path:
        raise FileNotFoundError("Missing sheet_objects_props")
    ss = next(s for s in spec["sheets"] if s["id"] == "sheet_objects_props")
    im = chroma_key_magenta(Image.open(obj_path))
    w, h = im.size
    cols, rows = ss["cols"], ss["rows"]
    inset = float(ss.get("inset", 0.03))
    cw, ch = w / cols, h / rows

    written: list[Path] = []
    sliced: dict[str, Image.Image] = {}
    for idx, sp in enumerate(ss["sprites"]):
        r, c = idx // cols, idx % cols
        box = (
            round(c * cw + cw * inset),
            round(r * ch + ch * inset),
            round((c + 1) * cw - cw * inset),
            round((r + 1) * ch - ch * inset),
        )
        crop = largest_component_crop(im.crop(box), min_component_px=20)
        pad = 0 if sp["width"] >= 48 else 1
        out = resize_contain(crop, sp["width"], sp["height"], pad=pad)
        p = OBJ_DIR / sp["file"]
        out.save(p, format="PNG")
        sliced[sp["file"]] = out
        written.append(p)
        print(f"  wrote {sp['file']} ({sp['width']}x{sp['height']})")

    written.extend(
        generate_effect_sprites(
            sliced["trashcan_knocked.png"],
            sliced["trashcan_lid.png"],
            sliced["barrel.png"],
        )
    )
    print(f"  wrote {len(written)} object/FX sprites total")
    return written


def make_previews() -> None:
    """Create zoomed visual preview contact sheets in scratch/ for inspection."""
    PREVIEW_DIR.mkdir(parents=True, exist_ok=True)
    # 1. Cars preview (2x scale, red base + blue remap check + fleet)
    cars_manifest = json.loads((CARS_DIR / "manifest.json").read_text())
    paint_ramp = [tuple(c[:3]) for c in cars_manifest["paint_ramp_rgba"]]
    blue_ramp = [
        (16, 30, 74), (24, 46, 102), (34, 64, 134), (48, 86, 166),
        (66, 112, 198), (94, 144, 224), (132, 178, 240), (174, 208, 250),
    ]
    ramp_map = dict(zip(paint_ramp, blue_ramp))

    tiles = []
    for v in cars_manifest["vehicles"]:
        im = Image.open(CARS_DIR / v["file"]).convert("RGBA")
        tiles.append((v["name"], im.resize((im.width * 3, im.height * 3), Image.Resampling.NEAREST)))
        if v["remappable"]:
            rem = im.copy()
            px = rem.load()
            for y in range(rem.height):
                for x in range(rem.width):
                    r, g, b, a = px[x, y]
                    if a >= 128 and (r, g, b) in ramp_map:
                        px[x, y] = ramp_map[(r, g, b)] + (255,)
            tiles.append((v["name"] + "_blue", rem.resize((rem.width * 3, rem.height * 3), Image.Resampling.NEAREST)))
    for t in cars_manifest["train"]:
        im = Image.open(CARS_DIR / t["file"]).convert("RGBA")
        tiles.append((Path(t["file"]).stem, im.resize((im.width * 3, im.height * 3), Image.Resampling.NEAREST)))

    cols = 6
    cell_w, cell_h = 150, 340
    sheet = Image.new("RGBA", (cols * cell_w, ((len(tiles) + cols - 1) // cols) * cell_h), (48, 52, 58, 255))
    draw = ImageDraw.Draw(sheet)
    for i, (label, tim) in enumerate(tiles):
        r, c = i // cols, i % cols
        ox = c * cell_w + (cell_w - tim.width) // 2
        oy = r * cell_h + 10
        sheet.paste(tim, (ox, oy), tim)
        draw.text((c * cell_w + 8, r * cell_h + cell_h - 18), label, fill=(240, 240, 240, 255))
    sheet.save(PREVIEW_DIR / "cars_preview.png")

    # 2. Peds preview (selected key frames at 4x + coat remap sample)
    peds_manifest = json.loads((PEDS_DIR / "manifest.json").read_text())
    jb = [tuple(c[:3]) for c in peds_manifest["colour_bands_rgba"]["jacket"]]
    tb = [tuple(c[:3]) for c in peds_manifest["colour_bands_rgba"]["trousers"]]
    red_jb = [(210, 62, 54), (176, 44, 38), (130, 30, 26)]
    kh_tb = [(42, 46, 56), (28, 30, 38)]
    ped_map = {**dict(zip(jb, red_jb)), **dict(zip(tb, kh_tb))}

    key_idxs = list(range(16)) + [38, 39, 40, 42, 43, 50, 51, 52, 84, 89, 91, 97, 98, 99, 100, 101]
    psheet = Image.new("RGBA", (8 * 100, 5 * 100), (64, 68, 72, 255))
    pdraw = ImageDraw.Draw(psheet)
    for i, idx in enumerate(key_idxs):
        im = Image.open(PEDS_DIR / f"ped_{idx:03d}.png").convert("RGBA")
        # Also show remapped on bottom row
        im4 = im.resize((80, 80), Image.Resampling.NEAREST)
        r, c = i // 8, i % 8
        psheet.paste(im4, (c * 100 + 10, r * 100 + 4), im4)
        pdraw.text((c * 100 + 8, r * 100 + 84), f"#{idx}", fill=(240, 240, 240, 255))
    # Row 5: remapped walk 0..3 + run 0..3
    for i in range(8):
        im = Image.open(PEDS_DIR / f"ped_{i if i < 4 else i + 4:03d}.png").convert("RGBA")
        px = im.load()
        for y in range(20):
            for x in range(20):
                rr, gg, bb, aa = px[x, y]
                if aa >= 128 and (rr, gg, bb) in ped_map:
                    px[x, y] = ped_map[(rr, gg, bb)] + (255,)
        im4 = im.resize((80, 80), Image.Resampling.NEAREST)
        psheet.paste(im4, (i * 100 + 10, 400 + 4), im4)
        pdraw.text((i * 100 + 8, 484), f"remap{i}", fill=(255, 220, 160, 255))
    psheet.save(PREVIEW_DIR / "peds_preview.png")

    # 3. Objects preview
    obj_names = [
        "trashcan.png", "trashcan_knocked.png", "trashcan_tumble_2.png", "trashcan_lid.png",
        "trashcan_lid_tumble_3.png", "dumpster.png", "barrel.png", "barrel_tumble_2.png",
        "crane_gantry.png", "skid_mark_0.png", "skid_mark_2.png", "bloody_mark_0.png",
        "tyre_smoke_2.png", "tyre_smoke_6.png", "explosion_cloud_2.png", "water_splash_4.png",
        "blood_pool_6.png", "spark.png",
    ]
    osheet = Image.new("RGBA", (6 * 120, 3 * 120), (54, 58, 62, 255))
    odraw = ImageDraw.Draw(osheet)
    for i, fn in enumerate(obj_names):
        im = Image.open(OBJ_DIR / fn).convert("RGBA")
        scale = 1 if im.width >= 48 else (2 if im.height > 24 else 4)
        sim = im.resize((im.width * scale, im.height * scale), Image.Resampling.NEAREST)
        r, c = i // 6, i % 6
        osheet.paste(sim, (c * 120 + (120 - sim.width) // 2, r * 120 + (96 - sim.height) // 2), sim)
        odraw.text((c * 120 + 6, r * 120 + 100), fn.replace(".png", ""), fill=(235, 235, 235, 255))
    osheet.save(PREVIEW_DIR / "objects_preview.png")
    print(f"Wrote previews to {PREVIEW_DIR}")


def main() -> int:
    parser = argparse.ArgumentParser(description="Slice Nano Banana sprite sheets for Windy City.")
    parser.add_argument("--sheets-dir", type=Path, default=DEFAULT_SHEETS_DIR)
    parser.add_argument("--no-previews", action="store_true")
    args = parser.parse_args()

    spec = json.loads(PROMPTS_PATH.read_text())
    process_cars(spec, args.sheets_dir)
    process_peds(spec, args.sheets_dir)
    process_objects(spec, args.sheets_dir)
    if not args.no_previews:
        make_previews()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
