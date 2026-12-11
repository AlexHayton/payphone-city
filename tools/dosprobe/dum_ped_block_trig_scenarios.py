#!/usr/bin/env python3
"""Stage the DUM_PED_BLOCK_TRIG probe on the camera_runway map
(docs/M6B_PROBES.md, DUM_PED_BLOCK_TRIG).

The player starts on foot at (72,128). A trigger on his block makes two men
of type 0, as [103]'s patrol `9500 FUTUREPED 0 0` is made (`31001 PED_ON 9500
0 0 0 0`). It ENABLEs E only and walks each man 12 blocks west to a DUMMY,
through the square of one DUM_PED_BLOCK_TRIG of radius 2:

    P1 at block (66,124), walks to D1 (54,124) through U (60,124)
    P2 at block (66,132), walks to D2 (54,132) through E (60,132)
    U  on P1, never ENABLEd: its line disables it and pays 1,000
    E  on P2, ENABLEd:       its line disables it and pays 10,000

As [103]'s `747 DUM_PED_BLOCK_TRIG 2440 2 741`, which no line ENABLEs, U
tells whether the kind starts armed. The man's block in the dump where each
score first shows tells where the square's edge is (block 62 if it is a
Chebyshev square of radius 2 measured from his block).

    ppc-tool probe-overlay camera_runway --out tools/dosprobe/build/overlays/camera_runway
    dum_ped_block_trig_scenarios.py tools/dosprobe/build/overlays/dum_ped_block_trig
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
        f"30 ({px(66)},{px(124)},256) FUTUREPED 0 0",
        f"31 ({px(66)},{px(132)},256) FUTUREPED 0 0",
        "50 (54,124,4) DUMMY 0 0",
        "51 (54,132,4) DUMMY 0 0",
        "40 (60,124,4) DUM_PED_BLOCK_TRIG 300 2 30",
        "41 (60,132,4) DUM_PED_BLOCK_TRIG 400 2 31",
    ]
    commands = [
        "0 DONOWT 0 0 0 0 0",
        "100 DISABLE 9 0 0 0 0",
        "101 PED_ON 30 0 0 0 0",
        "102 PED_ON 31 0 0 0 0",
        "103 ENABLE 41 0 0 0 0",
        "104 SET_PED_SPEED 30 0 0 2 0",
        "105 SET_PED_SPEED 31 0 0 2 0",
        "106 PED_SENDTO 50 0 0 30 0",
        "107 PED_SENDTO 51 -1 0 31 0",
        "300 DISABLE 40 0 0 0 0",
        "301 ARROW_OFF 0 -1 0 0 1000",
        "400 DISABLE 41 0 0 0 0",
        "401 ARROW_OFF 0 -1 0 0 10000",
    ]
    lines = [
        "[1]", "", "Probe Dum Ped Block Trig, 22, test.cmp, 0,", "100 1 1 1 1 0", "",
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
