"""Place respray shops, bomb shops and the export dock on the Windy City map.

Writes three generated blocks (each between BEGIN/END markers, so the script is
safe to re-run):

  * map zones in campaigns/windy_city/src/map/city.toml
  * SPRAY / BOMBSHOP / CRANE declarations in the level file (missions/level.toml)
  * the shop and crane message strings in the FXT table of the level file

Run this BEFORE tools/windy_gen/scatter_street_decor.py so that the decor pass
sees the shops (it only touches plain pavement, so it leaves them alone either way).

    python3 tools/windy_gen/place_services.py
    python3 tools/windy_gen/scatter_street_decor.py
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "campaigns" / "windy_city" / "src"
CITY = SRC / "map" / "city.toml"
MISSIONS = [SRC / "missions" / "level.toml"]  # the level owns the services; the jobs are fragments of it

MAP_BEGIN = "# >>> BEGIN generated services (tools/windy_gen/place_services.py) >>>"
MAP_END = "# <<< END generated services <<<"
DECOR_BEGIN = "# >>> BEGIN generated street decor"
DECL_BEGIN = "# >>> BEGIN generated services (tools/windy_gen/place_services.py) >>>"
DECL_END = "# <<< END generated services <<<"
FXT_BEGIN = "# >>> BEGIN generated service messages >>>"
FXT_END = "# <<< END generated service messages <<<"

# kind, x, y, road side, paint remap (0 = default, 2+ = style remap).
# Each site is a 6x5 lot of plain pavement beside a road.
SHOPS = [
    ("spray", 112, 50, "N", "River North", 2),
    ("spray", 136, 81, "S", "Wacker Drive", 3),
    ("spray", 86, 211, "S", "Bronzeville", 4),
    ("bomb", 156, 81, "S", "Lake Shore Drive", 0),
    ("bomb", 94, 211, "S", "Bronzeville", 0),
    ("bomb", 136, 50, "N", "Near North", 0),
]

# Export dock on the south bank of the Sanitary & Ship Canal.
QUAY = (26, 227, 45, 228)          # x0, y0, x1, y1 of the timber quay
CRANE_BLOCK = (35, 227)            # gantry rail, at the water's edge
BAY = (35, 229)                    # export bay, two blocks south of the gantry
STACKS = [(27, 229, 30, 231, 2), (40, 229, 44, 231, 3)]  # container stacks: x0, y0, x1, y1, floors

# The Gold Coast garage (job 1's finish): a 5x4 shell on the lot at 147..151, 102..108, its doorway on
# the north face at (149, 103), the road to the north. The interior is 3x2 blocks behind the door.
GARAGE = (147, 103, 151, 106)
GARAGE_DOOR = (149, 103)

DECL_BASE = 9000
LABEL_CRANE_CMD = 9100


def zone(kind: str, x0: int, y0: int, x1: int, y1: int, **kw) -> str:
    lines = ["[[zone]]", f'kind = "{kind}"', f"x0 = {x0}", f"y0 = {y0}", f"x1 = {x1}", f"y1 = {y1}"]
    for k, v in kw.items():
        lines.append(f"{k} = {v!r}".replace("'", '"') if isinstance(v, str) else f"{k} = {v}")
    return "\n".join(lines) + "\n"


def shop_zones() -> tuple[list[str], list[tuple[str, int, int, int]]]:
    out: list[str] = []
    bays: list[tuple[str, int, int, int]] = []
    for kind, x, y, side, _, color in SHOPS:
        wall = "spray_shop" if kind == "spray" else "bomb_shop"
        bay_lid = "respray_bay" if kind == "spray" else "bomb_bay"
        if side == "S":
            by0, fy = y, y + 3          # building rows y..y+2, forecourt y+3
        else:
            by0, fy = y + 2, y + 1      # building rows y+2..y+4, forecourt y+1
        out.append(zone("building", x, by0, x + 5, by0 + 2, side=wall, floors=1, lid="roof_white_plain"))
        out.append(zone("pavement", x + 2, fy, x + 3, fy, lid=bay_lid))
        bays.append((kind, x + 2, fy, color))
    return out, bays


def garage_zones() -> list[str]:
    x0, y0, x1, y1 = GARAGE
    dx, dy = GARAGE_DOOR
    return [
        zone("building", x0, y0, x1, y1, side="parking_garage", floors=1, lid="roof_white_plain"),
        zone("pavement", x0 + 1, y0 + 1, x1 - 1, y1 - 1, lid="respray_bay"),
        zone("pavement", dx, dy, dx, dy, lid="respray_bay"),
    ]


def dock_zones() -> list[str]:
    out = [
        zone("pavement", *QUAY, lid="quay", ground="field"),
        zone("pavement", BAY[0], BAY[1], BAY[0], BAY[1], lid="export_bay", ground="field"),
    ]
    names = ["red", "blue", "green"]
    for (x0, y0, x1, y1, floors) in STACKS:
        for y in range(y0, y1 + 1):
            for x in range(x0, x1 + 1):
                c = names[(x * 7 + y * 3) % 3]
                out.append(zone("building", x, y, x, y, side=f"container_{c}", floors=floors,
                                lid=f"roof_container_{c}"))
    return out


def replace_block(text: str, begin: str, end: str, block: str, anchor_fn) -> str:
    if begin in text:
        a = text.index(begin)
        b = text.index(end) + len(end) + 1
        text = text[:a].rstrip("\n") + "\n\n" + text[b:].lstrip("\n")
    pos = anchor_fn(text)
    return text[:pos].rstrip("\n") + "\n\n" + block + "\n" + text[pos:].lstrip("\n")


def city_anchor(text: str) -> int:
    for marker in (
        "# >>> BEGIN generated roof decor",
        "# >>> BEGIN generated road decor",
        DECOR_BEGIN,
        "# >>> BEGIN generated vertical props",
    ):
        if marker in text:
            return text.index(marker)
    lines = text.split("\n")
    last_zone = max(i for i, ln in enumerate(lines) if ln == "[[zone]]")
    ins = next((i for i in range(last_zone + 1, len(lines))
                if lines[i].startswith("[[") and lines[i] != "[[zone]]"), len(lines))
    while ins > last_zone and lines[ins - 1].startswith("#") and not lines[ins - 1].startswith("# <<<"):
        ins -= 1
    return sum(len(ln) + 1 for ln in lines[:ins])


def decl(label: int, pos: list[int], kind: str, nums: list[int]) -> str:
    return (f"[[decl]]\nid = {label}\nflag = 1\npos = {pos}\nkind = \"{kind}\"\nnums = {nums}\n")


def mission_block(bays: list[tuple[str, int, int, int]]) -> str:
    parts = [DECL_BEGIN, ""]
    label = DECL_BASE + 20
    for kind, bx, by, color in bays:
        parts.append(decl(label, [bx, by, 3], "SPRAY" if kind == "spray" else "BOMBSHOP",
                          [color] if kind == "spray" else [0]))
        label += 1
    crane, dummy, trig = DECL_BASE + 10, DECL_BASE + 11, DECL_BASE + 12
    cx, cy = CRANE_BLOCK
    parts.append(decl(crane, [cx * 64 + 32, cy * 64 + 32, 192], "CRANE", [-1, 0]))
    parts.append(decl(dummy, [BAY[0], BAY[1], 3], "DUMMY", [0, 0]))
    parts.append(decl(trig, [BAY[0], BAY[1], 3], "TRIGGER", [LABEL_CRANE_CMD, 14]))
    parts.append(DECL_END)
    cmd = (f"{MAP_BEGIN.replace('services', 'service commands')}\n\n"
           f"[[cmd]]\nid = {LABEL_CRANE_CMD}\nop = \"CRANE\"\nnums = [{crane}, {LABEL_CRANE_CMD}, "
           f"{LABEL_CRANE_CMD}, {dummy}, 0]\n\n# <<< END generated service commands <<<\n")
    return "\n".join(parts), cmd


FXT = {
    "respray_done": "RESPRAY COMPLETE",
    "clean_done": "NEW PLATES - YOU'RE CLEAN",
    "no_respray": "NOT ENOUGH CASH",
    "no_modelcar_respray": "NO REMOTE CARS HERE",
    "no_tank_respray": "WE DON'T DO TANKS",
    "no_emerg_respray": "NO EMERGENCY VEHICLES",
    "crane0": "LEAVE THE CAR FOR EXPORT",
    "crane1": "THE HOLD IS FULL",
    "crane2": "THE CRANE IS BUSY",
    "crane3": "TOO WRECKED TO EXPORT",
    "crane4": "NOT A MISSION CAR",
    "crane5": "WRONG MODEL FOR THE ORDER",
    "crane_long": "TOO LONG FOR THE HOOK",
    "crane_nobomb": "NO BOMBED CARS ON THE DOCK",
    "crane_nopolice": "NO POLICE CARS",
    "crane_screwed": "YOU BLEW THE EXPORT",
    "crane_wreck": "WRECKED - NO PAY",
    "duplicate_model": "DUPLICATE - HALF PRICE",
    "duplicate_models": "DUPLICATES - REDUCED PRICE",
    "crane-excellent": "EXPORT PAID IN FULL",
    "cranecar0": "EXPORT PAID",
    "cranecar1": "EXPORT - DAMAGED",
    "cranecar2": "EXPORT - BADLY DAMAGED",
    "cranecar3": "EXPORT - SCRAP PRICE",
}


def main() -> int:
    zones, bays = shop_zones()
    block = "\n".join([MAP_BEGIN, "", "# Pay-and-spray garages and bomb shops (6x3 shells, drive-in bays) and the",
                       "# river dock with its container stacks, and the Gold Coast garage.", ""]
                      + zones + garage_zones() + dock_zones() + [MAP_END]) + "\n"
    text = CITY.read_text()
    CITY.write_text(replace_block(text, MAP_BEGIN, MAP_END, block, city_anchor))

    decls, cmds = mission_block(bays)
    for path in MISSIONS:
        t = path.read_text()
        # declarations go before the first [[cmd]]
        t = replace_block(t, DECL_BEGIN, DECL_END, decls + "\n", lambda s: s.index("[[cmd]]"))
        # commands go right after the last existing [[cmd]] table, i.e. before [fxt]
        cb, ce = MAP_BEGIN.replace("services", "service commands"), "# <<< END generated service commands <<<"
        t = replace_block(t, cb, ce, cmds.strip("\n") + "\n", lambda s: s.index("[fxt]"))
        if path.name == "level.toml":
            fx = FXT_BEGIN + "\n" + "\n".join(f'"{k}" = "{v}"' for k, v in FXT.items()) + "\n" + FXT_END + "\n"
            if FXT_BEGIN in t:
                a, b = t.index(FXT_BEGIN), t.index(FXT_END) + len(FXT_END) + 1
                t = t[:a] + t[b:]
            t = t.rstrip("\n") + "\n\n" + fx
        path.write_text(t)
    print(f"{len(bays)} shops, 1 dock, {len(MISSIONS)} level files updated")
    return 0


if __name__ == "__main__":
    sys.exit(main())
