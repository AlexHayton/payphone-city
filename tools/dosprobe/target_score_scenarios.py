#!/usr/bin/env python3
"""Stage the TARGET_SCORE probe's three overlays (docs/M6B_PROBES.md,
TARGET_SCORE; scripts/target_score.probe).

Each stages Liberty City [1] with a TRIGGER on the player's start block
whose line pays 10,000 after 100 frames and 3 after 200 more:

    target_score_low     declaration 555's TARGET_SCORE cut to 7,001
    target_score_stock   the stock declaration (1,000,000)
    target_score_career  the stock declaration; PLAYER_A.DAT's target
                         (+0x009, 100,000 as shipped) cut to 5,000

and two that pay 1,100,000 at once, past the stock target:

    target_score_big          the stock script: its `8011 SCORE_CHECK
                              1000000` loop should end the level
    target_score_big_nocheck  8011 blanked: only the engine could end it
"""

import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys

HERE = Path(__file__).resolve().parent
PAY = [
    "--add-decl", "9990 (105,119,4) TRIGGER 9990 0",
    "--add-cmd", "9990 SURVIVE 0 0 0 100 10000",
    "--add-cmd", "9991 SURVIVE 0 -1 0 200 3",
]


BIG = [
    "--add-decl", "9990 (105,119,4) TRIGGER 9990 0",
    "--add-cmd", "9990 SURVIVE 0 0 0 100 1100000",
    "--add-cmd", "9991 SURVIVE 0 -1 0 200 3",
]


def overlay(name: str, *extra: str, pay: list[str] = PAY) -> Path:
    out = HERE / "build/overlays" / name
    if out.exists():
        shutil.rmtree(out)
    subprocess.run(
        [sys.executable, str(HERE / "level_overlay.py"), "--section", "1", *pay, *extra,
         "--out", str(out)],
        check=True,
    )
    return out


def main():
    overlay("target_score_low", "--decl", "555=555 1 (0,0,0) TARGET_SCORE 7001 0")
    overlay("target_score_stock")
    out = overlay("target_score_career")
    data = Path(os.environ["PPC_DATA"])
    career = bytearray((data / "GTADATA/PLAYER_A.DAT").read_bytes())
    assert struct.unpack_from("<i", career, 0x009)[0] == 100000
    struct.pack_into("<i", career, 0x009, 5000)
    (out / "GTADATA").mkdir(parents=True, exist_ok=True)
    (out / "GTADATA/PLAYER_A.DAT").write_bytes(career)
    overlay("target_score_big", pay=BIG)
    overlay("target_score_big_nocheck", "--donowt", "8011", pay=BIG)


if __name__ == "__main__":
    main()
