"""Scatter constrained street-dressing lid tiles over the Windy City map.

Rasterises campaigns/windy_city/src/map/city.toml (plus mission coordinates
from campaigns/windy_city/src/missions/*.toml), then applies ordered constraint
passes between the BEGIN/END markers:
  1. Continuous kerbs and rounded 90-degree outer corner curbs (`kerb_corner`)
  2. Deterministic NW-sun cast building shadows (`pavement_shadow_n`, `pavement_shadow_nw`)
  3. Priority-ordered, keep-clear-aware, Poisson-spaced street furniture using
     kerb-integrated tiles (`pavement_busstop`, `kerb_hydrant`, `kerb_storm_grate`,
     `pavement_planter_long`, `kerb_bench`) and facade-aware sidewalk props
     (`pavement_cafe`, `pavement_newsstand`, `pavement_construction`,
     `cellar_hatch`, `manhole`), weighted by `[[district]]` profiles.

Only plain sidewalk/alley/grass cells are touched, so hand-placed parks,
plazas, trees, and service bays survive untouched.

    python3 tools/windy_gen/scatter_street_decor.py
"""

from __future__ import annotations

import sys
import tomllib
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "campaigns" / "windy_city" / "src"
CITY = SRC / "map" / "city.toml"
MISSIONS_DIR = SRC / "missions"
BEGIN = "# >>> BEGIN generated street decor (tools/windy_gen/scatter_street_decor.py) >>>"
END = "# <<< END generated street decor <<<"

# Neighbour offsets and the lid rotation that turns an edge-at-south tile to face them.
# Texture bottom -> south for 0, west for 1, north for 2, east for 3.
DIRS = [((0, 1), 0), ((-1, 0), 1), ((0, -1), 2), ((1, 0), 3)]
CORNER_PAIRS = {
    frozenset({0, 3}): 0,  # road South & East
    frozenset({1, 0}): 1,  # road West & South
    frozenset({2, 1}): 2,  # road North & West
    frozenset({3, 2}): 3,  # road East & North
}
# Right-hand traffic lane direction adjacent to a kerb facing road side `kerb_rot`.
EXPECT_TRAFFIC = {0: "W", 1: "N", 2: "E", 3: "S"}

COMMERCIAL_SIDES = {
    "storefront_hotdog",
    "storefront_pizza",
    "storefront_pawn",
    "storefront_taqueria",
    "storefront_chinatown",
    "storefront_records",
    "storefront_liquor",
    "wabash_diner",
    "blues_club",
    "dept_store",
    "dept_store_clock",
    "theatre_marquee",
    "theatre_sign",
    "loop_limestone",
    "loop_granite",
    "chicago_window",
    "wrigley_terracotta",
    "wrigley_clock",
    "mart_artdeco",
    "beaux_arts",
    "colonnade_marble",
    "carbide",
    "cbot_deco",
    "post_office",
    "monadnock",
    "dearborn_station",
}
INDUSTRIAL_SIDES = {
    "loading_dock",
    "warehouse_loft",
    "scrapyard_fence",
    "alley_brick",
    "pilsen_viaduct",
}
BRICK_DISTRICTS = {"Chicago Loop", "Adams & Wabash", "River North / Mart", "Near North / Rush"}

# Per-district probability weights (per-mille, out of 1000)
DEFAULT_PROFILE = {
    "busstop": 65,
    "hydrant": 180,
    "grate": 220,
    "planter": 55,
    "bench": 40,
    "cafe": 130,
    "newsstand": 95,
    "construction": 22,
    "cellar": 45,
    "manhole": 45,
    "leaves": 80,
    "cracked": 150,
    "alley_dumpster": 90,
    "alley_grate": 80,
    "alley_puddles": 140,
}

DISTRICT_PROFILES: dict[str, dict[str, int]] = {
    "Chicago Loop": {
        "busstop": 90, "hydrant": 220, "grate": 260, "planter": 80, "bench": 35,
        "cafe": 160, "newsstand": 150, "construction": 30, "cellar": 45, "manhole": 60,
        "leaves": 35, "cracked": 65, "alley_dumpster": 95, "alley_grate": 95, "alley_puddles": 150,
    },
    "Adams & Wabash": {
        "busstop": 100, "hydrant": 220, "grate": 260, "planter": 90, "bench": 40,
        "cafe": 180, "newsstand": 170, "construction": 30, "cellar": 40, "manhole": 60,
        "leaves": 35, "cracked": 55, "alley_dumpster": 95, "alley_grate": 95, "alley_puddles": 150,
    },
    "River North / Mart": {
        "busstop": 85, "hydrant": 200, "grate": 240, "planter": 85, "bench": 45,
        "cafe": 190, "newsstand": 120, "construction": 25, "cellar": 55, "manhole": 55,
        "leaves": 55, "cracked": 80, "alley_dumpster": 95, "alley_grate": 90, "alley_puddles": 150,
    },
    "Near North / Rush": {
        "busstop": 75, "hydrant": 180, "grate": 220, "planter": 120, "bench": 70,
        "cafe": 260, "newsstand": 110, "construction": 18, "cellar": 35, "manhole": 40,
        "leaves": 95, "cracked": 60, "alley_dumpster": 70, "alley_grate": 75, "alley_puddles": 110,
    },
    "Lake Shore Drive": {
        "busstop": 0, "hydrant": 0, "grate": 140, "planter": 60, "bench": 85,
        "cafe": 0, "newsstand": 0, "construction": 10, "cellar": 0, "manhole": 25,
        "leaves": 140, "cracked": 70, "alley_dumpster": 40, "alley_grate": 60, "alley_puddles": 90,
    },
    "Western Scrapyard": {
        "busstop": 0, "hydrant": 120, "grate": 160, "planter": 0, "bench": 0,
        "cafe": 0, "newsstand": 0, "construction": 45, "cellar": 70, "manhole": 55,
        "leaves": 60, "cracked": 280, "alley_dumpster": 140, "alley_grate": 100, "alley_puddles": 200,
    },
    "West Loop / Fulton": {
        "busstop": 50, "hydrant": 170, "grate": 210, "planter": 25, "bench": 20,
        "cafe": 20, "newsstand": 20, "construction": 35, "cellar": 75, "manhole": 55,
        "leaves": 75, "cracked": 220, "alley_dumpster": 120, "alley_grate": 95, "alley_puddles": 170,
    },
    "Pilsen / Chinatown": {
        "busstop": 65, "hydrant": 175, "grate": 210, "planter": 45, "bench": 35,
        "cafe": 65, "newsstand": 35, "construction": 25, "cellar": 60, "manhole": 45,
        "leaves": 85, "cracked": 180, "alley_dumpster": 110, "alley_grate": 85, "alley_puddles": 160,
    },
    "Bronzeville": {
        "busstop": 70, "hydrant": 180, "grate": 220, "planter": 55, "bench": 45,
        "cafe": 55, "newsstand": 35, "construction": 22, "cellar": 45, "manhole": 45,
        "leaves": 95, "cracked": 145, "alley_dumpster": 90, "alley_grate": 80, "alley_puddles": 140,
    },
}


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def rasterise(zones: list[dict]) -> dict[tuple[int, int], dict]:
    cells: dict[tuple[int, int], dict] = {}
    for z in zones:
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if kind in ("pavement", "alley"):
                    if layer < 3:
                        cells.pop((x, y), None)
                        continue
                    if layer > 3:
                        continue
                    default_lid = "sidewalk" if kind == "pavement" else "alley_cobble"
                    lid = z.get("lid", default_lid)
                    clean_attrs = (
                        z.get("layer") in (None, 3)
                        and not z.get("slope")
                        and not z.get("side")
                        and not z.get("remap")
                        and not z.get("lid_rotation")
                    )
                    plain = clean_attrs and lid == default_lid
                    plain_grass = clean_attrs and kind == "pavement" and lid == "grass"
                    cells[(x, y)] = {
                        "kind": kind,
                        "plain": plain,
                        "plain_grass": plain_grass,
                        "ground": z.get("ground"),
                        "lid": lid,
                        "orig_rot": z.get("lid_rotation", 0),
                        "orig_remap": z.get("remap", 0),
                        "orig_slope": z.get("slope", 0),
                        "orig_side": z.get("side"),
                        "layer": z.get("layer"),
                    }
                elif kind == "road":
                    if layer < 3:
                        cells.pop((x, y), None)
                        continue
                    if layer != 3:
                        continue
                    prev = cells.get((x, y))
                    dirs = set(z.get("dirs", []))
                    prev_hint = prev.get("traffic_hint", 0) if prev and prev["kind"] == "road" and z.get("merge_dirs", True) else 0
                    if prev and prev["kind"] == "road" and z.get("merge_dirs", True):
                        dirs |= prev["dirs"]
                    hint = z.get("traffic_hint", 0) or prev_hint
                    cells[(x, y)] = {
                        "kind": "road",
                        "plain": False,
                        "plain_grass": False,
                        "dirs": dirs,
                        "slope": z.get("slope", 0),
                        "lid": z.get("lid", "road_ns"),
                        "traffic_hint": hint,
                    }
                elif kind == "water":
                    if layer <= 3:
                        cells[(x, y)] = {"kind": "water", "plain": False, "plain_grass": False}
                elif kind == "building":
                    floors = max(1, min(6 - layer, z.get("floors", 2)))
                    if layer <= 3 < layer + floors:
                        cells[(x, y)] = {
                            "kind": "building",
                            "plain": False,
                            "plain_grass": False,
                            "floors": floors,
                            "side": z.get("ground_side") or z.get("side") or "",
                        }
                    elif layer <= 3:
                        cells.pop((x, y), None)
    return cells


def collect_keep_clear(data: dict, cells: dict[tuple[int, int], dict]) -> set[tuple[int, int]]:
    anchors: set[tuple[int, int]] = set()
    for (x, y), c in cells.items():
        if c.get("lid") in ("respray_bay", "bomb_bay", "export_bay"):
            anchors.add((x, y))
    for key in ("police_station", "hospital", "fire_station"):
        for entry in data.get(key, []):
            anchors.add((int(entry["x"]), int(entry["y"])))
    for loop in data.get("el_loop", []):
        for st in loop.get("stations", []):
            anchors.add((int(st["x"]), int(st["y"])))

    if MISSIONS_DIR.is_dir():
        for mpath in sorted(MISSIONS_DIR.glob("*.toml")):
            mdata = tomllib.loads(mpath.read_text())
            for decl in mdata.get("decl", []):
                if decl.get("kind") in ("PHONE", "TRIGGER", "DOOR", "CAR", "CRANE", "SPRAY", "BOMBSHOP"):
                    pos = decl.get("pos")
                    if isinstance(pos, list) and len(pos) >= 2:
                        px, py = int(pos[0]), int(pos[1])
                        if px >= 256 or py >= 256:
                            px //= 64
                            py //= 64
                        anchors.add((px, py))

    keep_clear: set[tuple[int, int]] = set()
    for ax, ay in anchors:
        for dy in range(-2, 3):
            for dx in range(-2, 3):
                keep_clear.add((ax + dx, ay + dy))
    return keep_clear


def district_lookup(districts: list[dict]):
    def at(x: int, y: int) -> str:
        for d in districts:
            if d["x"] <= x < d["x"] + d["w"] and d["y"] <= y < d["y"] + d["h"]:
                return d["name"]
        return "Chicago Loop"

    return at


def within_dist(pt: tuple[int, int], pool: set[tuple[int, int]], radius: int) -> bool:
    if radius <= 0 or not pool:
        return False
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
    zones = data["zone"]
    cells = rasterise(zones)
    keep_clear = collect_keep_clear(data, cells)
    dist_at = district_lookup(data.get("district", []))

    def at(x: int, y: int) -> dict:
        return cells.get((x, y), {"kind": "building", "floors": 2, "side": ""})

    picks: dict[tuple[int, int], tuple[str, int, str, str | None, int, int, str | None]] = {}

    def set_pick(x: int, y: int, lid: str, rot: int, traffic_hint: int = 0) -> None:
        c = cells[(x, y)]
        picks[(x, y)] = (lid, rot, c["kind"], c.get("ground"), 0, traffic_hint, None)

    # Pass 1: Classify sidewalk corners & single-road kerb edges
    corner_cells: set[tuple[int, int]] = set()
    kerb_rot_map: dict[tuple[int, int], int] = {}
    plain_sidewalk: set[tuple[int, int]] = set()
    plain_alley: list[tuple[int, int]] = []
    plain_grass: list[tuple[int, int]] = []

    for (x, y), c in cells.items():
        if c["kind"] == "alley" and c["plain"]:
            plain_alley.append((x, y))
            continue
        if c["kind"] == "pavement" and c["plain_grass"]:
            plain_grass.append((x, y))
            continue
        if c["kind"] != "pavement" or not c["plain"] or c.get("ground") == "field":
            continue
        plain_sidewalk.add((x, y))
        road_dirs = [r for (d, r) in DIRS if at(x + d[0], y + d[1])["kind"] == "road"]
        if len(road_dirs) >= 2:
            corner_cells.add((x, y))
            if len(road_dirs) == 2:
                crot = CORNER_PAIRS.get(frozenset(road_dirs))
                if crot is not None:
                    set_pick(x, y, "kerb_corner", crot)
        elif len(road_dirs) == 1:
            kerb_rot_map[(x, y)] = road_dirs[0]
            set_pick(x, y, "kerb_gutter", road_dirs[0])

    # Precompute cells adjacent to corners (so bus stops stay back from corners)
    near_corner: set[tuple[int, int]] = set()
    for cx, cy in corner_cells:
        for dy in (-1, 0, 1):
            for dx in (-1, 0, 1):
                near_corner.add((cx + dx, cy + dy))

    near_corner_2: set[tuple[int, int]] = set()
    for cx, cy in corner_cells:
        for dy in range(-2, 3):
            for dx in range(-2, 3):
                near_corner_2.add((cx + dx, cy + dy))

    # Pass 2: Deterministic NW-sun cast building shadows on non-kerb, non-corner sidewalk cells
    shadowed: set[tuple[int, int]] = set()
    for x, y in plain_sidewalk:
        if (x, y) in corner_cells or (x, y) in kerb_rot_map:
            continue
        bn = at(x, y - 1)
        bw = at(x - 1, y)
        has_n = bn["kind"] == "building" and bn.get("floors", 2) >= 2
        has_w = bw["kind"] == "building" and bw.get("floors", 2) >= 2
        if has_n and has_w:
            set_pick(x, y, "pavement_shadow_nw", 0)
            shadowed.add((x, y))
        elif has_n:
            set_pick(x, y, "pavement_shadow_n", 0)
            shadowed.add((x, y))
        elif has_w:
            set_pick(x, y, "pavement_shadow_n", 3)
            shadowed.add((x, y))

    # Pass 3: Priority-ordered Poisson-disk prop placement
    placed_by_group: dict[str, set[tuple[int, int]]] = defaultdict(set)
    all_furniture: set[tuple[int, int]] = set()

    def place_spaced(
        candidates: list[tuple[int, int, int]],  # (tier, x, y)
        lid: str,
        group: str,
        min_same: int,
        min_other: int,
        seed: int,
        weight_key: str,
        rot_fn,
    ) -> None:
        ordered = sorted(candidates, key=lambda item: (item[0], h(item[1], item[2], seed), item[2], item[1]))
        pool = placed_by_group[group]
        for _tier, x, y in ordered:
            if (x, y) in keep_clear or (x, y) in all_furniture:
                continue
            prof = DISTRICT_PROFILES.get(dist_at(x, y), DEFAULT_PROFILE)
            w = prof.get(weight_key, DEFAULT_PROFILE.get(weight_key, 0))
            if w <= 0 or h(x, y, seed + 100) % 1000 >= w:
                continue
            if within_dist((x, y), pool, min_same):
                continue
            if within_dist((x, y), all_furniture, min_other):
                continue
            rot = rot_fn(x, y)
            set_pick(x, y, lid, rot)
            pool.add((x, y))
            all_furniture.add((x, y))

    # 3a. Kerb-row props
    kerb_pts = sorted(kerb_rot_map)
    bus_cands: list[tuple[int, int, int]] = []
    hyd_cands: list[tuple[int, int, int]] = []
    grate_cands: list[tuple[int, int, int]] = []
    planter_cands: list[tuple[int, int, int]] = []
    bench_cands: list[tuple[int, int, int]] = []

    for x, y in kerb_pts:
        krot = kerb_rot_map[(x, y)]
        dvec = DIRS[krot][0]
        rc = at(x + dvec[0], y + dvec[1])
        near_bldg = any(at(x + d[0], y + d[1])["kind"] == "building" for d, _ in DIRS)

        # Bus stop: not on LSD, not adjacent to corner, right-hand traffic lane only, non-bridge/ramp
        if (
            x < 165
            and (x, y) not in near_corner
            and rc.get("kind") == "road"
            and rc.get("slope", 0) == 0
            and rc.get("lid") not in ("bridge_grate", "lower_wacker_road", "lsd_scurve")
            and len(rc.get("dirs", set())) == 1
            and EXPECT_TRAFFIC[krot] in rc.get("dirs", set())
        ):
            bus_cands.append((0, x, y))

        if x < 165:
            tier = 0 if (x, y) in near_corner_2 else 1
            hyd_cands.append((tier, x, y))

        is_cw = "crosswalk" in rc.get("lid", "")
        grate_tier = 0 if ((x, y) in near_corner_2 or is_cw) else 1
        grate_cands.append((grate_tier, x, y))

        planter_cands.append((0, x, y))
        if not near_bldg:
            bench_cands.append((0, x, y))

    place_spaced(bus_cands, "pavement_busstop", "busstop", 15, 2, 241, "busstop", lambda x, y: kerb_rot_map[(x, y)])
    place_spaced(grate_cands, "kerb_storm_grate", "grate", 5, 2, 221, "grate", lambda x, y: kerb_rot_map[(x, y)])
    place_spaced(planter_cands, "pavement_planter_long", "planter", 4, 2, 251, "planter", lambda x, y: kerb_rot_map[(x, y)])

    # 3b. Facade-adjacent & interior sidewalk props (non-kerb, non-corner, non-shadowed)
    interior_eligible = sorted(
        p for p in plain_sidewalk if p not in corner_cells and p not in kerb_rot_map and p not in shadowed
    )
    cafe_cands: list[tuple[int, int, int]] = []
    news_cands: list[tuple[int, int, int]] = []
    constr_cands: list[tuple[int, int, int]] = []
    cellar_cands: list[tuple[int, int, int]] = []
    manhole_cands: list[tuple[int, int, int]] = []
    bldg_adj_sides: dict[tuple[int, int], set[str]] = {}

    for x, y in interior_eligible:
        adj_sides = {
            at(x + d[0], y + d[1]).get("side", "")
            for d, _ in DIRS
            if at(x + d[0], y + d[1])["kind"] == "building"
        }
        bldg_adj_sides[(x, y)] = adj_sides
        if adj_sides & COMMERCIAL_SIDES:
            cafe_cands.append((0, x, y))
            news_cands.append((0, x, y))
        if adj_sides:
            cellar_cands.append((0, x, y))
        else:
            manhole_cands.append((0, x, y))
        constr_cands.append((0, x, y))

    place_spaced(cafe_cands, "pavement_cafe", "cafe", 5, 2, 361, "cafe", lambda _x, _y: 0)
    place_spaced(news_cands, "pavement_newsstand", "newsstand", 8, 2, 331, "newsstand", lambda _x, _y: 0)
    place_spaced(constr_cands, "pavement_construction", "construction", 10, 3, 371, "construction", lambda _x, _y: 0)
    place_spaced(cellar_cands, "cellar_hatch", "cellar", 5, 2, 321, "cellar", lambda _x, _y: 0)
    place_spaced(manhole_cands, "manhole", "manhole", 6, 2, 411, "manhole", lambda _x, _y: 0)

    # 3c. Remaining plain sidewalk surface texture (brick pavers & weathering)
    for x, y in interior_eligible:
        if (x, y) in all_furniture:
            continue
        dname = dist_at(x, y)
        adj_sides = bldg_adj_sides[(x, y)]
        if adj_sides and dname in BRICK_DISTRICTS and not (adj_sides & INDUSTRIAL_SIDES):
            set_pick(x, y, "pavement_brick_herringbone", 0)
            continue
        prof = DISTRICT_PROFILES.get(dname, DEFAULT_PROFILE)
        if h(x, y, 421) % 1000 < prof["leaves"]:
            set_pick(x, y, "pavement_leaves", h(x, y, 422) & 3)
        elif h(x, y, 441) % 1000 < prof["cracked"]:
            set_pick(x, y, "pavement_cracked", h(x, y, 442) & 3)

    # 3d. Alley props
    alley_cands = [(0, x, y) for x, y in sorted(plain_alley)]
    place_spaced(alley_cands, "alley_dumpster", "alley_dumpster", 4, 2, 511, "alley_dumpster", lambda _x, _y: 0)
    place_spaced(alley_cands, "alley_grate", "alley_grate", 4, 2, 521, "alley_grate", lambda _x, _y: 0)
    for x, y in plain_alley:
        if (x, y) in all_furniture:
            continue
        prof = DISTRICT_PROFILES.get(dist_at(x, y), DEFAULT_PROFILE)
        if h(x, y, 531) % 1000 < prof["alley_puddles"]:
            set_pick(x, y, "alley_puddles", 0)

    # 3e. Park grass props (`plain_grass`)
    grass_picnic_pool: set[tuple[int, int]] = set()
    flowerbed_pool: set[tuple[int, int]] = set()
    for x, y in sorted(plain_grass, key=lambda p: (h(p[0], p[1], 601), p[1], p[0])):
        if (x, y) in keep_clear:
            continue
        r = h(x, y, 602) % 1000
        rot = h(x, y, 603) & 3
        if r < 30 and not within_dist((x, y), grass_picnic_pool, 4) and not within_dist((x, y), flowerbed_pool, 2):
            set_pick(x, y, "grass_picnic", rot)
            grass_picnic_pool.add((x, y))
        elif 30 <= r < 50 and not within_dist((x, y), flowerbed_pool, 4) and not within_dist((x, y), grass_picnic_pool, 2):
            set_pick(x, y, "flowerbed", 0)
            flowerbed_pool.add((x, y))
        elif 50 <= r < 185:
            set_pick(x, y, "grass_flowers", rot)
        elif 185 <= r < 275:
            set_pick(x, y, "grass_trees", rot)

    # Pass 4: Mark traffic_hint = 1 on every flat layer-3 pavement cell orthogonally
    # adjacent to a traffic_hint == 1 road stop-line block (for traffic-light lamps).
    hinted_pavements = 0
    for (x, y), c in cells.items():
        if c["kind"] != "pavement":
            continue
        if c.get("ground") not in (None, "pavement") or c.get("orig_slope", 0) != 0:
            continue
        if c.get("layer") not in (None, 3):
            continue
        adj_hint_road = any(
            at(x + d[0], y + d[1]).get("kind") == "road"
            and at(x + d[0], y + d[1]).get("traffic_hint", 0) == 1
            for d, _ in DIRS
        )
        if not adj_hint_road:
            continue
        hinted_pavements += 1
        if (x, y) in picks:
            lid, rot, kind, ground, remap, _th, side = picks[(x, y)]
            picks[(x, y)] = (lid, rot, kind, ground, remap, 1, side)
        else:
            picks[(x, y)] = (
                c["lid"],
                c.get("orig_rot", 0),
                "pavement",
                c.get("ground"),
                c.get("orig_remap", 0),
                1,
                c.get("orig_side"),
            )

    # Emit horizontal runs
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
            lid, rot, kind, ground, remap, traffic_hint, side = p
            out += [
                "[[zone]]",
                f'kind = "{kind}"',
                f"x0 = {x}",
                f"y0 = {y}",
                f"x1 = {x1}",
                f"y1 = {y}",
                f'lid = "{lid}"',
            ]
            if ground is not None:
                out.append(f'ground = "{ground}"')
            if rot:
                out.append(f"lid_rotation = {rot}")
            if side is not None:
                out.append(f'side = "{side}"')
            if remap:
                out.append(f"remap = {remap}")
            if traffic_hint:
                out.append(f"traffic_hint = {traffic_hint}")
            out.append("")
            runs += 1
            counts[lid] = counts.get(lid, 0) + (x1 - x + 1)
            x = x1 + 1
    out.append(END)
    block = "\n".join(out) + "\n"

    lines = text.split("\n")
    ins = next((i for i, ln in enumerate(lines) if ln.startswith("# >>> BEGIN generated vertical props")), None)
    if ins is None:
        last_zone = max(i for i, l in enumerate(lines) if l == "[[zone]]")
        ins = next(
            (i for i in range(last_zone + 1, len(lines)) if lines[i].startswith("[[") and lines[i] != "[[zone]]"),
            len(lines),
        )
        while ins > last_zone and lines[ins - 1].startswith("#") and not lines[ins - 1].startswith("# <<<"):
            ins -= 1
    new = "\n".join(lines[:ins]).rstrip("\n") + "\n\n" + block + "\n" + "\n".join(lines[ins:])
    CITY.write_text(new)
    print(f"{runs} zones, {sum(counts.values())} cells ({hinted_pavements} traffic-light corner pavements)")
    for k, v in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
