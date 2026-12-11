#!/usr/bin/env python3
"""Stage the GUN_SCREEN_TRIG probe on the camera_runway map (docs/M6B_PROBES.md,
GUN_SCREEN_TRIG).

The player starts on foot at (72,128) facing west down the all-road runway.
A trigger on his block makes two standing men (type 0, the player as goal,
which `PED_ON types` measured standing) and enables one of two
GUN_SCREEN_TRIGs:

    P1 at block (72,126), two blocks north of him: on screen from the start
    P2 at block (30,126), 42 blocks west: off screen until he runs there
    U  on P1, never ENABLEd: its line disables it and pays 1,000
    E  on P2, ENABLEd:       its line disables it and pays 10,000

Both men stand off the line of fire. `gun_screen_trig.probe` fires the pistol
west where he starts (P1 on screen, P2 off), then runs west to block 32 and
fires again (P2 on screen). 1,000 after the first act means the trigger
starts armed; 10,000 then would mean the screen plays no part.

    ppc-tool probe-overlay camera_runway --out tools/dosprobe/build/overlays/camera_runway
    gun_screen_trig_scenarios.py tools/dosprobe/build/overlays/gun_screen_trig
"""

import argparse
from pathlib import Path
import shutil


def px(block):
    """A block's centre in the pixels FUTUREPED is written in."""
    return block * 64 + 32


def main():
    here = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("out", type=Path)
    parser.add_argument("--runway", type=Path, default=here / "build/overlays/camera_runway")
    args = parser.parse_args()

    declarations = [
        "2 1 (72,128,4) PLAYER 0 768",
        "9 (72,128,4) TRIGGER 100 0",
        f"30 1 ({px(72)},{px(126)},256) FUTUREPED 0 0",
        f"31 1 ({px(30)},{px(126)},256) FUTUREPED 0 0",
        "40 (0,0,0) GUN_SCREEN_TRIG 300 30",
        "41 (0,0,0) GUN_SCREEN_TRIG 400 31",
    ]
    commands = [
        "0 DONOWT 0 0 0 0 0",
        "100 DISABLE 9 0 0 0 0",
        "101 PED_ON 30 0 0 147 2",
        "102 PED_ON 31 0 0 145 2",
        "103 ENABLE 41 -1 0 0 0",
        "300 DISABLE 40 0 0 0 0",
        "301 ARROW_OFF 0 -1 0 0 1000",
        "400 DISABLE 41 0 0 0 0",
        "401 ARROW_OFF 0 -1 0 0 10000",
    ]
    lines = [
        "[1]", "", "Probe Gun Screen Trig, 22, test.cmp, 0,", "100 1 1 1 1 0", "",
        *declarations,
        "10 1 (0,0,0) MISSION_COUNTER 4 0",
        "11 1 (0,0,0) SECRET_MISSION_COUNTER 7 0",
        "12 1 (0,0,0) MISSION_TOTAL 11 0",
        "13 1 (0,0,0) TARGET_SCORE 1000000 0",
        "-1", *commands, "-1", "\x1a",
    ]
    dest = args.out / "GTADATA"
    dest.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(args.runway / "GTADATA/TEST.CMP", dest / "TEST.CMP")
    (dest / "MISSION.INI").write_bytes("\r\n".join(lines).encode("ascii"))


if __name__ == "__main__":
    main()
