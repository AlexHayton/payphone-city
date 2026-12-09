"""Scatter varied building roof lid tiles over the Windy City map.

Rasterises the zones in campaigns/windy_city/src/map/city.toml (in pack order),
then appends a generated block of building zones that replace uniform generic
roofs (`roof_tar_gravel`, `roof_white`, `roof_limestone`, `roof_hvac_dark`,
`roof_watertank`, `roof_slate`) with coherent mixes of skylights, stairheads,
ductwork, chillers, satellite dishes, rooftop gardens, solar panels, billboards,
patched tar, and plain/dormer slate.

Landmark roofs and service shop roofs are left untouched, and every building's
wall tiles, floor count, layer, and palette remap are preserved verbatim.

The generated block sits between the BEGIN/END markers and is replaced on every
run, so this script is safe to re-run after editing city.toml or the tiles.

    python3 tools/windy_gen/scatter_roof_decor.py
"""

from __future__ import annotations

import json
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CITY = ROOT / "campaigns" / "windy_city" / "src" / "map" / "city.toml"
BEGIN = "# >>> BEGIN generated roof decor (tools/windy_gen/scatter_roof_decor.py) >>>"
END = "# <<< END generated roof decor <<<"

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


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def rasterise(zones: list[dict]) -> dict[tuple[int, int], tuple[str, int, dict]]:
    cells: dict[tuple[int, int], tuple[str, int, dict]] = {}
    for idx, z in enumerate(zones):
        kind = z["kind"]
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                cells[(x, y)] = (kind, idx, z)
    return cells


def pick_weighted(roll: int, table: list[tuple[int, str, int]]) -> tuple[str, int]:
    acc = 0
    for weight, lid, rot in table:
        acc += weight
        if roll < acc:
            return lid, rot
    return table[-1][1], table[-1][2]


def choose_roof(
    x: int,
    y: int,
    orig_lid: str,
    floors: int,
    force_watertank: bool,
    force_stairhead: bool,
) -> tuple[str, int]:
    r_kind = h(x, y, 201) % 100
    rot4 = h(x, y, 202) & 3
    rot2 = (h(x, y, 203) & 1) * 2  # 0 or 2

    if orig_lid == "roof_watertank":
        if force_watertank:
            return ("roof_watertank", 0)
        if force_stairhead:
            return ("roof_stairhead", rot4)
        r_sub = h(x, y, 204) % 100
        return pick_weighted(r_sub, [
            (84, "roof_tar_plain", 0),
            (6, "roof_tar_patched", rot4),
            (4, "roof_skylight", rot4),
            (3, "roof_ductwork", rot4),
            (3, "roof_billboard", rot4),
        ])

    if force_stairhead and orig_lid != "roof_slate":
        return ("roof_stairhead", rot4)

    if orig_lid == "roof_tar_gravel":
        return pick_weighted(r_kind, [
            (82, "roof_tar_plain", 0),
            (6, "roof_tar_patched", rot4),
            (4, "roof_tar_gravel", rot4),
            (4, "roof_skylight", rot4),
            (2, "roof_ductwork", rot4),
            (2, "roof_billboard", rot4),
        ])

    if orig_lid == "roof_hvac_dark":
        return pick_weighted(r_kind, [
            (84, "roof_dark_plain", 0),
            (7, "roof_chiller", rot4),
            (5, "roof_ductwork", rot4),
            (4, "roof_hvac_dark", rot4),
        ])

    if orig_lid == "roof_white":
        return pick_weighted(r_kind, [
            (86, "roof_white_plain", 0),
            (6, "roof_white", rot4),
            (4, "roof_chiller", rot4),
            (4, "roof_satellite", rot4),
        ])

    if orig_lid == "roof_limestone":
        return pick_weighted(r_kind, [
            (85, "roof_concrete_plain", 0),
            (6, "roof_skylight", rot4),
            (5, "roof_limestone", rot4),
            (4, "roof_garden", rot4),
        ])

    if orig_lid == "roof_slate":
        return pick_weighted(r_kind, [
            (86, "roof_slate_plain", rot2),
            (10, "roof_slate_dormer", rot2),
            (4, "roof_slate", 0),
        ])

    return (orig_lid, 0)


def format_toml_val(v: object) -> str:
    if isinstance(v, (str, list)):
        return json.dumps(v)
    return str(v)


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")

    zones = tomllib.loads(text)["zone"]
    cells = rasterise(zones)

    by_zone: dict[int, list[tuple[int, int]]] = defaultdict(list)
    for (x, y), (kind, z_idx, z_dict) in cells.items():
        if kind != "building":
            continue
        orig_lid = z_dict.get("lid", "roof_tar_gravel")
        if orig_lid not in GENERIC_ROOFS:
            continue
        if z_dict.get("side") in EXCLUDED_SIDES:
            continue
        by_zone[z_idx].append((x, y))

    picks: dict[tuple[int, int], tuple[int, str, int]] = {}
    for z_idx, coords in by_zone.items():
        z_dict = zones[z_idx]
        orig_lid = z_dict.get("lid", "roof_tar_gravel")
        orig_rot = z_dict.get("lid_rotation", 0)
        floors = z_dict.get("floors", 2)

        tank_cell: tuple[int, int] | None = None
        if orig_lid == "roof_watertank" and len(coords) >= 2:
            tank_cell = min(coords, key=lambda c: (h(c[0], c[1], 205), c[1], c[0]))

        stair_cell: tuple[int, int] | None = None
        if orig_lid != "roof_slate" and len(coords) >= 6:
            cand = [c for c in coords if c != tank_cell]
            if cand:
                stair_cell = min(cand, key=lambda c: (h(c[0], c[1], 206), c[1], c[0]))

        for x, y in coords:
            force_tank = (x, y) == tank_cell
            force_stair = (x, y) == stair_cell
            new_lid, new_rot = choose_roof(x, y, orig_lid, floors, force_tank, force_stair)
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
    last_zone = max(i for i, ln in enumerate(lines) if ln == "[[zone]]")
    ins = next(
        (
            i
            for i in range(last_zone + 1, len(lines))
            if lines[i].startswith("[[") and lines[i] != "[[zone]]"
        ),
        len(lines),
    )
    while ins > last_zone and lines[ins - 1].startswith("#"):
        ins -= 1
    new = "\n".join(lines[:ins]).rstrip("\n") + "\n\n" + block + "\n" + "\n".join(lines[ins:])
    CITY.write_text(new)
    print(f"{runs} zones, {sum(counts.values())} cells")
    for k, v in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
