"""Scatter street-dressing lid tiles over the Windy City map.

Rasterises the zones in campaigns/windy_city/src/map/city.toml (in pack order),
then appends a generated block of one-row pavement/alley zones that swap plain
`sidewalk` / `alley_cobble` cells for kerbs, shade, cracks, hydrants and so on.
Only plain cells are touched, so hand-placed parks, plazas and trees survive.

The generated block sits between the BEGIN/END markers and is replaced on every
run, so this script is safe to re-run after editing city.toml or the tiles.

    python3 tools/windy_gen/scatter_street_decor.py
"""

from __future__ import annotations

import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CITY = ROOT / "campaigns" / "windy_city" / "src" / "map" / "city.toml"
BEGIN = "# >>> BEGIN generated street decor (tools/windy_gen/scatter_street_decor.py) >>>"
END = "# <<< END generated street decor <<<"

# Loop-ish blocks that get brick pavers beside buildings: (x0, y0, x1, y1)
BRICK_AREAS = [(83, 80, 147, 159), (83, 50, 147, 73), (100, 14, 165, 48)]


def h(x: int, y: int, seed: int) -> int:
    n = (x * 374761393 + y * 668265263 + seed * 1274126177) & 0xFFFFFFFF
    n = ((n ^ (n >> 13)) * 1103515245) & 0xFFFFFFFF
    return (n ^ (n >> 16)) & 0xFFFFFFFF


def pct(x: int, y: int, seed: int, per_mille: int) -> bool:
    return h(x, y, seed) % 1000 < per_mille


def rasterise(zones: list[dict]) -> dict[tuple[int, int], dict]:
    cells: dict[tuple[int, int], dict] = {}
    for z in zones:
        kind = z["kind"]
        for y in range(z["y0"], z["y1"] + 1):
            for x in range(z["x0"], z["x1"] + 1):
                if kind in ("pavement", "alley"):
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
                    }
                elif kind == "road":
                    # Roads merge with earlier roads; either way the cell is a road.
                    cells[(x, y)] = {"kind": "road", "plain": False, "plain_grass": False}
                elif kind == "water":
                    cells[(x, y)] = {"kind": "water", "plain": False, "plain_grass": False}
                else:
                    cells[(x, y)] = {
                        "kind": "building",
                        "plain": False,
                        "plain_grass": False,
                        "floors": z.get("floors", 2),
                    }
    return cells


# Neighbour offsets and the lid rotation that turns an edge-at-south tile to face them.
# Texture bottom -> west for rotation 1, north for 2, east for 3.
DIRS = [((0, 1), 0), ((-1, 0), 1), ((0, -1), 2), ((1, 0), 3)]


def decide(x: int, y: int, cell: dict, cells: dict) -> tuple[str, int] | None:
    if cell["kind"] == "alley":
        if not cell["plain"]:
            return None
        r = h(x, y, 11) % 1000
        if r < 140:
            return ("alley_puddles", 0)
        if r < 210:
            return ("alley_dumpster", 0)
        if r < 280:
            return ("alley_grate", 0)
        return None
    if cell.get("plain_grass"):
        r = h(x, y, 15) % 1000
        rot = h(x, y, 16) & 3
        if r < 140:
            return ("grass_flowers", rot)
        if r < 240:
            return ("grass_trees", rot)
        if r < 265:
            return ("grass_picnic", rot)
        if r < 280:
            return ("flowerbed", 0)
        return None
    if not cell["plain"] or cell.get("ground") == "field":
        return None

    def at(dx: int, dy: int) -> dict:
        return cells.get((x + dx, y + dy), {"kind": "building"})

    road_rot = next((r for (d, r) in DIRS if at(*d)["kind"] == "road"), None)
    bldg = [(d, r) for (d, r) in DIRS if at(*d)["kind"] == "building" and at(*d).get("floors", 2) >= 2]
    near_bldg = any(at(*d)["kind"] == "building" for d, _ in DIRS)

    if road_rot is not None:
        if pct(x, y, 21, 55):
            return ("hydrant", 0)
        if pct(x, y, 22, 45):
            return ("storm_grate", 0)
        if pct(x, y, 23, 20) and not near_bldg:
            return ("pavement_bench", 0)
        if pct(x, y, 24, 15):
            return ("pavement_busstop", road_rot)
        if pct(x, y, 25, 35):
            return ("pavement_planter_long", road_rot)
        return ("kerb_gutter", road_rot)

    if near_bldg:
        in_brick = any(a[0] <= x <= a[2] and a[1] <= y <= a[3] for a in BRICK_AREAS)
        if bldg and pct(x, y, 31, 420):
            # building shade: tile's dark edge is its top, so rotate it toward the wall
            wall_rot = {0: 2, 1: 3, 2: 0, 3: 1}[next(r for d, r in bldg)]
            # DIRS rotation points the tile's bottom at the neighbour; shade wants its top there
            return ("pavement_shadow_n", wall_rot)
        if pct(x, y, 32, 35):
            return ("cellar_hatch", 0)
        if pct(x, y, 33, 25):
            return ("pavement_newsstand", 0)
        if in_brick and pct(x, y, 36, 40):
            return ("pavement_cafe", 0)
        if pct(x, y, 37, 12):
            return ("pavement_construction", 0)
        if in_brick:
            return ("pavement_brick_herringbone", 0)
        if pct(x, y, 34, 160):
            return ("pavement_cracked", h(x, y, 35) & 3)
        return None

    if pct(x, y, 41, 30):
        return ("manhole", 0)
    if pct(x, y, 42, 90):
        return ("pavement_leaves", h(x, y, 43) & 3)
    if pct(x, y, 44, 170):
        return ("pavement_cracked", h(x, y, 45) & 3)
    return None


def main() -> int:
    text = CITY.read_text()
    if BEGIN in text:
        a, b = text.index(BEGIN), text.index(END) + len(END) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")
    zones = tomllib.loads(text)["zone"]
    cells = rasterise(zones)

    picks: dict[tuple[int, int], tuple[str, int, str, str | None]] = {}
    for (x, y), cell in cells.items():
        d = decide(x, y, cell, cells)
        if d:
            picks[(x, y)] = (d[0], d[1], cell["kind"], cell.get("ground"))

    # merge horizontal runs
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
            out += [
                "[[zone]]",
                f'kind = "{p[2]}"',
                f"x0 = {x}",
                f"y0 = {y}",
                f"x1 = {x1}",
                f"y1 = {y}",
                f'lid = "{p[0]}"',
            ]
            if p[3] is not None:
                out.append(f'ground = "{p[3]}"')
            if p[1]:
                out.append(f"lid_rotation = {p[1]}")
            out.append("")
            runs += 1
            counts[p[0]] = counts.get(p[0], 0) + (x1 - x + 1)
            x = x1 + 1
    out.append(END)
    block = "\n".join(out) + "\n"

    # Insert after the last zone: before the first non-zone table that follows it.
    lines = text.split("\n")
    last_zone = max(i for i, l in enumerate(lines) if l == "[[zone]]")
    ins = next((i for i in range(last_zone + 1, len(lines))
                if lines[i].startswith("[[") and lines[i] != "[[zone]]"), len(lines))
    # step back over the comment banner directly above that table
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
