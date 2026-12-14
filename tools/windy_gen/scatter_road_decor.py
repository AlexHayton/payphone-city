"""Replace repetitive road tiles with topology-aware lane, crosswalk & intersection tiles.

Rasterises layer-3 zones in campaigns/windy_city/src/map/city.toml (matching
`ppc-tool`'s `pack_map` `merge_dirs` logic) plus layers 1..5 road presence for
ramp connectivity, trims dangling multi-dir `dirs` at perimeters/T-junctions,
classifies each flat road cell with consistent left/right edge markings,
suppresses inappropriate crosswalks (Lake Shore Drive, bridges, 1-tile stubs),
places rhythmic lane arrows, and enforces Poisson-disk spacing on manholes and
road plates.

The generated block sits between BEGIN/END markers and is replaced on every run.

    python3 tools/windy_gen/scatter_road_decor.py
"""

from __future__ import annotations

import json
import sys
import tomllib
from collections import deque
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

BASE_LID = {
    "twoway": "road_lane",
    "median": "road_median_lane",
    "ow_r": "road_oneway_r",
    "ow_l": "road_oneway_l",
}
ARROW_LID = {
    "twoway": "road_lane_arrow",
    "median": "road_median_lane_arrow",
    "ow_r": "road_oneway_r_arrow",
    "ow_l": "road_oneway_l_arrow",
}
CW_STOP_LID = {
    "twoway": "road_crosswalk_stop",
    "median": "road_crosswalk_stop_med",
    "ow_r": "road_crosswalk_stop_r",
    "ow_l": "road_crosswalk_stop_l",
}
CW_EXIT_LID = {
    "twoway": "road_crosswalk_exit",
    "median": "road_crosswalk_exit_med",
    "ow_r": "road_crosswalk_exit_r",
    "ow_l": "road_crosswalk_exit_l",
}


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def rasterise(zones: list[dict]) -> tuple[dict[tuple[int, int], dict], set[tuple[int, int, int]]]:
    cells: dict[tuple[int, int], dict] = {}
    all_roads: set[tuple[int, int, int]] = set()
    for z in zones:
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if kind == "road":
                    all_roads.add((x, y, layer))
                    if layer < 3:
                        cells.pop((x, y), None)
                        continue
                    if layer != 3:
                        continue
                    prev = cells.get((x, y))
                    dirs = set(z.get("dirs", []))
                    if prev and prev["kind"] == "road" and z.get("merge_dirs", True):
                        dirs |= prev["dirs"]
                    cells[(x, y)] = {
                        "kind": "road",
                        "lid": z.get("lid", "road_ns"),
                        "lid_rotation": z.get("lid_rotation", 0),
                        "dirs": dirs,
                        "orig_dirs": set(dirs),
                        "slope": z.get("slope", 0),
                        "side": z.get("side"),
                        "ground": z.get("ground"),
                        "remap": z.get("remap", 0),
                    }
                elif kind in ("pavement", "alley"):
                    if layer < 3:
                        cells.pop((x, y), None)
                        continue
                    if layer == 3:
                        cells[(x, y)] = {"kind": kind, "dirs": set(), "orig_dirs": set()}
                elif kind == "water":
                    if layer <= 3:
                        cells[(x, y)] = {"kind": "water", "dirs": set(), "orig_dirs": set()}
                elif kind == "building":
                    floors = max(1, min(6 - layer, z.get("floors", 2)))
                    if layer <= 3 < layer + floors:
                        cells[(x, y)] = {"kind": "building", "dirs": set(), "orig_dirs": set()}
                    elif layer <= 3:
                        cells.pop((x, y), None)
    return cells, all_roads


def is_orig_junction(cell: dict | None) -> bool:
    if not cell or cell["kind"] != "road":
        return False
    dirs = cell["orig_dirs"]
    return bool(dirs & {"N", "S"}) and bool(dirs & {"E", "W"})


def corner_rot_from_dirs(dirs: set[str]) -> int:
    has_n, has_s = "N" in dirs, "S" in dirs
    has_e, has_w = "E" in dirs, "W" in dirs
    if has_n and has_e and not (has_s or has_w):
        return 0
    if has_s and has_e and not (has_n or has_w):
        return 1
    if has_s and has_w and not (has_n or has_e):
        return 2
    if has_n and has_w and not (has_s or has_e):
        return 3
    return 0


def borders_pavement_across_road(x: int, y: int, d: str, cells: dict[tuple[int, int], dict]) -> bool:
    lx, ly = LEFT[d]
    for sign in (1, -1):
        for step in range(1, 7):
            nx, ny = x + sign * step * lx, y + sign * step * ly
            nc = cells.get((nx, ny))
            if not nc:
                break
            if nc["kind"] == "road":
                continue
            if nc["kind"] == "pavement":
                return True
            break
    return False


def classify_profile(x: int, y: int, d: str, cells: dict[tuple[int, int], dict]) -> str:
    lx, ly = LEFT[d]
    opp = OPP[d]
    left_cell = cells.get((x + lx, y + ly))
    right_cell = cells.get((x - lx, y - ly))
    left_dirs = left_cell["orig_dirs"] if left_cell and left_cell["kind"] == "road" else set()
    right_dirs = right_cell["orig_dirs"] if right_cell and right_cell["kind"] == "road" else set()

    left_opp = opp in left_dirs
    left_same = d in left_dirs
    right_same = d in right_dirs

    if left_opp and right_same:
        return "median"
    if left_same and not right_same:
        return "ow_r"
    if not left_opp and not left_same and right_same:
        return "ow_l"
    return "twoway"


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")

    zones = tomllib.loads(text)["zone"]
    cells, all_roads = rasterise(zones)

    # Pass 1: Trim dangling dirs on flat multi-dir road cells (including lsd_scurve/bridge_grate)
    trimmed_non_target: dict[tuple[int, int], tuple[str, int]] = {}
    for (x, y), cell in cells.items():
        if cell["kind"] != "road" or cell["slope"] != 0 or len(cell["orig_dirs"]) <= 1:
            continue
        valid_dirs: set[str] = set()
        for d in cell["orig_dirs"]:
            fx, fy = FWD[d]
            nx, ny = x + fx, y + fy
            nc = cells.get((nx, ny))
            if (nc and nc["kind"] == "road") or any((nx, ny, lz) in all_roads for lz in (2, 4)):
                valid_dirs.add(d)
        if valid_dirs and valid_dirs != cell["dirs"]:
            cell["dirs"] = valid_dirs
            if cell["lid"] not in TARGET_LIDS:
                trimmed_non_target[(x, y)] = (cell["lid"], cell["lid_rotation"])

    # Pass 2: Connected intersection boxes (from orig_dirs so trimmed corner turns stay junction boxes)
    junction_cells = {
        (x, y)
        for (x, y), cell in cells.items()
        if is_orig_junction(cell) and cell["slope"] == 0 and cell["lid"] in TARGET_LIDS
    }
    visited: set[tuple[int, int]] = set()
    intersection_manholes: set[tuple[int, int]] = set()
    intersection_rots: dict[tuple[int, int], int] = {}
    lit_box_cells: set[tuple[int, int]] = set()

    for start in sorted(junction_cells):
        if start in visited:
            continue
        box: list[tuple[int, int]] = []
        q = deque([start])
        visited.add(start)
        while q:
            cx, cy = q.popleft()
            box.append((cx, cy))
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nb = (cx + dx, cy + dy)
                if nb in junction_cells and nb not in visited:
                    visited.add(nb)
                    q.append(nb)
        min_x = min(p[0] for p in box)
        min_y = min(p[1] for p in box)
        if h(min_x, min_y, 301) % 100 < 45:
            mh = min(box, key=lambda c: (h(c[0], c[1], 305), c[1], c[0]))
            intersection_manholes.add(mh)
        for cx, cy in box:
            intersection_rots[(cx, cy)] = corner_rot_from_dirs(cells[(cx, cy)]["orig_dirs"])
        has_seed = any(
            bool(cells[p]["dirs"] & {"N", "S"}) and bool(cells[p]["dirs"] & {"E", "W"})
            for p in box
        )
        touches_lsd = any(166 <= p[0] <= 178 for p in box)
        if has_seed and not touches_lsd:
            lit_box_cells.update(box)

    # Pass 3: Classify single-dir TARGET_LIDS cells (crosswalks vs plain lanes)
    picks: dict[tuple[int, int], tuple[str, int, tuple[str, ...], str | None, str | None, int, int]] = {}

    def emit_cell(x: int, y: int, lid: str, rot: int, traffic_hint: int = 0) -> None:
        cell = cells[(x, y)]
        picks[(x, y)] = (
            lid,
            rot,
            tuple(sorted(cell["dirs"])),
            cell["side"],
            cell["ground"],
            cell["remap"],
            traffic_hint,
        )

    for (x, y), lid_rot in trimmed_non_target.items():
        emit_cell(x, y, lid_rot[0], lid_rot[1])

    for (x, y) in junction_cells:
        if (x, y) in intersection_manholes:
            emit_cell(x, y, "road_intersection_manhole", 0)
        else:
            emit_cell(x, y, "road_intersection", intersection_rots[(x, y)])

    lane_candidates: dict[tuple[int, int], tuple[str, str, int]] = {}
    crosswalk_stop_cells: set[tuple[int, int]] = set()
    crosswalk_all_cells: set[tuple[int, int]] = set()

    for (x, y), cell in cells.items():
        if cell["kind"] != "road" or cell["slope"] != 0 or cell["lid"] not in TARGET_LIDS:
            continue
        if (x, y) in junction_cells:
            continue
        if len(cell["orig_dirs"]) != 1:
            emit_cell(x, y, "road_intersection", 0)
            continue

        d = next(iter(cell["orig_dirs"]))
        rot = DIR_TO_ROT[d]
        fx, fy = FWD[d]
        profile = classify_profile(x, y, d, cells)

        fwd_cell = cells.get((x + fx, y + fy))
        back_cell = cells.get((x - fx, y - fy))
        f_int = is_orig_junction(fwd_cell)
        b_int = is_orig_junction(back_cell)

        near_bridge_or_ramp = (
            (fwd_cell and fwd_cell["kind"] == "road" and (fwd_cell["lid"] == "bridge_grate" or fwd_cell["slope"] != 0))
            or (back_cell and back_cell["kind"] == "road" and (back_cell["lid"] == "bridge_grate" or back_cell["slope"] != 0))
        )
        is_lsd = 166 <= x <= 178
        is_stub = f_int and b_int
        has_pavement = borders_pavement_across_road(x, y, d, cells)
        suppress_cw = is_lsd or near_bridge_or_ramp or is_stub or not has_pavement

        adj_lit = any((x + dx, y + dy) in lit_box_cells for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)))
        hint = 1 if adj_lit else 0

        if cell["lid"] == "crosswalk":
            if profile == "twoway":
                emit_cell(x, y, "road_crosswalk_mid", rot, 0)
            else:
                emit_cell(x, y, CW_STOP_LID[profile], rot, hint)
                crosswalk_stop_cells.add((x, y))
            crosswalk_all_cells.add((x, y))
        elif not suppress_cw and f_int:
            emit_cell(x, y, CW_STOP_LID[profile], rot, hint)
            crosswalk_stop_cells.add((x, y))
            crosswalk_all_cells.add((x, y))
        elif not suppress_cw and b_int:
            emit_cell(x, y, CW_EXIT_LID[profile], rot, hint)
            crosswalk_all_cells.add((x, y))
        else:
            lane_candidates[(x, y)] = (profile, d, rot)

    # Pass 4: Rhythmic arrows (2 tiles upstream of crosswalk stops, then every 8 tiles on straightaways)
    placed_arrows: set[tuple[int, int]] = set()

    def arrow_nearby_in_lane(x: int, y: int, d: str) -> bool:
        fx, fy = FWD[d]
        for k in range(-5, 6):
            if (x + k * fx, y + k * fy) in placed_arrows:
                return True
        return False

    # Priority A: 2 tiles before crosswalk_stop
    arrow_prio_a: list[tuple[int, int]] = []
    for cx, cy in sorted(crosswalk_stop_cells):
        d = next(iter(cells[(cx, cy)]["orig_dirs"]))
        fx, fy = FWD[d]
        ax, ay = cx - 2 * fx, cy - 2 * fy
        cand = lane_candidates.get((ax, ay))
        if cand and cand[1] == d:
            arrow_prio_a.append((ax, ay))

    for ax, ay in arrow_prio_a:
        profile, d, rot = lane_candidates[(ax, ay)]
        if arrow_nearby_in_lane(ax, ay, d):
            continue
        placed_arrows.add((ax, ay))
        emit_cell(ax, ay, ARROW_LID[profile], rot)

    # Priority B: rhythmic cadence along long straightaways
    for (ax, ay) in sorted(lane_candidates):
        if (ax, ay) in placed_arrows:
            continue
        profile, d, rot = lane_candidates[(ax, ay)]
        coord = ay if d in ("N", "S") else ax
        if coord % 8 != 0:
            continue
        fx, fy = FWD[d]
        if (ax + fx, ay + fy) in crosswalk_all_cells or (ax - fx, ay - fy) in crosswalk_all_cells:
            continue
        if arrow_nearby_in_lane(ax, ay, d):
            continue
        placed_arrows.add((ax, ay))
        emit_cell(ax, ay, ARROW_LID[profile], rot)

    # Pass 5: Poisson-disk spaced road plates and manholes on remaining twoway plain cells
    twoway_plain = [
        (x, y)
        for (x, y), (profile, _, _) in lane_candidates.items()
        if profile == "twoway" and (x, y) not in placed_arrows
    ]

    placed_plates: set[tuple[int, int]] = set()
    for (x, y) in sorted(twoway_plain, key=lambda p: (h(p[0], p[1], 312), p[1], p[0])):
        if h(x, y, 311) % 1000 >= 35:
            continue
        # Never adjacent to intersections or crosswalks
        if any(
            (x + dx, y + dy) in junction_cells or (x + dx, y + dy) in crosswalk_all_cells
            for dx in (-1, 0, 1)
            for dy in (-1, 0, 1)
        ):
            continue
        if any(
            (x + dx, y + dy) in placed_plates
            for dx in range(-7, 8)
            for dy in range(-7, 8)
        ):
            continue
        placed_plates.add((x, y))
        _, _, rot = lane_candidates[(x, y)]
        emit_cell(x, y, "road_plate", rot)

    placed_manholes: set[tuple[int, int]] = set()
    all_manholes = set(intersection_manholes)
    for (x, y) in sorted(twoway_plain, key=lambda p: (h(p[0], p[1], 314), p[1], p[0])):
        if (x, y) in placed_plates:
            continue
        if h(x, y, 313) % 1000 >= 95:
            continue
        if any(
            (x + dx, y + dy) in all_manholes
            for dx in range(-4, 5)
            for dy in range(-4, 5)
        ):
            continue
        placed_manholes.add((x, y))
        all_manholes.add((x, y))
        _, _, rot = lane_candidates[(x, y)]
        emit_cell(x, y, "road_lane_manhole", rot)

    # Pass 6: Asphalt patches (max 2 consecutive) and base lane fills
    placed_patches: set[tuple[int, int]] = set()
    for (x, y) in sorted(lane_candidates):
        if (x, y) in picks:
            continue
        profile, d, rot = lane_candidates[(x, y)]
        if profile == "twoway" and h(x, y, 315) % 100 < 15:
            fx, fy = FWD[d]
            consec_back = (x - fx, y - fy) in placed_patches and (x - 2 * fx, y - 2 * fy) in placed_patches
            if not consec_back:
                placed_patches.add((x, y))
                emit_cell(x, y, "road_lane_patched", rot)
                continue
        emit_cell(x, y, BASE_LID[profile], rot)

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
            new_lid, new_rot, sdirs, side, ground, remap, traffic_hint = p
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
            if traffic_hint:
                out.append(f"traffic_hint = {traffic_hint}")
            out.append("")
            runs += 1
            counts[new_lid] = counts.get(new_lid, 0) + (x1 - x + 1)
            x = x1 + 1
    out.append(END)
    block = "\n".join(out) + "\n"

    lines = text.split("\n")
    ins = None
    for marker in ("# >>> BEGIN generated street decor", "# >>> BEGIN generated vertical props"):
        ins = next((i for i, ln in enumerate(lines) if ln.startswith(marker)), None)
        if ins is not None:
            break
    if ins is None:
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
    new = "\n".join(lines[:ins]).rstrip("\n") + "\n\n" + block + "\n" + "\n".join(lines[ins:])
    CITY.write_text(new)
    print(f"{runs} zones, {sum(counts.values())} cells (trimmed {len(trimmed_non_target)} non-target cells)")
    for k, v in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
