"""Scatter varied building roof lid tiles over the Windy City map.

Rasterises the zones in campaigns/windy_city/src/map/city.toml (in pack order),
groups eligible generic building roofs into 4-connected building footprints
sharing (layer, floors, orig_lid, side, remap), and emits a generated block of
building zones with:
  - Maximum 1 `roof_watertank` per connected building footprint AND global
    Chebyshev distance >= 3 between watertanks
  - Street-facing `roof_billboard` tiles on perimeter roof cells with a nearby
    road, oriented toward that street and spaced >= 6 tiles apart
  - Ordered skylight grids on large warehouse/loft/Chicago-window footprints
  - Global spacing (no orthogonal or diagonal adjacency) across all feature
    roof tiles (`roof_watertank`, `roof_stairhead`, `roof_billboard`,
    `roof_satellite`, `roof_chiller`, `roof_garden`, `roof_ductwork`,
    `roof_slate_dormer`, `roof_skylight`)

Landmark roofs and service shop roofs are left untouched, and every building's
wall tiles, floor count, layer, and palette remap are preserved verbatim.

    python3 tools/windy_gen/scatter_roof_decor.py
"""

from __future__ import annotations

import json
import sys
import tomllib
from collections import defaultdict, deque
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CITY = ROOT / "campaigns" / "windy_city" / "src" / "map" / "city.toml"
BEGIN = "# >>> BEGIN generated roof decor (tools/windy_gen/scatter_roof_decor.py) >>>"
END = "# <<< END generated roof decor <<<"
ROAD_BEGIN = "# >>> BEGIN generated road decor"
STREET_BEGIN = "# >>> BEGIN generated street decor"

GENERIC_ROOFS = {
    "roof_tar_gravel",
    "roof_white",
    "roof_limestone",
    "roof_hvac_dark",
    "roof_watertank",
    "roof_slate",
}
EXCLUDED_SIDES = {
    "spray_shop",
    "bomb_shop",
    "sears_black",
    "sears_crown",
    "hancock_xbrace",
    "amoco_marble",
    "wrigley_terracotta",
    "wrigley_clock",
    "tribune_gothic",
    "water_tower",
    "water_tower_base",
    "theatre_marquee",
    "theatre_sign",
    "marina_corncob",
    "colonnade_marble",
    "beaux_arts",
    "cbot_deco",
    "carbide",
    "mart_artdeco",
    "thompson_glass",
    "ballpark_concrete",
    "ballpark_marquee",
    "arena_brick",
    "stadium_old",
    "ivy_wall",
    "glass_green",
    "glass_blue",
    "mies_steel",
    "corten",
    "post_office",
    "monadnock",
    "dearborn_station",
}
SKYLIGHT_GRID_SIDES = {"warehouse_loft", "loop_granite", "chicago_window"}
COPY_KEYS = (
    "floors",
    "layer",
    "side",
    "ground_side",
    "top_side",
    "side_w",
    "side_e",
    "side_n",
    "side_s",
    "ground",
    "remap",
)
PLAIN_BASE = {
    "roof_tar_gravel": "roof_tar_plain",
    "roof_watertank": "roof_tar_plain",
    "roof_hvac_dark": "roof_dark_plain",
    "roof_white": "roof_white_plain",
    "roof_limestone": "roof_concrete_plain",
    "roof_slate": "roof_slate_plain",
}


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def rasterise(zones: list[dict]) -> dict[tuple[int, int], tuple[str, int, dict]]:
    cells: dict[tuple[int, int], tuple[str, int, dict]] = {}
    for idx, z in enumerate(zones):
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if kind == "building" or layer <= 3:
                    cells[(x, y)] = (kind, idx, z)
    return cells


def within_dist(pt: tuple[int, int], pool: set[tuple[int, int]], radius: int) -> bool:
    px, py = pt
    r = radius - 1
    for dy in range(-r, r + 1):
        for dx in range(-r, r + 1):
            if (px + dx, py + dy) in pool:
                return True
    return False


def format_toml_val(v: object) -> str:
    if isinstance(v, (str, list)):
        return json.dumps(v)
    return str(v)


def find_insert_line(lines: list[str]) -> int:
    for marker in (ROAD_BEGIN, STREET_BEGIN, "# >>> BEGIN generated vertical props"):
        for i, ln in enumerate(lines):
            if ln.startswith(marker):
                return i
    last_zone = max(i for i, ln in enumerate(lines) if ln == "[[zone]]")
    ins = next(
        (
            i
            for i in range(last_zone + 1, len(lines))
            if lines[i].startswith("[[") and lines[i] != "[[zone]]"
        ),
        len(lines),
    )
    while ins > last_zone and lines[ins - 1].startswith("#") and not lines[ins - 1].startswith("# <<<"):
        ins -= 1
    return ins


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")

    zones = tomllib.loads(text)["zone"]
    cells = rasterise(zones)

    # Collect eligible generic building cells
    eligible: dict[tuple[int, int], tuple[int, tuple]] = {}
    for (x, y), (kind, z_idx, z_dict) in cells.items():
        if kind != "building":
            continue
        orig_lid = z_dict.get("lid", "roof_tar_gravel")
        if orig_lid not in GENERIC_ROOFS:
            continue
        side = z_dict.get("side")
        if side in EXCLUDED_SIDES:
            continue
        sig = (
            z_dict.get("layer", 3),
            z_dict.get("floors", 2),
            orig_lid,
            side,
            z_dict.get("remap", 0),
        )
        eligible[(x, y)] = (z_idx, sig)

    # Group into 4-connected footprints sharing signature
    footprints: list[tuple[tuple, list[tuple[int, int]]]] = []
    seen: set[tuple[int, int]] = set()
    for start in sorted(eligible):
        if start in seen:
            continue
        sig = eligible[start][1]
        comp: list[tuple[int, int]] = []
        q = deque([start])
        seen.add(start)
        while q:
            cx, cy = q.popleft()
            comp.append((cx, cy))
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nb = (cx + dx, cy + dy)
                if nb in eligible and nb not in seen and eligible[nb][1] == sig:
                    seen.add(nb)
                    q.append(nb)
        footprints.append((sig, comp))

    chosen: dict[tuple[int, int], tuple[str, int]] = {}
    all_features: set[tuple[int, int]] = set()
    watertanks: set[tuple[int, int]] = set()
    billboards: set[tuple[int, int]] = set()

    # Pass 1: Max 1 roof_watertank per footprint AND Chebyshev distance >= 3 globally
    wt_footprints = [
        comp for sig, comp in footprints if sig[2] == "roof_watertank"
    ]
    # Prefer larger footprints first so iconic mid-block buildings keep their tank
    wt_footprints.sort(key=lambda c: (-len(c), min(c)))
    for comp in wt_footprints:
        cands = sorted(comp, key=lambda p: (h(p[0], p[1], 205), p[1], p[0]))
        for pt in cands:
            if not within_dist(pt, watertanks, 3) and not within_dist(pt, all_features, 2):
                chosen[pt] = ("roof_watertank", 0)
                watertanks.add(pt)
                all_features.add(pt)
                break

    # Pass 2: One stairhead on medium/large non-slate footprints (>= 6 cells)
    for sig, comp in sorted(footprints, key=lambda item: (-len(item[1]), min(item[1]))):
        orig_lid = sig[2]
        if orig_lid == "roof_slate" or len(comp) < 6:
            continue
        cands = sorted(
            [p for p in comp if p not in chosen],
            key=lambda p: (h(p[0], p[1], 206), p[1], p[0]),
        )
        for pt in cands:
            if not within_dist(pt, all_features, 2):
                chosen[pt] = ("roof_stairhead", h(pt[0], pt[1], 202) & 3)
                all_features.add(pt)
                break

    # Pass 3: Street-facing billboards on tar_gravel / watertank perimeter cells (min_dist >= 6)
    ROAD_DIRS = [((0, -1), 0), ((1, 0), 1), ((0, 1), 2), ((-1, 0), 3)]
    bb_cands: list[tuple[int, int, int]] = []
    for sig, comp in footprints:
        if sig[2] not in ("roof_tar_gravel", "roof_watertank"):
            continue
        comp_set = set(comp)
        for x, y in comp:
            if (x, y) in chosen:
                continue
            for (dx, dy), rot in ROAD_DIRS:
                if (x + dx, y + dy) in comp_set:
                    continue
                # Look 1..3 cells out for a visible road (not blocked by building)
                for dist in (1, 2, 3):
                    nc = cells.get((x + dist * dx, y + dist * dy))
                    if not nc:
                        break
                    if nc[0] == "building":
                        break
                    if nc[0] == "road":
                        bb_cands.append((x, y, rot))
                        break
                else:
                    continue
                break

    for x, y, rot in sorted(bb_cands, key=lambda item: (h(item[0], item[1], 207), item[1], item[0])):
        if h(x, y, 208) % 100 >= 14:
            continue
        if within_dist((x, y), billboards, 6) or within_dist((x, y), all_features, 2):
            continue
        chosen[(x, y)] = ("roof_billboard", rot)
        billboards.add((x, y))
        all_features.add((x, y))

    # Pass 4: Ordered skylight grids on large warehouse / loft / Chicago-window footprints
    for sig, comp in footprints:
        orig_lid, side = sig[2], sig[3]
        if orig_lid not in ("roof_tar_gravel", "roof_limestone", "roof_watertank"):
            continue
        if side not in SKYLIGHT_GRID_SIDES:
            continue
        xs = [p[0] for p in comp]
        ys = [p[1] for p in comp]
        x0, x1, y0, y1 = min(xs), max(xs), min(ys), max(ys)
        if (x1 - x0 + 1) < 3 or (y1 - y0 + 1) < 3:
            continue
        if h(x0, y0, 210) % 100 >= 35:
            continue
        for x, y in sorted(comp):
            if (x - x0) % 2 == 1 and (y - y0) % 2 == 1:
                if (x, y) not in chosen and not within_dist((x, y), all_features, 2):
                    chosen[(x, y)] = ("roof_skylight", 0)
                    all_features.add((x, y))

    # Pass 5: Remaining sparse feature props with global spacing (min_dist >= 2)
    rem_cands = sorted(
        [p for p in eligible if p not in chosen],
        key=lambda p: (h(p[0], p[1], 211), p[1], p[0]),
    )
    for x, y in rem_cands:
        if within_dist((x, y), all_features, 2):
            continue
        orig_lid = eligible[(x, y)][1][2]
        r = h(x, y, 201) % 100
        rot4 = h(x, y, 202) & 3
        rot2 = (h(x, y, 203) & 1) * 2

        pick: tuple[str, int] | None = None
        if orig_lid in ("roof_tar_gravel", "roof_watertank"):
            if r < 4:
                pick = ("roof_skylight", rot4)
            elif r < 7:
                pick = ("roof_ductwork", rot4)
        elif orig_lid == "roof_hvac_dark":
            if r < 7:
                pick = ("roof_chiller", rot4)
            elif r < 12:
                pick = ("roof_ductwork", rot4)
        elif orig_lid == "roof_white":
            if r < 4:
                pick = ("roof_chiller", rot4)
            elif r < 8:
                pick = ("roof_satellite", rot4)
        elif orig_lid == "roof_limestone":
            if r < 5:
                pick = ("roof_skylight", rot4)
            elif r < 8:
                pick = ("roof_garden", rot4)
        elif orig_lid == "roof_slate":
            if r < 10:
                pick = ("roof_slate_dormer", rot2)

        if pick:
            chosen[(x, y)] = pick
            all_features.add((x, y))

    # Pass 6: Clean plain / patched base roofs on all remaining eligible cells
    picks: dict[tuple[int, int], tuple[int, str, int]] = {}
    for (x, y), (z_idx, sig) in eligible.items():
        z_dict = zones[z_idx]
        orig_lid = sig[2]
        orig_rot = z_dict.get("lid_rotation", 0)
        if (x, y) in chosen:
            new_lid, new_rot = chosen[(x, y)]
        else:
            rot4 = h(x, y, 202) & 3
            rot2 = (h(x, y, 203) & 1) * 2
            if orig_lid in ("roof_tar_gravel", "roof_watertank") and h(x, y, 212) % 100 < 6:
                new_lid, new_rot = ("roof_tar_patched", rot4)
            elif orig_lid == "roof_slate":
                new_lid, new_rot = ("roof_slate_plain", rot2)
            else:
                new_lid, new_rot = (PLAIN_BASE[orig_lid], 0)
        if (new_lid, new_rot) != (orig_lid, orig_rot):
            picks[(x, y)] = (z_idx, new_lid, new_rot)

    out: list[str] = [BEGIN, ""]
    runs = 0
    counts: dict[str, int] = {}
    for y in range(256):
        x = 0
        while x < 256:
            p = picks.get((x, y))
            if not p:
                x += 1
                continue
            x1 = x
            while picks.get((x1 + 1, y)) == p:
                x1 += 1
            z_idx, new_lid, new_rot = p
            z_dict = zones[z_idx]
            out += [
                "[[zone]]",
                'kind = "building"',
                f"x0 = {x}",
                f"y0 = {y}",
                f"x1 = {x1}",
                f"y1 = {y}",
            ]
            for k in COPY_KEYS:
                if k in z_dict:
                    out.append(f"{k} = {format_toml_val(z_dict[k])}")
            out.append(f"lid = {json.dumps(new_lid)}")
            if new_rot:
                out.append(f"lid_rotation = {new_rot}")
            out.append("")
            runs += 1
            counts[new_lid] = counts.get(new_lid, 0) + (x1 - x + 1)
            x = x1 + 1
    out.append(END)
    block = "\n".join(out) + "\n"

    lines = text.split("\n")
    ins = find_insert_line(lines)
    new = "\n".join(lines[:ins]).rstrip("\n") + "\n\n" + block + "\n" + "\n".join(lines[ins:])
    CITY.write_text(new)
    print(f"{runs} zones, {sum(counts.values())} cells ({len(footprints)} footprints)")
    for k, v in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
