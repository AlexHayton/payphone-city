#!/usr/bin/env python3
"""Stage a police-spawning probe on the real NYC map (docs/M6B_PROBES.md, P1/P2).

Stages NYC's own section [1] (level_overlay.py) with the player moved to a
chosen block and a trigger under his feet that, after a calm spell, raises the
wanted level. Then `analyze_cops.py prepare` writes the matching probe script.

    police_scenarios.py --spot 180,61 --out build/overlays/police_a
    police_scenarios.py --spot 180,61 --car --out build/overlays/police_b
    police_scenarios.py --spot 149,99 --rung inc:1 --out build/overlays/police_e

--rung bank        BANK_ROBBERY: four heads, but it freezes the game in NYC: avoid
--rung ladder:N:F  INC_HEADS 1, then N-1 more at F-frame intervals (40 s = 933)
--rung inc:N       INC_HEADS N: from none, 1 gives two heads, 9 four (the default)
--calm FRAMES      game frames before the rung (23.333 a second; default 700)
--car              the player starts beside his own car and boards it (the
                   probe script presses Enter); otherwise he is on foot

Payphone City, MIT.
"""

import argparse
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
TRIGGER, CAR = 9001, 293  # a free declaration label; NYC [1]'s own start car
FIRST = 40000  # a free command label (the section's highest is 32001)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--data", help="Game folder (default: PPC_DATA or ppc.local.toml)")
    ap.add_argument("--spot", required=True, help="the player's block x,y (ground layer, z = 4)")
    ap.add_argument("--car", action="store_true")
    ap.add_argument("--rung", default="inc:9")
    ap.add_argument("--calm", type=int, default=700)
    ap.add_argument("--out", required=True, type=pathlib.Path)
    args = ap.parse_args()

    x, y = (int(v) for v in args.spot.split(","))
    extra: list[str] = []
    if args.rung.startswith("ladder:"):
        n, gap = (int(v) for v in args.rung[7:].split(":"))
        rung = f"{FIRST + 2} INC_HEADS 1 {FIRST + 4} 0 0 0"
        for i in range(n - 1):
            a = FIRST + 4 + 2 * i
            nxt = a + 2 if i < n - 2 else FIRST + 3
            extra += ["--add-cmd", f"{a} SURVIVE 0 {a + 1} 0 {gap} 0",
                      "--add-cmd", f"{a + 1} INC_HEADS 1 {nxt} 0 0 0"]
            if i < n - 2:
                pass
        if n == 1:
            rung = f"{FIRST + 2} INC_HEADS 1 {FIRST + 3} 0 0 0"
    elif args.rung == "bank":
        rung = f"{FIRST + 2} BANK_ROBBERY 0 {FIRST + 3} 0 0 0"
    elif args.rung.startswith("inc:"):
        rung = f"{FIRST + 2} INC_HEADS {int(args.rung[4:])} {FIRST + 3} 0 0 0"
    else:
        raise SystemExit(f"--rung wants bank or inc:N, got {args.rung!r}")

    cmd = [
        sys.executable, str(HERE / "level_overlay.py"), "--section", "1",
        "--player", f"{x},{y},4", "--out", str(args.out),
        "--add-decl", f"{TRIGGER} ({x},{y},4) TRIGGER {FIRST} 0",
        "--add-cmd", f"{FIRST} DISABLE {TRIGGER} {FIRST + 1} 0 0 0",
        "--add-cmd", f"{FIRST + 1} SURVIVE 0 {FIRST + 2} 0 {args.calm} 0",
        "--add-cmd", rung,
        "--add-cmd", f"{FIRST + 3} DONOWT 0 0 0 0 0",
    ]
    cmd += extra
    if args.data:
        cmd += ["--data", args.data]
    if args.car:
        # His start car moves beside him, on his driver's (north) flank, east-facing.
        cmd += [
            "--decl", f"{CAR}={CAR} 1 ({x},{y + 1},4) PARKED 31 256",
            "--decl", f"294=294 1 ({x},{y},4) PLAYER {CAR} 512",
        ]
    return subprocess.call(cmd)


if __name__ == "__main__":
    raise SystemExit(main())
