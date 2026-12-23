"""Validate Windy City map layout invariants, tile integrity, and spacing rules.

Rasterises campaigns/windy_city/src/map/city.toml (matching `ppc-tool pack`),
checks tiles/manifest.json + PNG dimensions, and verifies street, road, roof,
and generated startup-object invariants. Exits 0 on pass, 1 on any violation.

    python3 tools/windy_gen/validate_city.py
"""

from __future__ import annotations

import json
import sys
import tomllib
from collections import defaultdict, deque
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "campaigns" / "windy_city" / "src"
CITY = SRC / "map" / "city.toml"
TILES_DIR = SRC / "tiles"
MANIFEST_PATH = TILES_DIR / "manifest.json"
MISSIONS_DIR = SRC / "missions"

OBJ_BEGIN = "# >>> BEGIN generated street objects"
OBJ_END = "# <<< END generated street objects <<<"

DIRS = [((0, 1), 0), ((-1, 0), 1), ((0, -1), 2), ((1, 0), 3)]
CORNER_PAIRS = {
    frozenset({0, 3}): 0,
    frozenset({1, 0}): 1,
    frozenset({2, 1}): 2,
    frozenset({3, 2}): 3,
}
EXPECT_TRAFFIC = {0: "W", 1: "N", 2: "E", 3: "S"}
FWD = {"N": (0, -1), "E": (1, 0), "S": (0, 1), "W": (-1, 0)}
LEFT = {"N": (-1, 0), "E": (0, -1), "S": (1, 0), "W": (0, 1)}
OPP = {"N": "S", "S": "N", "E": "W", "W": "E"}

STREET_FURNITURE = {
    "kerb_hydrant", "hydrant",
    "pavement_busstop",
    "kerb_storm_grate", "storm_grate",
    "pavement_planter_long",
    "kerb_bench", "pavement_bench",
    "pavement_newsstand",
    "pavement_cafe",
    "pavement_construction",
    "cellar_hatch",
    "manhole",
}

ROAD_EDGE_CONTRACT: dict[str, tuple[str, str]] = {
    "road_lane": ("yellow", "curb"),
    "road_lane_patched": ("yellow", "curb"),
    "road_lane_manhole": ("yellow", "curb"),
    "road_lane_arrow": ("yellow", "curb"),
    "road_plate": ("yellow", "curb"),
    "road_crosswalk_stop": ("yellow", "curb"),
    "road_crosswalk_exit": ("yellow", "curb"),
    "road_crosswalk_mid": ("yellow", "curb"),
    "road_oneway_r": ("dashed", "curb"),
    "road_oneway_r_arrow": ("dashed", "curb"),
    "road_crosswalk_stop_r": ("dashed", "curb"),
    "road_crosswalk_exit_r": ("dashed", "curb"),
    "road_oneway_l": ("curb", "dashed"),
    "road_oneway_l_arrow": ("curb", "dashed"),
    "road_crosswalk_stop_l": ("curb", "dashed"),
    "road_crosswalk_exit_l": ("curb", "dashed"),
    "road_median_lane": ("double_yellow", "dashed"),
    "road_median_lane_arrow": ("double_yellow", "dashed"),
    "road_crosswalk_stop_med": ("double_yellow", "dashed"),
    "road_crosswalk_exit_med": ("double_yellow", "dashed"),
}

ROOF_PROPS = {
    "roof_watertank",
    "roof_billboard",
    "roof_satellite",
    "roof_chiller",
    "roof_stairhead",
    "roof_garden",
    "roof_ductwork",
    "roof_slate_dormer",
}


def obj_block(o: dict) -> tuple[int, int]:
    ox, oy = int(o["x"]), int(o["y"])
    if o.get("pixels") or ox >= 256 or oy >= 256:
        return (ox // 64, oy // 64)
    return (ox, oy)


def min_chebyshev_violations(pts: list[tuple[int, int]], min_dist: int) -> list[tuple[tuple[int, int], tuple[int, int], int]]:
    pset = set(pts)
    r = min_dist - 1
    bad = []
    for x, y in sorted(pts):
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                if (dx, dy) <= (0, 0):
                    continue
                nb = (x + dx, y + dy)
                if nb in pset:
                    bad.append(((x, y), nb, max(abs(dx), abs(dy))))
    return bad


def main() -> int:
    text = CITY.read_text()
    data = tomllib.loads(text)
    manifest = json.loads(MANIFEST_PATH.read_text())

    # Separate hand-authored vs generated startup objects
    if OBJ_BEGIN in text:
        pre_obj = text[: text.index(OBJ_BEGIN)]
        gen_obj_text = text[text.index(OBJ_BEGIN) : text.index(OBJ_END) + len(OBJ_END)]
        hand_objs = tomllib.loads(pre_obj).get("object", [])
        gen_objs = tomllib.loads(gen_obj_text).get("object", [])
    else:
        hand_objs = data.get("object", [])
        gen_objs = []

    failures: list[str] = []
    results: list[tuple[str, bool, str]] = []

    def record(name: str, ok: bool, detail: str) -> None:
        results.append((name, ok, detail))
        if not ok:
            failures.append(f"{name}: {detail}")

    # 1. Manifest & PNG integrity
    lid_map = {e["file"].removeprefix("lid_").removesuffix(".png"): e["file"] for e in manifest["lid"]}
    side_map = {e["file"].removeprefix("side_").removesuffix(".png"): e["file"] for e in manifest["side"]}
    side_alpha = {e["file"].removeprefix("side_").removesuffix(".png"): bool(e.get("has_alpha")) for e in manifest["side"]}
    bad_pngs = []
    for kind_list in (manifest["lid"], manifest["side"]):
        for entry in kind_list:
            p = TILES_DIR / entry["file"]
            if not p.is_file():
                bad_pngs.append(f"missing {entry['file']}")
            else:
                with Image.open(p) as im:
                    if im.size != (64, 64):
                        bad_pngs.append(f"{entry['file']} size={im.size}")

    missing_refs = []
    if data.get("base_fill") and data["base_fill"] not in side_map:
        missing_refs.append(f"base_fill={data['base_fill']}")
    for z in data["zone"]:
        if "lid" in z and z["lid"] not in lid_map:
            missing_refs.append(f"lid={z['lid']}")
        for sk in ("side", "ground_side", "top_side", "side_w", "side_e", "side_n", "side_s"):
            val = z.get(sk)
            if isinstance(val, list):
                for item in val:
                    if item and item not in side_map:
                        missing_refs.append(f"{sk}={item}")
            elif val and val not in side_map:
                missing_refs.append(f"{sk}={val}")
    for lp in data.get("el_loop", []):
        for lk in ("lid", "corner_lid", "platform_lid"):
            if lp.get(lk) and lp[lk] not in lid_map:
                missing_refs.append(f"el.{lk}={lp[lk]}")
        if lp.get("column_side") and lp["column_side"] not in side_map:
            missing_refs.append(f"el.column_side={lp['column_side']}")
    for v in data.get("vertical", []):
        vs = v.get("side", "")
        if vs not in side_map:
            missing_refs.append(f"vertical.side={vs}")
        elif not side_alpha.get(vs):
            missing_refs.append(f"vertical.side_no_alpha={vs}")

    record(
        "manifest_integrity",
        len(manifest["lid"]) <= 255 and len(manifest["side"]) <= 255 and not bad_pngs and not missing_refs,
        f"lids={len(manifest['lid'])}/255, sides={len(manifest['side'])}/255, bad_pngs={bad_pngs[:3]}, missing_refs={missing_refs[:3]}",
    )

    # Rasterise city.toml layer 3 + all_roads + keep_clear + lower-layer clobber check
    cells: dict[tuple[int, int], dict] = {}
    bldg_top: dict[tuple[int, int], dict] = {}
    all_roads: set[tuple[int, int, int]] = set()
    plain_corners: dict[tuple[int, int], int] = {}
    low_layer_cells: dict[tuple[int, int], tuple[int, str, int, int, str | None]] = {}
    sloped_cells: dict[tuple[int, int, int], tuple[int, int, str | None]] = {}
    low_clobbers: list[tuple[int, int, tuple, tuple]] = []

    for zi, z in enumerate(data["zone"]):
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        slope = z.get("slope", 0)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if slope != 0:
                    sloped_cells[(x, y, layer)] = (zi, slope, z.get("lid"))
                elif (x, y, layer) in sloped_cells:
                    prev_s = sloped_cells[(x, y, layer)]
                    if zi > prev_s[0]:
                        low_clobbers.append((x, y, prev_s, (zi, kind, layer, slope, z.get("lid"))))

                if kind != "water" and layer < 3:
                    low_layer_cells[(x, y)] = (zi, kind, layer, slope, z.get("lid"))
                elif layer >= 3 and (x, y) in low_layer_cells and zi > low_layer_cells[(x, y)][0]:
                    low_clobbers.append((x, y, low_layer_cells[(x, y)], (zi, kind, layer, z.get("lid"))))

                if kind == "road":
                    all_roads.add((x, y, layer))
                    if layer < 3:
                        cells.pop((x, y), None)
                        bldg_top.pop((x, y), None)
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
                        "lid": z.get("lid", "road_ns"),
                        "rot": z.get("lid_rotation", 0),
                        "dirs": dirs,
                        "slope": slope,
                        "traffic_hint": hint,
                    }
                    bldg_top.pop((x, y), None)
                elif kind in ("pavement", "alley"):
                    if layer < 3:
                        cells.pop((x, y), None)
                        bldg_top.pop((x, y), None)
                        continue
                    if layer == 3:
                        default_lid = "sidewalk" if kind == "pavement" else "alley_cobble"
                        cells[(x, y)] = {
                            "kind": kind,
                            "lid": z.get("lid", default_lid),
                            "rot": z.get("lid_rotation", 0),
                            "dirs": set(),
                            "slope": slope,
                            "ground": z.get("ground"),
                            "traffic_hint": z.get("traffic_hint", 0),
                        }
                        bldg_top.pop((x, y), None)
                elif kind == "water":
                    if layer <= 3:
                        cells[(x, y)] = {"kind": "water", "lid": "water", "rot": 0, "dirs": set(), "slope": 0}
                        bldg_top.pop((x, y), None)
                elif kind == "building":
                    floors = max(1, min(6 - layer, z.get("floors", 2)))
                    if layer <= 3 < layer + floors:
                        info = {
                            "kind": "building",
                            "lid": z.get("lid", "roof_tar_gravel"),
                            "rot": z.get("lid_rotation", 0),
                            "dirs": set(),
                            "slope": 0,
                            "layer": layer,
                            "floors": floors,
                            "side": z.get("side"),
                            "remap": z.get("remap", 0),
                        }
                        cells[(x, y)] = info
                        bldg_top[(x, y)] = info
                    elif layer <= 3:
                        cells.pop((x, y), None)
                        bldg_top.pop((x, y), None)

    # 2. Street prop minimum spacing (lids + physical smashable objects)
    spacing_rules = [
        ("busstops", ("pavement_busstop",), 12),
        ("storm_grates", ("kerb_storm_grate", "storm_grate"), 4),
        ("planters", ("pavement_planter_long",), 3),
        ("newsstands", ("pavement_newsstand",), 6),
        ("cafes", ("pavement_cafe",), 4),
        ("construction", ("pavement_construction",), 8),
        ("cellar_hatches", ("cellar_hatch",), 4),
        ("manholes", ("manhole",), 5),
        ("alley_dumpsters", ("alley_dumpster",), 3),
        ("alley_grates", ("alley_grate",), 3),
    ]
    for label, lids, min_d in spacing_rules:
        pts = [p for p, c in cells.items() if c["lid"] in lids]
        bad = min_chebyshev_violations(pts, min_d)
        record(f"spacing_{label}", not bad, f"count={len(pts)}, min_req={min_d}, violations={bad[:3]}")

    all_objs = data.get("object", [])
    hyd_pts = [obj_block(o) for o in all_objs if o.get("kind") == "hydrant"]
    hyd_bad = min_chebyshev_violations(hyd_pts, 6)
    leftover_hyd_lids = [p for p, c in cells.items() if c["lid"] in ("kerb_hydrant", "hydrant")]
    record(
        "spacing_hydrants",
        not hyd_bad and not leftover_hyd_lids and len(hyd_pts) >= 150,
        f"count={len(hyd_pts)}, min_req=6, leftover_lids={len(leftover_hyd_lids)}, violations={hyd_bad[:3]}",
    )

    bench_pts = [obj_block(o) for o in all_objs if o.get("kind") == "bench"]
    bench_bad = min_chebyshev_violations(bench_pts, 4)
    leftover_bench_lids = [p for p, c in cells.items() if c["lid"] in ("kerb_bench", "pavement_bench")]
    record(
        "spacing_benches",
        not bench_bad and not leftover_bench_lids and len(bench_pts) >= 60,
        f"count={len(bench_pts)}, min_req=4, leftover_lids={len(leftover_bench_lids)}, violations={bench_bad[:3]}",
    )

    # 3. Kerb & corner continuity
    corner_furniture = []
    bare_kerb_props = []
    bad_corner_tiles = []
    for (x, y), c in cells.items():
        if c["kind"] != "pavement" or c.get("ground") == "field":
            continue
        road_dirs = [r for (d, r) in DIRS if cells.get((x + d[0], y + d[1]), {}).get("kind") == "road"]
        if len(road_dirs) >= 2:
            if c["lid"] in STREET_FURNITURE:
                corner_furniture.append((x, y, c["lid"]))
            if len(road_dirs) == 2:
                expected_rot = CORNER_PAIRS.get(frozenset(road_dirs))
                if expected_rot is not None and c["lid"] in ("sidewalk", "kerb_gutter", "kerb_corner"):
                    if c["lid"] != "kerb_corner" or c["rot"] != expected_rot:
                        bad_corner_tiles.append((x, y, c["lid"], c["rot"], expected_rot))
        elif len(road_dirs) == 1:
            if c["lid"] in ("hydrant", "storm_grate", "pavement_bench"):
                bare_kerb_props.append((x, y, c["lid"]))

    record("no_corner_furniture", not corner_furniture, f"violations={corner_furniture[:5]}")
    record("no_bare_kerb_props", not bare_kerb_props, f"violations={bare_kerb_props[:5]}")
    record("corner_kerb_continuity", not bad_corner_tiles, f"violations={bad_corner_tiles[:5]}")

    # 4. Keep-clear & bus-stop rules
    keep_clear_anchors: set[tuple[int, int]] = set()
    for (x, y), c in cells.items():
        if c["lid"] in ("respray_bay", "bomb_bay", "export_bay"):
            keep_clear_anchors.add((x, y))
    for key in ("police_station", "hospital", "fire_station"):
        for entry in data.get(key, []):
            keep_clear_anchors.add((int(entry["x"]), int(entry["y"])))
    for loop in data.get("el_loop", []):
        for st in loop.get("stations", []):
            keep_clear_anchors.add((int(st["x"]), int(st["y"])))
    if MISSIONS_DIR.is_dir():
        for mpath in sorted(MISSIONS_DIR.glob("*.toml")):
            for decl in tomllib.loads(mpath.read_text()).get("decl", []):
                if decl.get("kind") in ("PHONE", "TRIGGER", "DOOR", "CAR", "CRANE", "SPRAY", "BOMBSHOP"):
                    pos = decl.get("pos")
                    if isinstance(pos, list) and len(pos) >= 2:
                        px, py = int(pos[0]), int(pos[1])
                        if px >= 256 or py >= 256:
                            px //= 64
                            py //= 64
                        keep_clear_anchors.add((px, py))
    keep_clear: set[tuple[int, int]] = set()
    for ax, ay in keep_clear_anchors:
        for dy in range(-2, 3):
            for dx in range(-2, 3):
                keep_clear.add((ax + dx, ay + dy))

    kc_violations = [(x, y, c["lid"]) for (x, y), c in cells.items() if (x, y) in keep_clear and c["lid"] in STREET_FURNITURE]
    record("keep_clear_furniture", not kc_violations, f"violations={kc_violations[:5]}")

    bus_bad = []
    for (x, y), c in cells.items():
        if c["lid"] != "pavement_busstop":
            continue
        if x >= 165:
            bus_bad.append((x, y, "LSD"))
            continue
        dvec = DIRS[c["rot"]][0]
        rc = cells.get((x + dvec[0], y + dvec[1]))
        if not rc or rc["kind"] != "road" or len(rc["dirs"]) != 1 or EXPECT_TRAFFIC[c["rot"]] not in rc["dirs"]:
            bus_bad.append((x, y, f"rot={c['rot']}, road={rc}"))
    record("busstop_rules", not bus_bad, f"violations={bus_bad[:5]}")

    # 5. Shadow consistency
    bad_shadows = [(x, y, c["rot"]) for (x, y), c in cells.items() if c["lid"] == "pavement_shadow_n" and c["rot"] in (1, 2)]
    record("shadow_consistency", not bad_shadows, f"violations={bad_shadows[:5]}")

    # 6. Road topology & edge continuity
    dangling_multi = []
    opposing_dirs = []
    lsd_cw = []
    stub_cw = []
    consec_cw = []
    edge_mismatches = []
    adj_arrows = []

    def is_int_box(c: dict | None) -> bool:
        return bool(c and c["kind"] == "road" and c["lid"] in ("road_intersection", "road_intersection_manhole"))

    for (x, y), c in cells.items():
        if c["kind"] != "road" or c["slope"] != 0:
            continue
        dirs = c["dirs"]
        if dirs == {"E", "W"} or dirs == {"N", "S"}:
            opposing_dirs.append((x, y, sorted(dirs)))
        if len(dirs) > 1:
            for d in dirs:
                fx, fy = FWD[d]
                nx, ny = x + fx, y + fy
                nc = cells.get((nx, ny))
                if not ((nc and nc["kind"] == "road") or any((nx, ny, lz) in all_roads for lz in (2, 4))):
                    dangling_multi.append((x, y, d, c["lid"]))
        if "crosswalk" in c["lid"]:
            if 166 <= x <= 178:
                lsd_cw.append((x, y, c["lid"]))
            if len(dirs) == 1:
                d = next(iter(dirs))
                fx, fy = FWD[d]
                if is_int_box(cells.get((x + fx, y + fy))) and is_int_box(cells.get((x - fx, y - fy))):
                    stub_cw.append((x, y, c["lid"]))
                fc = cells.get((x + fx, y + fy))
                if fc and fc["kind"] == "road" and "crosswalk" in fc["lid"] and d in fc["dirs"]:
                    consec_cw.append((x, y, d, c["lid"], fc["lid"]))

        if c["lid"] in ROAD_EDGE_CONTRACT and len(dirs) == 1:
            d = next(iter(dirs))
            fx, fy = FWD[d]
            lx, ly = LEFT[d]
            opp = OPP[d]
            lc = cells.get((x + lx, y + ly))
            rc = cells.get((x - lx, y - ly))
            ld = lc["dirs"] if lc and lc["kind"] == "road" else set()
            rd = rc["dirs"] if rc and rc["kind"] == "road" else set()
            le, re_ = ROAD_EDGE_CONTRACT[c["lid"]]

            # Check left seam
            if opp in ld:
                if le not in ("yellow", "double_yellow"):
                    edge_mismatches.append((x, y, c["lid"], "left_opp", le))
            elif d in ld:
                if le != "dashed":
                    edge_mismatches.append((x, y, c["lid"], "left_same", le))
            elif not is_int_box(lc):
                if le != "curb":
                    edge_mismatches.append((x, y, c["lid"], "left_nonroad", le))

            # Check right seam
            if d in rd:
                if re_ != "dashed":
                    edge_mismatches.append((x, y, c["lid"], "right_same", re_))
            elif not is_int_box(rc):
                if re_ != "curb":
                    edge_mismatches.append((x, y, c["lid"], "right_nonroad", re_))

            if "arrow" in c["lid"]:
                fc = cells.get((x + fx, y + fy))
                if fc and fc["kind"] == "road" and "arrow" in fc["lid"] and d in fc["dirs"]:
                    adj_arrows.append((x, y, d))

    # Connected intersection manholes (max 1 per box) and lit box cells
    int_mh_bad = []
    int_all = {p for p, c in cells.items() if is_int_box(c)}
    vis_int: set[tuple[int, int]] = set()
    lit_boxes: list[list[tuple[int, int]]] = []
    lit_box_cells: set[tuple[int, int]] = set()
    for start in sorted(int_all):
        if start in vis_int:
            continue
        box = []
        q = deque([start])
        vis_int.add(start)
        while q:
            cx, cy = q.popleft()
            box.append((cx, cy))
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nb = (cx + dx, cy + dy)
                if nb in int_all and nb not in vis_int:
                    vis_int.add(nb)
                    q.append(nb)
        mh_count = sum(1 for p in box if cells[p]["lid"] == "road_intersection_manhole")
        if mh_count > 1:
            int_mh_bad.append((start, mh_count))
        if any(bool(cells[p]["dirs"] & {"N", "S"}) and bool(cells[p]["dirs"] & {"E", "W"}) for p in box):
            if not any(166 <= p[0] <= 178 for p in box):
                lit_boxes.append(box)
                lit_box_cells.update(box)

    lane_mh_bad = min_chebyshev_violations([p for p, c in cells.items() if c["lid"] == "road_lane_manhole"], 4)
    plate_bad = min_chebyshev_violations([p for p, c in cells.items() if c["lid"] == "road_plate"], 6)

    # Traffic light hint checks
    lsd_hint_roads = []
    unanchored_hint_roads = []
    hinted_roads = set()
    for (x, y), c in cells.items():
        if c["kind"] == "road" and c.get("traffic_hint", 0) == 1:
            hinted_roads.add((x, y))
            if 166 <= x <= 178:
                lsd_hint_roads.append((x, y))
            if not any((x + dx, y + dy) in lit_box_cells for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1))):
                unanchored_hint_roads.append((x, y))

    lamp_count = 0
    for (x, y), c in cells.items():
        if c["kind"] == "pavement" and c.get("ground") in (None, "pavement") and c.get("traffic_hint", 0) == 1:
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                rc = cells.get((x + dx, y + dy))
                if rc and rc["kind"] == "road" and rc.get("traffic_hint", 0) == 1 and rc["dirs"]:
                    lamp_count += 1

    record("road_no_dangling_multidir", not dangling_multi, f"violations={dangling_multi[:5]}")
    record("road_no_opposing_dirs", not opposing_dirs, f"violations={opposing_dirs[:5]}")
    record("road_no_lsd_crosswalks", not lsd_cw, f"violations={lsd_cw[:5]}")
    record("road_no_stub_crosswalks", not stub_cw, f"violations={stub_cw[:5]}")
    record("road_no_consecutive_crosswalks", not consec_cw, f"violations={consec_cw[:5]}")
    record("road_edge_continuity", not edge_mismatches, f"violations={edge_mismatches[:5]}")
    record(
        "traffic_lights_valid",
        len(lit_boxes) >= 100 and lamp_count >= 500 and not lsd_hint_roads and not unanchored_hint_roads,
        f"lit_boxes={len(lit_boxes)}, lamps={lamp_count}, lsd_hints={lsd_hint_roads[:3]}, unanchored={unanchored_hint_roads[:3]}",
    )
    record("road_no_adj_arrows", not adj_arrows, f"violations={adj_arrows[:5]}")
    record("road_int_manhole_max1", not int_mh_bad, f"violations={int_mh_bad[:5]}")
    record("road_lane_manhole_spacing", not lane_mh_bad, f"violations={lane_mh_bad[:3]}")
    record("road_plate_spacing", not plate_bad, f"violations={plate_bad[:3]}")

    # 7. Roof invariants
    roof_adj_bad = []
    for rp in ROOF_PROPS:
        pts = {p for p, c in bldg_top.items() if c["lid"] == rp}
        for x, y in sorted(pts):
            if (x + 1, y) in pts or (x, y + 1) in pts:
                roof_adj_bad.append((rp, x, y))

    # Max 1 roof_watertank per connected building footprint
    vis_b: set[tuple[int, int]] = set()
    wt_fp_bad = []
    for start in sorted(bldg_top):
        if start in vis_b:
            continue
        sig = (bldg_top[start]["layer"], bldg_top[start]["floors"], bldg_top[start]["side"], bldg_top[start]["remap"])
        comp = []
        q = deque([start])
        vis_b.add(start)
        while q:
            cx, cy = q.popleft()
            comp.append((cx, cy))
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nb = (cx + dx, cy + dy)
                if nb in bldg_top and nb not in vis_b:
                    nb_sig = (bldg_top[nb]["layer"], bldg_top[nb]["floors"], bldg_top[nb]["side"], bldg_top[nb]["remap"])
                    if nb_sig == sig:
                        vis_b.add(nb)
                        q.append(nb)
        wt_cnt = sum(1 for p in comp if bldg_top[p]["lid"] == "roof_watertank")
        if wt_cnt > 1:
            wt_fp_bad.append((start, wt_cnt))

    record("roof_no_adj_props", not roof_adj_bad, f"violations={roof_adj_bad[:5]}")
    record("roof_watertank_max1_per_footprint", not wt_fp_bad, f"violations={wt_fp_bad[:5]}")

    # 8. Generated object safety & smashable prop presence
    hand_pts = {obj_block(o) for o in hand_objs}
    obj_bad = []
    gen_counts: dict[str, int] = defaultdict(int)
    for o in gen_objs:
        pt = obj_block(o)
        c = cells.get(pt)
        if not c or c["kind"] in ("road", "building", "water") or c["slope"] != 0:
            obj_bad.append((pt, o["kind"], c["kind"] if c else None))
        elif pt in keep_clear or pt in hand_pts:
            obj_bad.append((pt, o["kind"], "keep_clear_or_overlap"))
        gen_counts[str(o["kind"])] += 1
    for req_kind in ("bench", "hydrant", "crate", "trashcan", "trashcan_lid", "barrel"):
        if gen_counts[req_kind] == 0:
            obj_bad.append(("missing_kind", req_kind))
    record("generated_objects_safe", not obj_bad, f"gen={len(gen_objs)}, counts={dict(sorted(gen_counts.items()))}, violations={obj_bad[:5]}")

    # 9. Vertical props (railings, fences, guardrails, posts)
    vert_bad = []
    vert_seen: set[tuple[int, int, int, str]] = set()
    vert_counts: dict[str, int] = defaultdict(int)
    edge_off = {"W": (0, 0, "W"), "w": (0, 0, "W"), "E": (1, 0, "W"), "e": (1, 0, "W"), "N": (0, 0, "N"), "n": (0, 0, "N"), "S": (0, 1, "N"), "s": (0, 1, "N")}
    for v in data.get("vertical", []):
        vz = int(v.get("z", 3))
        edge_info = edge_off.get(v["edge"])
        if not edge_info:
            vert_bad.append(("bad_edge", v))
            continue
        ox, oy, c_edge = edge_info
        for y in range(int(v["y0"]), int(v["y1"]) + 1):
            for x in range(int(v["x0"]), int(v["x1"]) + 1):
                tx, ty = x + ox, y + oy
                key = (tx, ty, vz, c_edge)
                if key in vert_seen:
                    vert_bad.append(("dup_edge", key))
                vert_seen.add(key)
                if vz == 3:
                    tc = cells.get((tx, ty))
                    if tc and (tc["kind"] == "building" or tc["slope"] != 0):
                        vert_bad.append(("bad_target", key, tc["kind"], tc["slope"]))
                vert_counts[v["side"]] += 1

    gantry_poles = vert_counts.get("traffic_arm_pole_l", 0) + vert_counts.get("traffic_arm_pole_r", 0)
    gantry_tips = vert_counts.get("traffic_arm_tip_l", 0) + vert_counts.get("traffic_arm_tip_r", 0)
    vert_ok = (
        not vert_bad
        and gantry_poles >= 400
        and gantry_tips >= 400
        and vert_counts.get("bridge_railing", 0) >= 100
        and vert_counts.get("river_railing", 0) >= 200
        and vert_counts.get("streetlight_post", 0) >= 100
    )
    record(
        "vertical_props_valid",
        vert_ok,
        f"counts={dict(sorted(vert_counts.items()))}, violations={vert_bad[:5]}",
    )
    record(
        "lower_layers_unclobbered",
        not low_clobbers,
        f"lower_cells={len(low_layer_cells)}, sloped_cells={len(sloped_cells)}, violations={low_clobbers[:5]}",
    )

    print(f"{'CHECK':34s} | {'STATUS':6s} | DETAIL")
    print("-" * 92)
    for name, ok, detail in results:
        print(f"{name:34s} | {'PASS' if ok else 'FAIL':6s} | {detail}")

    if failures:
        print(f"\nFAILED {len(failures)} check(s).")
        return 1
    print(f"\nALL {len(results)} CHECKS PASSED.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
