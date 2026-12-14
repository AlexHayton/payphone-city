"""Place vertical alpha-cutout railings, fences, guardrails, and street posts.

Rasterises campaigns/windy_city/src/map/city.toml (matching `ppc-tool`'s
layer clearing and road merging) and emits `[[vertical]]` flat-face entries
between BEGIN/END markers right before `[[el_loop]]`:
  1. `traffic_arm_pole_{l,r}` / `traffic_arm_tip_{l,r}`: cantilever mast-arm
     signal gantries spanning across road approaches from corner poles
  2. `bridge_railing`:   Chicago River bascule bridge edges (`bridge_grate` | `water`)
  3. `wacker_guardrail`: Lower Wacker open-air trench rims (`z=3` | sunken `z=1`, clear of ramps)
  4. `river_railing`:    Riverwalk & seawall edges (paved | `water`, excluding beaches/quay)
  5. `chainlink_fence`:  rail cuts & scrapyard perimeters (`rail_tracks`/`scrapyard_dirt` | `pavement`)
  6. `park_railing`:     Grant/Lincoln Park lawn edges against sidewalks/roads
  7. `streetlight_post`: rhythmic boulevard lamp posts along `kerb_gutter` edges

    python3 tools/windy_gen/scatter_verticals.py
"""

from __future__ import annotations

import json
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "campaigns" / "windy_city" / "src"
CITY = SRC / "map" / "city.toml"
MISSIONS_DIR = SRC / "missions"
BEGIN = "# >>> BEGIN generated vertical props (tools/windy_gen/scatter_verticals.py) >>>"
END = "# <<< END generated vertical props <<<"

WATER_OPEN_LIDS = {"beach_sand", "beach_umbrellas", "beach_surf", "quay", "export_bay", "bridge_grate"}
PARK_LAWN_LIDS = {"grass", "grass_trees", "grass_flowers", "grass_picnic", "flowerbed", "tree_canopy"}
PARK_OPEN_LIDS = {"park_path", "boardwalk", "beach_sand", "beach_umbrellas", "beach_surf", "plaza_brick"}


def rasterise(zones: list[dict]) -> tuple[dict[tuple[int, int], dict], set[tuple[int, int]], set[tuple[int, int]]]:
    cells_z3: dict[tuple[int, int], dict] = {}
    lower_wacker: set[tuple[int, int]] = set()
    sloped_any: set[tuple[int, int]] = set()

    for z in zones:
        kind = z["kind"]
        layer = z.get("layer", 2 if kind == "water" else 3)
        slope = z.get("slope", 0)
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if slope > 0:
                    sloped_any.add((x, y))
                if kind in ("road", "pavement", "alley"):
                    if layer < 3:
                        cells_z3.pop((x, y), None)
                    if layer == 1:
                        lower_wacker.add((x, y))
                    if layer != 3:
                        continue
                    if kind == "road":
                        prev = cells_z3.get((x, y))
                        dirs = set(z.get("dirs", []))
                        prev_hint = prev.get("traffic_hint", 0) if prev and prev["kind"] == "road" and z.get("merge_dirs", True) else 0
                        if prev and prev["kind"] == "road" and z.get("merge_dirs", True):
                            dirs |= prev["dirs"]
                        hint = z.get("traffic_hint", 0) or prev_hint
                        cells_z3[(x, y)] = {
                            "kind": "road",
                            "lid": z.get("lid", "road_ns"),
                            "slope": slope,
                            "dirs": dirs,
                            "traffic_hint": hint,
                            "ground": z.get("ground"),
                        }
                    else:
                        default_lid = "sidewalk" if kind == "pavement" else "alley_cobble"
                        cells_z3[(x, y)] = {
                            "kind": kind,
                            "lid": z.get("lid", default_lid),
                            "slope": slope,
                            "dirs": set(),
                            "traffic_hint": z.get("traffic_hint", 0),
                            "ground": z.get("ground"),
                        }
                elif kind == "water":
                    if layer <= 3:
                        cells_z3[(x, y)] = {
                            "kind": "water",
                            "lid": "water",
                            "slope": 0,
                            "dirs": set(),
                            "traffic_hint": 0,
                            "ground": "water",
                        }
                elif kind == "building":
                    floors = max(1, min(6 - layer, z.get("floors", 2)))
                    if layer <= 3 < layer + floors:
                        cells_z3[(x, y)] = {
                            "kind": "building",
                            "lid": z.get("lid", "roof_tar_gravel"),
                            "slope": 0,
                            "dirs": set(),
                            "traffic_hint": 0,
                            "ground": "building",
                        }
                    elif layer <= 3:
                        cells_z3.pop((x, y), None)

    return cells_z3, lower_wacker, sloped_any


def collect_keep_clear(data: dict, cells: dict[tuple[int, int], dict]) -> set[tuple[int, int]]:
    anchors: set[tuple[int, int]] = set()
    for (x, y), c in cells.items():
        if c.get("lid") in ("respray_bay", "bomb_bay", "export_bay"):
            anchors.add((x, y))
    for key in ("police_station", "hospital", "fire_station"):
        for entry in data.get(key, []):
            anchors.add((int(entry["x"]), int(entry["y"])))
    if MISSIONS_DIR.is_dir():
        for mpath in sorted(MISSIONS_DIR.glob("*.toml")):
            for decl in tomllib.loads(mpath.read_text()).get("decl", []):
                if decl.get("kind") in ("DOOR", "SPRAY", "BOMBSHOP", "CRANE"):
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


def collect_el_cells(data: dict) -> set[tuple[int, int]]:
    el_cells: set[tuple[int, int]] = set()
    for lp in data.get("el_loop", []):
        pts = lp.get("points", [])
        for a, b in zip(pts, pts[1:] + pts[:1]):
            x0, y0 = int(a[0]), int(a[1])
            x1, y1 = int(b[0]), int(b[1])
            if x0 == x1:
                for y in range(min(y0, y1), max(y0, y1) + 1):
                    el_cells.add((x0, y))
            elif y0 == y1:
                for x in range(min(x0, x1), max(x0, x1) + 1):
                    el_cells.add((x, y0))
    return el_cells


def place_traffic_gantries(
    cells_z3: dict[tuple[int, int], dict],
    sloped_any: set[tuple[int, int]],
    el_cells: set[tuple[int, int]],
    edges: dict[tuple[int, int, str], str],
    traffic_post_cells: set[tuple[int, int]],
) -> None:
    """Span cantilever mast-arm traffic signal gantries across lit road approaches."""
    SIDES = ((0, -1), (1, 0), (0, 1), (-1, 0))
    STEP_ANGLE = {(0, -1): 0, (1, 0): 64, (0, 1): 128, (-1, 0): 192}

    junc = {
        p
        for p, c in cells_z3.items()
        if c["kind"] == "road" and (c["dirs"] & {"N", "S"}) and (c["dirs"] & {"E", "W"})
    }
    key_of: dict[tuple[int, int], tuple[int, int]] = {}
    seen: set[tuple[int, int]] = set()
    for p in sorted(junc):
        if p in seen:
            continue
        comp = []
        q = [p]
        seen.add(p)
        while q:
            cx, cy = q.pop()
            comp.append((cx, cy))
            for dx, dy in SIDES:
                np = (cx + dx, cy + dy)
                if np in junc and np not in seen:
                    seen.add(np)
                    q.append(np)
        k = min(comp)
        for c in comp:
            key_of[c] = k

    groups: dict[tuple[tuple[int, int], int], list[tuple[int, int, int, int, int, int, int, int, int]]] = {}
    for (bx, by), c in cells_z3.items():
        if c["kind"] != "pavement" or c.get("traffic_hint", 0) != 1:
            continue
        traffic_post_cells.add((bx, by))
        adj_roads = []
        for dx, dy in SIDES:
            rc = cells_z3.get((bx + dx, by + dy))
            if rc and rc["kind"] == "road" and rc.get("traffic_hint", 0) == 1 and rc.get("dirs"):
                adj_roads.append((dx, dy, rc["dirs"]))
        for dx, dy, dirs in adj_roads:
            rx, ry = bx + dx, by + dy
            along_x = bool(dirs & {"E", "W"})
            along = ((1, 0), (-1, 0)) if along_x else ((0, 1), (0, -1))
            at = [e for e in along if (rx + e[0], ry + e[1]) in junc]
            if not at:
                continue
            at.sort(key=lambda e: not any((s[0], s[1]) == e for s in adj_roads))
            tx, ty = at[0]
            toward = STEP_ANGLE[(tx, ty)]
            key = key_of[(rx + tx, ry + ty)]
            cross = dx * ty - dy * tx
            groups.setdefault((key, toward), []).append((bx, by, rx, ry, dx, dy, tx, ty, cross))

    def edge_safe(cell: tuple[int, int], edge: str) -> bool:
        if (cell[0], cell[1], edge) in edges:
            return False
        if cell in sloped_any or cell in el_cells:
            return False
        other = (cell[0] - 1, cell[1]) if edge == "W" else (cell[0], cell[1] - 1)
        if other in sloped_any or other in el_cells:
            return False
        for p in (cell, other):
            c = cells_z3.get(p)
            if c and c["kind"] in ("building", "water"):
                return False
        return True

    for (_key, toward), cands in sorted(groups.items()):
        cw = [x for x in cands if x[8] == 1]
        _bx, _by, rx, ry, dx, dy, _tx, _ty, _cross = cw[0] if cw else cands[0]
        nb = cells_z3.get((rx + dx, ry + dy))
        two_lane = bool(nb and nb["kind"] == "road")

        if toward == 128:
            edge = "N"
            pole_cell = (rx, ry + 1)
            tip_cell = (rx + dx, ry + 1)
            suf = "r" if dx == 1 else "l"
        elif toward == 0:
            edge = "N"
            pole_cell = (rx, ry)
            tip_cell = (rx + dx, ry)
            suf = "r" if dx == 1 else "l"
        elif toward == 64:
            edge = "W"
            pole_cell = (rx + 1, ry)
            tip_cell = (rx + 1, ry + dy)
            suf = "r" if dy == -1 else "l"
        else:  # 192
            edge = "W"
            pole_cell = (rx, ry)
            tip_cell = (rx, ry + dy)
            suf = "r" if dy == -1 else "l"

        if edge_safe(pole_cell, edge):
            edges[(pole_cell[0], pole_cell[1], edge)] = f"traffic_arm_pole_{suf}"
        if two_lane and edge_safe(tip_cell, edge):
            edges[(tip_cell[0], tip_cell[1], edge)] = f"traffic_arm_tip_{suf}"


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")

    data = tomllib.loads(text)
    cells_z3, lower_wacker, sloped_any = rasterise(data["zone"])
    keep_clear = collect_keep_clear(data, cells_z3)
    el_cells = collect_el_cells(data)

    edges: dict[tuple[int, int, str], str] = {}
    traffic_post_cells: set[tuple[int, int]] = set()

    def classify_edge(
        a: dict | None,
        b: dict | None,
        pa: tuple[int, int],
        pb: tuple[int, int],
    ) -> str | None:
        # Never put flat vertical faces on/against buildings or sloped blocks
        if (a and a["kind"] == "building") or (b and b["kind"] == "building"):
            return None
        if (a and a["slope"] != 0) or (b and b["slope"] != 0):
            return None

        # 1. Bridge railing: flat bridge_grate <-> water
        if a and b:
            if (a["lid"] == "bridge_grate" and b["kind"] == "water") or (
                b["lid"] == "bridge_grate" and a["kind"] == "water"
            ):
                return "bridge_railing"

        # 2. Lower Wacker guardrail: flat z=3 pavement/road <-> open-air trench cell (clear of ramps)
        if pa not in sloped_any and pb not in sloped_any:
            if a and b is None and pb in lower_wacker and a["kind"] in ("pavement", "road"):
                return "wacker_guardrail"
            if b and a is None and pa in lower_wacker and b["kind"] in ("pavement", "road"):
                return "wacker_guardrail"

        if not a or not b:
            return None

        # 3. Riverwalk / seawall railing: paved/grass embankment <-> water (no beaches/quay)
        for p, w in ((a, b), (b, a)):
            if p["kind"] == "pavement" and p["lid"] not in WATER_OPEN_LIDS and w["kind"] == "water":
                return "river_railing"

        # 4. Chainlink fence: rail_tracks / scrapyard_dirt <-> pavement (never blocking roads)
        for f, p in ((a, b), (b, a)):
            if (
                f["lid"] in ("rail_tracks", "scrapyard_dirt")
                and p["kind"] == "pavement"
                and p["lid"] not in ("rail_tracks", "scrapyard_dirt", "quay", "export_bay")
            ):
                return "chainlink_fence"

        # 5. Park railing: park lawn <-> non-park sidewalk/road (skip open paths/boardwalks)
        for pk, other in ((a, b), (b, a)):
            if (
                pk["kind"] == "pavement"
                and pk["lid"] in PARK_LAWN_LIDS
                and other["lid"] not in PARK_LAWN_LIDS
                and other["lid"] not in PARK_OPEN_LIDS
                and other["kind"] in ("pavement", "road")
            ):
                return "park_railing"

        return None

    # Pass 1: Assign all deterministic railings, fences, and guardrails
    for ty in range(1, 255):
        for tx in range(1, 255):
            cur = cells_z3.get((tx, ty))
            for edge, (dx, dy) in (("W", (-1, 0)), ("N", (0, -1))):
                nb_pt = (tx + dx, ty + dy)
                nb = cells_z3.get(nb_pt)
                side = classify_edge(nb, cur, nb_pt, (tx, ty))
                if side:
                    edges[(tx, ty, edge)] = side

    # Pass 2: Span cantilever traffic signal mast-arm gantries across lit road approaches
    place_traffic_gantries(cells_z3, sloped_any, el_cells, edges, traffic_post_cells)

    # Pass 2: Rhythmic boulevard streetlight posts along kerb_gutter edges
    lamp_cells: set[tuple[int, int]] = set(traffic_post_cells)
    for ty in range(1, 255):
        for tx in range(1, 255):
            if (tx + ty) % 6 != 0:
                continue
            cur = cells_z3.get((tx, ty))
            for edge, (dx, dy) in (("W", (-1, 0)), ("N", (0, -1))):
                if (tx, ty, edge) in edges:
                    continue
                nb_pt = (tx + dx, ty + dy)
                nb = cells_z3.get(nb_pt)
                if not cur or not nb:
                    continue
                if cur["slope"] != 0 or nb["slope"] != 0:
                    continue
                pair = None
                if cur["kind"] == "pavement" and nb["kind"] == "road":
                    pair = (cur, (tx, ty), nb)
                elif nb["kind"] == "pavement" and cur["kind"] == "road":
                    pair = (nb, nb_pt, cur)
                if not pair:
                    continue
                pav, pav_pt, rd = pair
                if pav["lid"] != "kerb_gutter" or pav_pt in keep_clear:
                    continue
                if rd["lid"] == "bridge_grate" or "crosswalk" in rd["lid"]:
                    continue
                if any(
                    (tx + ox, ty + oy) in lamp_cells
                    for oy in range(-3, 4)
                    for ox in range(-3, 4)
                ):
                    continue
                edges[(tx, ty, edge)] = "streetlight_post"
                lamp_cells.add((tx, ty))

    # Merge horizontal N runs and vertical W runs into compact [[vertical]] entries
    entries: list[tuple[int, int, int, int, str, str]] = []
    counts: dict[str, int] = {}

    # Horizontal runs for edge == "N"
    for y in range(256):
        x = 0
        while x < 256:
            side = edges.get((x, y, "N"))
            if not side:
                x += 1
                continue
            x1 = x
            while edges.get((x1 + 1, y, "N")) == side:
                x1 += 1
            entries.append((x, y, x1, y, "N", side))
            counts[side] = counts.get(side, 0) + (x1 - x + 1)
            x = x1 + 1

    # Vertical runs for edge == "W"
    for x in range(256):
        y = 0
        while y < 256:
            side = edges.get((x, y, "W"))
            if not side:
                y += 1
                continue
            y1 = y
            while edges.get((x, y1 + 1, "W")) == side:
                y1 += 1
            entries.append((x, y, x, y1, "W", side))
            counts[side] = counts.get(side, 0) + (y1 - y + 1)
            y = y1 + 1

    out: list[str] = [BEGIN, ""]
    for x0, y0, x1, y1, edge, side in entries:
        out += [
            "[[vertical]]",
            f"x0 = {x0}",
            f"y0 = {y0}",
            f"x1 = {x1}",
            f"y1 = {y1}",
            f"edge = {json.dumps(edge)}",
            f"side = {json.dumps(side)}",
            "",
        ]
    out.append(END)
    block = "\n".join(out) + "\n"

    lines = text.split("\n")
    ins = next(i for i, ln in enumerate(lines) if ln == "[[el_loop]]")
    while ins > 0 and lines[ins - 1].startswith("#") and not lines[ins - 1].startswith("# <<<"):
        ins -= 1
    new = "\n".join(lines[:ins]).rstrip("\n") + "\n\n" + block + "\n" + "\n".join(lines[ins:])
    CITY.write_text(new)
    print(f"{len(entries)} [[vertical]] spans, {sum(counts.values())} edge blocks")
    for k, v in sorted(counts.items(), key=lambda kv: -kv[1]):
        print(f"  {k}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
