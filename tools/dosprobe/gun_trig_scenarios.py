#!/usr/bin/env python3
"""Stage the GUN_TRIG probe on the camera_runway map (docs/M6B_PROBES.md,
GUN_TRIG).

The player starts on foot at (72,128) facing west down the all-road runway.
A trigger on his block enables two GUN_TRIGs west of him, each of radius 2
(the stock radii are 2 and 3):

    A at (60,128): its line pays 1,000
    B at (40,128): its line pays 10,000

`gun_trig.probe` then runs into A and stands, punches, and fires the pistol
there; runs on to six blocks short of B and fires west so the bullets fly
into B's square; and finally runs into B and fires. The score after each
step says which act set each trigger off.

    ppc-tool probe-overlay camera_runway --out tools/dosprobe/build/overlays/camera_runway
    gun_trig_scenarios.py tools/dosprobe/build/overlays/gun_trig
"""

import argparse
from pathlib import Path
import shutil


def main():
    here = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("out", type=Path)
    parser.add_argument("--runway", type=Path, default=here / "build/overlays/camera_runway")
    args = parser.parse_args()

    declarations = [
        "2 1 (72,128,4) PLAYER 0 768",
        "9 (72,128,4) TRIGGER 100 0",
        "20 (60,128,4) GUN_TRIG 300 2",
        "21 (40,128,4) GUN_TRIG 400 2",
    ]
    commands = [
        "0 DONOWT 0 0 0 0 0",
        "100 DISABLE 9 0 0 0 0",
        "101 ENABLE 20 0 0 0 0",
        "102 ENABLE 21 -1 0 0 0",
        "300 DISABLE 20 0 0 0 0",
        "301 ARROW_OFF 0 -1 0 0 1000",
        "400 DISABLE 21 0 0 0 0",
        "401 ARROW_OFF 0 -1 0 0 10000",
    ]
    lines = [
        "[1]", "", "Probe Gun Trig, 22, test.cmp, 0,", "100 1 1 1 1 0", "",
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
