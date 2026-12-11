#!/usr/bin/env python3
"""Restage a GTA probe overlay for London 1969's executables.

`ppc-tool probe-overlay` writes `GTADATA/MISSION.INI` and `GTADATA/TEST.CMP`
for GTA8.EXE. `gta8_uk.exe` reads `GTADATA/UK/MISSUK.INI`, whose header names
its map `uk\\test.cmp`, and London's FXT has no `001area000`, so every
district's sample is set to 2 (docs/M6B_PROBES.md, the London get-in run).

    uk_overlay.py tools/dosprobe/build/overlays/remap_car tools/dosprobe/build/overlays/remap_car_uk
    python3 tools/dosprobe/run.py --exe gta8_uk.exe --overlay tools/dosprobe/build/overlays/remap_car_uk ...
"""

import argparse
from pathlib import Path
import struct

HEADER = 28
DISTRICT = 35
SAMPLE = 4
LONDON_SAMPLE = 2


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("source", type=Path, help="an overlay with GTADATA/MISSION.INI and GTADATA/TEST.CMP")
    parser.add_argument("out", type=Path)
    args = parser.parse_args()

    ini = (args.source / "GTADATA/MISSION.INI").read_bytes()
    if b", test.cmp," not in ini:
        raise SystemExit("the mission file's header does not name test.cmp")
    ini = ini.replace(b", test.cmp,", b", uk\\test.cmp,", 1)

    cmp = bytearray((args.source / "GTADATA/TEST.CMP").read_bytes())
    nav_size = struct.unpack_from("<I", cmp, HEADER - 4)[0]
    if nav_size % DISTRICT != 0:
        raise SystemExit(f"navigation section of {nav_size} bytes is not whole records")
    nav = len(cmp) - nav_size
    for record in range(nav, len(cmp), DISTRICT):
        cmp[record + SAMPLE] = LONDON_SAMPLE

    uk = args.out / "GTADATA/UK"
    uk.mkdir(parents=True, exist_ok=True)
    (uk / "MISSUK.INI").write_bytes(ini)
    (uk / "TEST.CMP").write_bytes(bytes(cmp))
    print(f"uk_overlay: wrote {uk / 'MISSUK.INI'} and {uk / 'TEST.CMP'} ({nav_size // DISTRICT} district(s))")


if __name__ == "__main__":
    main()
