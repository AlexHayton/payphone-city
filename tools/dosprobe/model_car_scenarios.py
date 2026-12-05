#!/usr/bin/env python3
"""Stage the model-car (START_MODEL / DO_MODEL / RETURN_CONTROL) probe on the
camera_runway map (docs/M6B_PROBES.md, model car).

The player starts on foot at the north flank of a parked van (model 46, as
[202]'s and [203]'s RC frenzies use) at (34,128), facing east down the
all-road runway. A trigger on his block enables nine DAMAGE_TRIGs tiling the
runway east of the van, starts watchers on the van and two Bulldogs, then
runs START_MODEL with three model cars and DO_MODEL. Every outcome pays a
distinct amount, so the final score says which happened:

          1  the van was wrecked
         10  the Bulldog 3 blocks south of the van was wrecked
         20  the Bulldog 3 blocks north of the van was wrecked
        100  START_MODEL took p2 (the session began)
   N * 1000  DAMAGE_TRIG N (centre x = 35 + 5N, y 128, radius 2) fired
     10,000  DO_MODEL took p3 (the last model car spent)
    100,000  RETURN_CONTROL took p2 (300,000: p3)

    ppc-tool probe-overlay camera_runway --out tools/dosprobe/build/overlays/camera_runway
    model_car_scenarios.py tools/dosprobe/build/overlays/model_car_runway
"""

import argparse
from pathlib import Path
import shutil


def main():
    here = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("out", type=Path)
    parser.add_argument("--runway", type=Path, default=here / "build/overlays/camera_runway")
    parser.add_argument("--cars", type=int, default=3, help="START_MODEL's p5")
    parser.add_argument("--van", type=int, default=46, help="The parked car's model")
    args = parser.parse_args()

    # Cars before the player (docs/M6B_PROBES.md, declaration gotchas).
    declarations = [
        f"1 1 (34,128,4) PARKED {args.van} 256",
        "3 1 (34,131,4) PARKED 31 256",
        "4 1 (34,125,4) PARKED 31 256",
        "5 (34,128,4) DUMMY 0 0",
        "2 1 (34,127,4) PLAYER 1 512",
        "9 (34,127,4) TRIGGER 100 0",
    ]
    commands = ["0 DONOWT 0 0 0 0 0", "100 DISABLE 9 0 0 0 0"]
    for n in range(1, 10):
        declarations.append(f"{40 + n} ({35 + 5 * n},128,4) DAMAGE_TRIG {200 + 10 * n} 2")
        commands.append(f"{100 + n} ENABLE {40 + n} 0 0 0 0")
        commands.extend([
            f"{200 + 10 * n} DISABLE {40 + n} 0 0 0 0",
            f"{201 + 10 * n} ARROW_OFF 0 -1 0 0 {1000 * n}",
        ])
    commands.extend([
        "110 KICKSTART 150 0 0 0 0",
        "111 KICKSTART 160 0 0 0 0",
        "112 KICKSTART 170 0 0 0 0",
        f"113 START_MODEL 5 114 0 -1 {args.cars}",
        "114 ARROW_OFF 0 115 0 0 100",
        "115 DO_MODEL 113 -1 120 -1 0",
        "120 ARROW_OFF 0 121 0 0 10000",
        "121 RETURN_CONTROL 113 122 123 0 0",
        "122 ARROW_OFF 0 -1 0 0 100000",
        "123 ARROW_OFF 0 -1 0 0 300000",
        "150 IS_GOAL_DEAD 1 151 150 0 0",
        "151 ARROW_OFF 0 -1 0 0 1",
        "160 IS_GOAL_DEAD 3 161 160 0 0",
        "161 ARROW_OFF 0 -1 0 0 10",
        "170 IS_GOAL_DEAD 4 171 170 0 0",
        "171 ARROW_OFF 0 -1 0 0 20",
    ])
    commands.sort(key=lambda c: int(c.split()[0]))

    lines = [
        "[1]", "", "Probe Model Car, 22, test.cmp, 0,", "100 1 1 1 1 0", "",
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
