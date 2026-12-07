"""Replace repetitive double-curbed road tiles with topology-aware lane & intersection tiles.

Rasterises layer-3 zones in campaigns/windy_city/src/map/city.toml (matching
`ppc-tool`'s `pack_map` `merge_dirs` logic), classifies each flat road cell as
an intersection, crosswalk approach/exit, two-way lane, one-way outer/inner
lane, or divided median lane, and appends a generated block of `[[zone]]`
entries that re-skin those roads while preserving every cell's exact `dirs`.

Special surface lids (`bridge_grate`, `lsd_scurve`, `lower_wacker_road`) and
ramps (`slope > 0`) or non-layer-3 roads are left untouched.

The generated block sits between BEGIN/END markers and is replaced on every run.

    python3 tools/windy_gen/scatter_road_decor.py
"""

from __future__ import annotations

import json
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CITY = ROOT / "campaigns" / "windy_city" / "src" / "map" / "city.toml"
BEGIN = "# >>> BEGIN generated road decor (tools/windy_gen/scatter_road_decor.py) >>>"
END = "# <<< END generated road decor <<<"

TARGET_LIDS = {"road_ns", "road_ew", "wabash_oneway", "lsd_asphalt", "crosswalk"}

DIR_TO_ROT = {"N": 0, "E": 1, "S": 2, "W": 3}
FWD = {"N": (0, -1), "E": (1, 0), "S": (0, 1), "W": (-1, 0)}
LEFT = {"N": (-1, 0), "E": (0, -1), "S": (1, 0), "W": (0, 1)}
OPP = {"N": "S", "S": "N", "E": "W", "W": "E"}


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def pick_weighted(roll: int, table: list[tuple[int, str]]) -> str:
    acc = 0
    for weight, lid in table:
        acc += weight
        if roll < acc:
            return lid
    return table[-1][1]


def rasterise_layer3(zones: list[dict]) -> dict[tuple[int, int], dict]:
    cells: dict[tuple[int, int], dict] = {}
    for z in zones:
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if kind == "road":
                    if layer != 3:
                        continue
                    prev = cells.get((x, y))
                    dirs = set(z.get("dirs", []))
                    if prev and prev["kind"] == "road" and z.get("merge_dirs", True):
                        dirs |= prev["dirs"]
                    cells[(x, y)] = {
                        "kind": "road",
                        "lid": z.get("lid", "road_ns"),
                        "dirs": dirs,
                        "slope": z.get("slope", 0),
                        "side": z.get("side"),
                        "ground": z.get("ground"),
                        "remap": z.get("remap", 0),
                    }
                elif kind in ("pavement", "alley"):
                    if layer <= 3:
                        cells[(x, y)] = {"kind": kind, "dirs": set()}
                elif kind == "water":
                    if layer <= 3:
                        cells[(x, y)] = {"kind": "water", "dirs": set()}
                elif kind == "building":
                    floors = max(1, min(6 - layer, z.get("floors", 2)))
                    if layer <= 3 < layer + floors:
                        cells[(x, y)] = {"kind": "building", "dirs": set()}
                    elif layer <= 3:
                        cells.pop((x, y), None)
    return cells


def is_intersection(cell: dict | None) -> bool:
    if not cell or cell["kind"] != "road":
        return False
    dirs = cell["dirs"]
    return bool(dirs & {"N", "S"}) and bool(dirs & {"E", "W"})


def decide(x: int, y: int, cell: dict, cells: dict[tuple[int, int], dict]) -> tuple[str, int]:
    dirs = cell["dirs"]
    has_ns = bool(dirs & {"N", "S"})
    has_ew = bool(dirs & {"E", "W"})

    if has_ns and has_ew:
        if h(x, y, 301) % 100 < 20:
            return ("road_intersection_manhole", h(x, y, 302) & 3)
        return ("road_intersection", h(x, y, 302) & 3)

    if len(dirs) != 1:
        return ("road_intersection", 0)

    d = next(iter(dirs))
    rot = DIR_TO_ROT[d]
    fx, fy = FWD[d]
    lx, ly = LEFT[d]
    opp = OPP[d]

    if is_intersection(cells.get((x + fx, y + fy))):
        return ("road_crosswalk_stop", rot)
    if is_intersection(cells.get((x - fx, y - fy))):
        return ("road_crosswalk_exit", rot)

    left_cell = cells.get((x + lx, y + ly))
    right_cell = cells.get((x - lx, y - ly))
    left_dirs = left_cell["dirs"] if left_cell and left_cell["kind"] == "road" else set()
    right_dirs = right_cell["dirs"] if right_cell and right_cell["kind"] == "road" else set()

    left_opp = opp in left_dirs
    left_same = d in left_dirs
    right_same = d in right_dirs

    if left_opp and right_same:
        return ("road_median_lane", rot)
    if left_same and not right_same:
        return ("road_oneway_r", rot)
    if not left_opp and not left_same and right_same:
        return ("road_oneway_l", rot)

    lid = pick_weighted(
        h(x, y, 303) % 100,
        [
            (66, "road_lane"),
            (15, "road_lane_patched"),
            (8, "road_lane_manhole"),
            (8, "road_lane_arrow"),
            (3, "road_plate"),
        ],
    )
    return (lid, rot)


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")

    zones = tomllib.loads(text)["zone"]
    cells = rasterise_layer3(zones)

    picks: dict[tuple[int, int], tuple[str, int, tuple[str, ...], str | None, str | None, int]] = {}
    for (x, y), cell in cells.items():
        if cell["kind"] != "road" or cell["slope"] != 0:
            continue
        if cell["lid"] not in TARGET_LIDS:
            continue
        new_lid, new_rot = decide(x, y, cell, cells)
        picks[(x, y)] = (
            new_lid,
            new_rot,
            tuple(sorted(cell["dirs"])),
            cell["side"],
            cell["ground"],
            cell["remap"],
        )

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
            new_lid, new_rot, sdirs, side, ground, remap = p
            out += [
                "[[zone]]",
                'kind = "road"',
                f"x0 = {x}",
                f"y0 = {y}",
                f"x1 = {x1}",
                f"y1 = {y}",
                f"dirs = {json.dumps(list(sdirs))}",
                "merge_dirs = false",
                f"lid = {json.dumps(new_lid)}",
            ]
            if new_rot:
                out.append(f"lid_rotation = {new_rot}")
            if side is not None:
                out.append(f"side = {json.dumps(side)}")
            if ground is not None:
                out.append(f"ground = {json.dumps(ground)}")
            if remap:
                out.append(f"remap = {remap}")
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
