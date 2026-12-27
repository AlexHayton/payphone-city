"""Scatter rule-driven physical startup props and parked cars in Windy City.

Appends a generated block of `[[object]]` entries at the end of
campaigns/windy_city/src/map/city.toml (between BEGIN/END markers), leaving all
hand-authored `[[object]]` entries untouched:
  1. Knockable `traffic_cone` / `barricade` on `pavement_construction`
  2. Smashable water-squirting `hydrant` along `kerb_gutter` utility strips
  3. Bashable `bench` props along sidewalks (`kerb_gutter`) and park/riverwalk paths
  4. Knockable `trashcan` + paired `trashcan_lid` along commercial kerbs & alleys
  5. Smashable `crate` stacks, knockable `barrel`s, and `dumpster`s in alleys, docks, & scrapyards
  6. Parked vehicles inside `parking_lot` interior cells

    python3 tools/windy_gen/scatter_objects.py
"""

from __future__ import annotations

import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "campaigns" / "windy_city" / "src"
CITY = SRC / "map" / "city.toml"
MISSIONS_DIR = SRC / "missions"
BEGIN = "# >>> BEGIN generated street objects (tools/windy_gen/scatter_objects.py) >>>"
END = "# <<< END generated street objects <<<"

DIRS4 = ((1, 0), (-1, 0), (0, 1), (0, -1))
# Kerb facing conventions matching scatter_street_decor.py:
#   ((dx_to_road, dy_to_road), bench_rotation_1024)
KERB_FACING = (
    ((0, 1), 0),     # road south -> face south
    ((-1, 0), 768),  # road west  -> face west
    ((0, -1), 512),  # road north -> face north
    ((1, 0), 256),   # road east  -> face east
)


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def rasterise_layer3(zones: list[dict]) -> dict[tuple[int, int], dict]:
    cells: dict[tuple[int, int], dict] = {}
    for z in zones:
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if kind in ("road", "pavement", "alley"):
                    if layer < 3:
                        cells.pop((x, y), None)
                    if layer != 3:
                        continue
                    default_lid = (
                        "road_ns"
                        if kind == "road"
                        else ("sidewalk" if kind == "pavement" else "alley_cobble")
                    )
                    cells[(x, y)] = {
                        "kind": kind,
                        "lid": z.get("lid", default_lid),
                        "slope": z.get("slope", 0),
                        "ground": z.get("ground"),
                    }
                elif kind == "water":
                    if layer <= 3:
                        cells[(x, y)] = {"kind": "water", "lid": "water", "slope": 0, "ground": "water"}
                elif kind == "building":
                    floors = max(1, min(6 - layer, z.get("floors", 2)))
                    if layer <= 3 < layer + floors:
                        cells[(x, y)] = {
                            "kind": "building",
                            "lid": z.get("lid", ""),
                            "slope": 0,
                            "ground": "building",
                        }
                    elif layer <= 3:
                        cells.pop((x, y), None)
    return cells


def add_disc(mask: set[tuple[int, int]], cx: int, cy: int, radius: int) -> None:
    for dy in range(-radius, radius + 1):
        for dx in range(-radius, radius + 1):
            mask.add((cx + dx, cy + dy))


def build_exclusion_mask(data: dict, cells: dict[tuple[int, int], dict]) -> set[tuple[int, int]]:
    excluded: set[tuple[int, int]] = set()

    for obj in data.get("object", []):
        ox, oy = int(obj["x"]), int(obj["y"])
        if obj.get("pixels") or ox >= 256 or oy >= 256:
            ox //= 64
            oy //= 64
        add_disc(excluded, ox, oy, 2)

    for rt in data.get("route", []):
        pts = rt.get("points", [])
        n = len(pts)
        for i in range(n):
            x0, y0 = int(pts[i][0]), int(pts[i][1])
            add_disc(excluded, x0, y0, 2)
            if i + 1 < n or rt.get("kind") == "police":
                x1, y1 = int(pts[(i + 1) % n][0]), int(pts[(i + 1) % n][1])
                steps = max(abs(x1 - x0), abs(y1 - y0), 1)
                for s in range(steps + 1):
                    px = round(x0 + (x1 - x0) * s / steps)
                    py = round(y0 + (y1 - y0) * s / steps)
                    add_disc(excluded, px, py, 2)

    for key in ("police_station", "hospital", "fire_station"):
        for entry in data.get(key, []):
            add_disc(excluded, int(entry["x"]), int(entry["y"]), 3)
    for loop in data.get("el_loop", []):
        for st in loop.get("stations", []):
            add_disc(excluded, int(st["x"]), int(st["y"]), 3)

    for (x, y), c in cells.items():
        if c.get("lid") in ("respray_bay", "bomb_bay", "export_bay"):
            add_disc(excluded, x, y, 3)
    add_disc(excluded, 35, 227, 3)

    if MISSIONS_DIR.is_dir():
        for mpath in sorted(MISSIONS_DIR.glob("*.toml")):
            mdata = tomllib.loads(mpath.read_text())
            for decl in mdata.get("decl", []):
                pos = decl.get("pos")
                if isinstance(pos, list) and len(pos) >= 2:
                    px, py = int(pos[0]), int(pos[1])
                    if px >= 256 or py >= 256:
                        px //= 64
                        py //= 64
                    add_disc(excluded, px, py, 4)

    add_disc(excluded, 48, 136, 2)
    add_disc(excluded, 134, 141, 2)
    return excluded


def within_dist(pt: tuple[int, int], pool: set[tuple[int, int]], radius: int) -> bool:
    px, py = pt
    r = radius - 1
    for dy in range(-r, r + 1):
        for dx in range(-r, r + 1):
            if (px + dx, py + dy) in pool:
                return True
    return False


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")

    data = tomllib.loads(text)
    cells = rasterise_layer3(data["zone"])
    excluded = build_exclusion_mask(data, cells)

    emitted: list[dict] = []
    placed_all: set[tuple[int, int]] = set()
    placed_by_cat: dict[str, set[tuple[int, int]]] = {
        "hydrant": set(),
        "bench": set(),
        "bin": set(),
        "constr": set(),
        "alley": set(),
        "ind": set(),
        "parked": set(),
    }

    def can_place(pt: tuple[int, int], cat: str, min_cat: int, min_any: int = 2) -> bool:
        if pt in excluded or pt in placed_all:
            return False
        c = cells.get(pt)
        if not c or c["slope"] != 0 or c["kind"] in ("road", "building", "water"):
            return False
        if within_dist(pt, placed_by_cat[cat], min_cat):
            return False
        if min_any > 0 and within_dist(pt, placed_all, min_any):
            return False
        return True

    def emit_block(pt: tuple[int, int], cat: str, kind: str, rotation: int = 0, remap: int | None = None) -> None:
        obj = {"x": pt[0], "y": pt[1], "z": 3, "kind": kind, "rotation": rotation}
        if remap is not None:
            obj["remap"] = remap
        emitted.append(obj)
        placed_by_cat[cat].add(pt)
        placed_all.add(pt)

    def emit_pixels(
        pt: tuple[int, int],
        cat: str,
        kind: str,
        px: int,
        py: int,
        rotation: int = 0,
        mark: bool = True,
    ) -> None:
        emitted.append({"x": px, "y": py, "z": 3, "kind": kind, "rotation": rotation, "pixels": True})
        if mark:
            placed_by_cat[cat].add(pt)
            placed_all.add(pt)

    # Identify straight kerb_gutter cells (exactly 1 adjacent road, excluding corners & bridges)
    kerb_info: dict[tuple[int, int], tuple[tuple[int, int], int, bool]] = {}
    corner_cells: set[tuple[int, int]] = set()
    for (x, y), c in cells.items():
        if c["kind"] != "pavement" or c.get("ground") == "field":
            continue
        adj_roads = [((dx, dy), rot) for (dx, dy), rot in KERB_FACING if cells.get((x + dx, y + dy), {}).get("kind") == "road"]
        if len(adj_roads) >= 2:
            corner_cells.add((x, y))
        elif len(adj_roads) == 1 and c["lid"] == "kerb_gutter":
            (dx, dy), rot = adj_roads[0]
            rc = cells[(x + dx, y + dy)]
            if rc["slope"] == 0 and rc.get("lid") not in ("bridge_grate", "lower_wacker_road"):
                near_bldg = any(cells.get((x + bx, y + by), {}).get("kind") == "building" for bx, by in DIRS4)
                kerb_info[(x, y)] = ((dx, dy), rot, near_bldg)

    near_corner_2: set[tuple[int, int]] = set()
    for cx, cy in corner_cells:
        for dy in range(-2, 3):
            for dx in range(-2, 3):
                near_corner_2.add((cx + dx, cy + dy))

    # 1. Smashable water-squirting fire hydrants along kerb_gutter (min_dist >= 6)
    hyd_cands = [
        (0 if pt in near_corner_2 else 1, pt)
        for pt in kerb_info
        if pt[0] < 165
    ]
    hyd_cands.sort(key=lambda it: (it[0], h(it[1][0], it[1][1], 211), it[1][1], it[1][0]))
    for tier, pt in hyd_cands:
        if len(placed_by_cat["hydrant"]) >= 210:
            break
        if tier == 1 and h(pt[0], pt[1], 212) % 100 >= 25:
            continue
        if not can_place(pt, "hydrant", 6, min_any=2):
            continue
        (dx, dy), rot, _ = kerb_info[pt]
        emit_pixels(pt, "hydrant", "hydrant", pt[0] * 64 + 32 + dx * 14, pt[1] * 64 + 32 + dy * 14, rotation=rot)

    # 2. Bashable benches on kerb_gutter (away from buildings) & Grant/Lincoln Park + Riverwalk paths
    bench_cands: list[tuple[int, int, int, int]] = []  # (priority, x, y, rot)
    for pt, ((dx, dy), rot, near_bldg) in kerb_info.items():
        if not near_bldg:
            bench_cands.append((1, pt[0], pt[1], rot))

    for (x, y), c in cells.items():
        if c["kind"] != "pavement" or c["lid"] not in ("park_path", "boardwalk", "plaza_brick"):
            continue
        # Bench on park/riverwalk path facing adjacent grass or water edge
        for (dx, dy), rot in KERB_FACING:
            nb = cells.get((x + dx, y + dy))
            if nb and (nb["kind"] == "water" or "grass" in nb.get("lid", "")):
                # Face bench toward the path center (away from the grass/water)
                back_rot = (rot + 512) & 1023
                bench_cands.append((0, x, y, back_rot))
                break

    bench_cands.sort(key=lambda it: (it[0], h(it[1], it[2], 231), it[2], it[1]))
    for prio, bx, by, rot in bench_cands:
        pt = (bx, by)
        if len(placed_by_cat["bench"]) >= 120:
            break
        pct = 32 if prio == 0 else 28
        if h(bx, by, 232) % 100 >= pct:
            continue
        min_b = 4 if prio == 0 else 5
        if not can_place(pt, "bench", min_b, min_any=2):
            continue
        if pt in kerb_info:
            (dx, dy), _, _ = kerb_info[pt]
            px, py = bx * 64 + 32 + dx * 10, by * 64 + 32 + dy * 10
        else:
            px, py = bx * 64 + 32, by * 64 + 32
        emit_pixels(pt, "bench", "bench", px, py, rotation=rot)

    # 3. Knockable sidewalk trash cans (with paired lids) along kerb_gutter (min_dist >= 7)
    kerb_bin_cands = sorted(
        kerb_info,
        key=lambda p: (h(p[0], p[1], 741), p[1], p[0]),
    )
    for pt in kerb_bin_cands:
        if len(placed_by_cat["bin"]) >= 55:
            break
        if h(pt[0], pt[1], 742) % 100 >= 14:
            continue
        if not can_place(pt, "bin", 7, min_any=2):
            continue
        (dx, dy), rot, _ = kerb_info[pt]
        px = pt[0] * 64 + 32 + dx * 14
        py = pt[1] * 64 + 32 + dy * 14
        emit_pixels(pt, "bin", "trashcan", px, py, rotation=rot, mark=True)
        emit_pixels(pt, "bin", "trashcan_lid", px, py, rotation=rot, mark=False)

    # 4. Construction barriers (~35% of pavement_construction cells, min_dist >= 10)
    constr_pts = sorted(
        [p for p, c in cells.items() if c["kind"] == "pavement" and c["lid"] == "pavement_construction"],
        key=lambda p: (h(p[0], p[1], 701), p[1], p[0]),
    )
    for pt in constr_pts:
        if len(placed_by_cat["constr"]) >= 12:
            break
        if h(pt[0], pt[1], 702) % 100 >= 40:
            continue
        if not can_place(pt, "constr", 10, min_any=2):
            continue
        kind = "barricade" if (h(pt[0], pt[1], 703) & 1) == 0 else "traffic_cone"
        emit_block(pt, "constr", kind)

    # 5. Alley smashable crates, trashcans+lids, barrels, and dumpsters (>=2-wide alleys)
    alley_cands = []
    for (x, y), c in cells.items():
        if c["kind"] != "alley" or c["lid"] != "alley_cobble":
            continue
        bldg_adj = any(cells.get((x + dx, y + dy), {}).get("kind") == "building" for dx, dy in DIRS4)
        adj_alley = sum(1 for dx, dy in DIRS4 if cells.get((x + dx, y + dy), {}).get("kind") == "alley")
        if bldg_adj and adj_alley >= 2:
            alley_cands.append((x, y))

    for pt in sorted(alley_cands, key=lambda p: (h(p[0], p[1], 711), p[1], p[0])):
        if len(placed_by_cat["alley"]) >= 64:
            break
        if h(pt[0], pt[1], 712) % 100 >= 42:
            continue
        if not can_place(pt, "alley", 5, min_any=2):
            continue
        roll = h(pt[0], pt[1], 713) % 5
        if roll in (0, 1):
            emit_block(pt, "alley", "crate")
        elif roll == 2:
            px, py = pt[0] * 64 + 32, pt[1] * 64 + 32
            emit_pixels(pt, "alley", "trashcan", px, py, mark=True)
            emit_pixels(pt, "alley", "trashcan_lid", px, py, mark=False)
        elif roll == 3:
            emit_block(pt, "alley", "barrel")
        else:
            rot = (h(pt[0], pt[1], 714) & 3) * 256
            emit_block(pt, "alley", "dumpster", rotation=rot)

    # 6. Scrapyard, dock & construction industrial barrels and smashable crates (min_dist >= 4)
    ind_cands = [
        p
        for p, c in cells.items()
        if c["kind"] == "pavement" and c["lid"] in ("scrapyard_dirt", "quay", "pavement_construction")
    ]
    for pt in sorted(ind_cands, key=lambda p: (h(p[0], p[1], 721), p[1], p[0])):
        if len(placed_by_cat["ind"]) >= 56:
            break
        if h(pt[0], pt[1], 722) % 100 >= 32:
            continue
        if not can_place(pt, "ind", 4, min_any=2):
            continue
        kind = "barrel" if (h(pt[0], pt[1], 723) & 1) == 0 else "crate"
        emit_block(pt, "ind", kind)

    # 7. Parking lot vehicles (interior lot cells away from roads, min_dist >= 4)
    lot_cands = []
    for (x, y), c in cells.items():
        if c["kind"] != "pavement" or c["lid"] != "parking_lot":
            continue
        near_road = any(cells.get((x + dx, y + dy), {}).get("kind") == "road" for dx, dy in DIRS4)
        adj_lot = sum(1 for dx, dy in DIRS4 if cells.get((x + dx, y + dy), {}).get("lid") == "parking_lot")
        if not near_road and adj_lot >= 2:
            lot_cands.append((x, y))

    car_kinds = ("sedan", "taxi", "towncar", "muscle", "boxtruck", "superbike", "chopper")
    for pt in sorted(lot_cands, key=lambda p: (h(p[0], p[1], 731), p[1], p[0])):
        if len(placed_by_cat["parked"]) >= 28:
            break
        if h(pt[0], pt[1], 732) % 100 >= 30:
            continue
        if not can_place(pt, "parked", 4, min_any=3):
            continue
        kind = car_kinds[h(pt[0], pt[1], 733) % len(car_kinds)]
        remap = 0 if kind == "taxi" else (h(pt[0], pt[1], 734) % 12)
        rot = (h(pt[0], pt[1], 735) & 3) * 256
        emit_block(pt, "parked", kind, rotation=rot, remap=remap)

    out: list[str] = [BEGIN, ""]
    counts: dict[str, int] = {}
    for o in emitted:
        out += [
            "[[object]]",
            f"x = {o['x']}",
            f"y = {o['y']}",
            f"z = {o['z']}",
            f'kind = "{o["kind"]}"',
        ]
        if o.get("pixels"):
            out.append("pixels = true")
        if "remap" in o:
            out.append(f"remap = {o['remap']}")
        out.append(f"rotation = {o['rotation']}")
        out.append("")
        counts[o["kind"]] = counts.get(o["kind"], 0) + 1
    out.append(END)
    block = "\n".join(out) + "\n"

    new = text.rstrip("\n") + "\n\n" + block
    CITY.write_text(new)
    print(f"Generated {len(emitted)} startup objects (total {len(data.get('object', [])) + len(emitted)})")
    for k, v in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
