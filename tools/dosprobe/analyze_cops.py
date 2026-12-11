#!/usr/bin/env python3
"""Sample and read GTA8.EXE's cars while the police come (docs/M6B_PROBES.md,
police spawning).

    analyze_cops.py calibrate OUT.probe [--car]
    analyze_cops.py pages DUMP.bin
    analyze_cops.py prepare OUT.probe [--car] [--samples N] [--start MS] --pages SPEC
    analyze_cops.py measure RUN_DIR --spot X,Y [--stations "x,y;x,y"]

The pool is 225 records of 0x295 bytes at data address 0x144168 (gta8.py), the
wanted level (heads) at data 0x3ba5c4. Where they sit in physical memory
differs from level to level (the arena's pages are not NYC's), so `calibrate`
writes a probe that boots and takes one whole-RAM dump, `pages` reads that
dump and prints the SPEC for the same overlay, and `prepare` writes a probe
that dumps those pages every 171 ms (four game frames).

`measure` prints, for a run: the heads over time; every car that appears
(model, block, heading, distance from the player and from each station, on his
screen or not); and every car that goes. The player does not move, so he is
the spot given. Times are seconds from the first sample.

Payphone City, MIT.
"""

import argparse
import pathlib
import re
import struct
import sys

CARS, CAR_SIZE, CAR_COUNT = 0x144168, 0x295, 225
WANTED = 0x3BA5C4
POOL_BASE = 0x144000  # data address of the first dumped byte
STEP_MS = 171
NYC_STATIONS = [(97, 232), (243, 208), (65, 163), (180, 36), (28, 38), (133, 10)]
SCREEN_X, SCREEN_Y = 3.1, 2.0  # blocks either side of him, at rest (108 px a block, 640x400)


def boot(car: bool) -> list[str]:
    lines = ["3500 tap esc 80", "+2000 tap enter 80", "+3000 tap enter 80", "+1500 tap enter 80",
             "17000 shot start"]
    if car:
        lines += ["+50 tap enter 70", "+4500 shot boarded"]
    return lines


def calibrate(out: pathlib.Path, car: bool) -> None:
    out.write_text("\n".join(["# analyze_cops.py calibrate", *boot(car), "22000 memdump cal 0 a00000", "+500 quit"]) + "\n")
    print(f"wrote {out}")


def pages(dump: pathlib.Path) -> None:
    """The SPEC for `prepare`: the pool's physical runs, then the wanted level's."""
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
    import gta8

    ram = gta8.Ram(dump.read_bytes(), gta8.load_data(gta8.find_exe(None)))

    def phys(a: int) -> int:
        lin = a + gta8.DATA_DELTA
        pde = struct.unpack_from("<I", ram.ram, ram.dir + (lin >> 22) * 4)[0]
        pte = struct.unpack_from("<I", ram.ram, (pde & 0xFFFFF000) + ((lin >> 12) & 0x3FF) * 4)[0]
        return (pte & 0xFFFFF000) | (lin & 0xFFF)

    first, last = POOL_BASE, (CARS + CAR_COUNT * CAR_SIZE + 0xFFF) & ~0xFFF
    runs: list[list[int]] = []
    for a in range(first, last, 0x1000):
        p = phys(a)
        if runs and runs[-1][0] + runs[-1][1] == p:
            runs[-1][1] += 0x1000
        else:
            runs.append([p, 0x1000])
    heads = phys(WANTED)
    print(",".join(f"{p:x}:{n:x}" for p, n in runs) + f" heads={heads - 4:x}")


def prepare(out: pathlib.Path, car: bool, samples: int, start: int, spec: str, keys: str = "") -> None:
    pool, heads = spec.split(" heads=") if " heads=" in spec else spec.split("heads=")
    chunks = [c.split(":") for c in pool.strip().strip(",").split(",")]
    lines = ["# analyze_cops.py prepare: dense dumps of the car pool and the wanted level.", *boot(car),
             f"{start} shot first"]
    # --keys "60000 down up;68000 up up": absolute-time key lines slotted between the dumps.
    pending = sorted((int(k.split(" ", 1)[0]), k.split(" ", 1)[1]) for k in keys.split(";") if k.strip())
    for k in range(samples):
        t = start + STEP_MS * k
        while pending and pending[0][0] <= t:
            lines.append(f"{pending[0][0]} {pending[0][1]}")
            pending.pop(0)
        for r, (p, n) in enumerate(chunks):
            lines.append(f"{t if r == 0 else '+0'} memdump c{r}_{k:04d} {p} {n}")
        lines.append(f"+0 memdump w_{k:04d} {heads.strip()} 10")
        if k % 117 == 0:
            lines.append(f"+0 shot s_{k:04d}")
    lines += [f"{start + STEP_MS * samples + 500} shot last", "+300 quit"]
    out.write_text("\n".join(lines) + "\n")
    print(f"wrote {out}: {samples} samples, {STEP_MS * samples / 1000:.0f} s, {len(chunks)} pool runs")


def read_pool(run: pathlib.Path, k: int) -> bytes:
    out, r = b"", 0
    while (run / f"c{r}_{k:04d}.bin").exists():
        out += (run / f"c{r}_{k:04d}.bin").read_bytes()
        r += 1
    return out


def cars_of(pool: bytes) -> dict[int, tuple]:
    """slot -> (model, x, y, angle), for slots in use (position not the 1.0, 1.0 of a spare)."""
    out = {}
    for i in range(CAR_COUNT):
        o = CARS - POOL_BASE + i * CAR_SIZE
        x, y = struct.unpack_from("<ii", pool, o + 0x23C)[0] / (1 << 22), struct.unpack_from("<i", pool, o + 0x240)[0] / (1 << 22)
        if (x, y) == (1.0, 1.0):
            continue
        out[i] = (struct.unpack_from("<H", pool, o + 0x22)[0], x, y, struct.unpack_from("<h", pool, o + 0x74)[0])
    return out


def measure(run: pathlib.Path, spot: tuple[int, int], stations: list[tuple[int, int]]) -> None:
    n = len(list(run.glob("w_*.bin")))
    times = {}
    log = run / "probe.log"
    if log.exists():
        for m in re.finditer(r"memdump w_(\d+) .*tick=(\d+)", log.read_text()):
            times[int(m.group(1))] = int(m.group(2))
    t0 = times.get(0, 0)
    sec = lambda k: (times.get(k, t0 + STEP_MS * k) - t0) / 1000  # noqa: E731
    px, py = spot[0] + 0.5, spot[1] + 0.5
    prev: dict[int, tuple] = {}
    heads = None
    for k in range(n):
        h = struct.unpack_from("<i", (run / f"w_{k:04d}.bin").read_bytes(), 4)[0]
        if h != heads:
            print(f"{sec(k):7.1f} s  heads {heads} -> {h}")
            heads = h
        cur = cars_of(read_pool(run, k))
        if k == 0:
            cops = {i: v for i, v in cur.items() if v[0] == 4}
            print(f"{sec(0):7.1f} s  start: {len(cur)} cars in use, {len(cops)} model-4:")
            for i, (_, x, y, ang) in cops.items():
                print(f"             slot {i:3} at ({x:7.2f},{y:7.2f}) angle {ang:4}; from him ({x - px:+6.1f},{y - py:+6.1f})")
            prev = cur
            continue
        for i, (model, x, y, ang) in cur.items():
            old = prev.get(i)
            if old is None or old[0] != model or abs(old[1] - x) > 8 or abs(old[2] - y) > 8:
                dx, dy = x - px, y - py
                near = min(range(len(stations)), key=lambda s: max(abs(stations[s][0] - x), abs(stations[s][1] - y)))
                sd = max(abs(stations[near][0] - x), abs(stations[near][1] - y))
                view = "ON SCREEN" if abs(dx) <= SCREEN_X and abs(dy) <= SCREEN_Y else "off screen"
                kind = "APPEARS" if old is None else "JUMPS  "
                print(
                    f"{sec(k):7.1f} s  {kind} slot {i:3} model {model:3} at ({x:7.2f},{y:7.2f}) angle {ang:4}; "
                    f"from him ({dx:+6.1f},{dy:+6.1f}) cheb {max(abs(dx), abs(dy)):5.1f}, {view}; "
                    f"station {near} cheb {sd:5.1f}"
                )
        for i in prev:
            if i not in cur:
                print(f"{sec(k):7.1f} s  GONE    slot {i:3} model {prev[i][0]:3} last at ({prev[i][1]:7.2f},{prev[i][2]:7.2f})")
        prev = cur
    chasers = sum(1 for v in prev.values() if v[0] == 4)
    print(f"{sec(n - 1):7.1f} s  end: {len(prev)} cars in use, {chasers} model-4")


def ram(run: pathlib.Path, spot: tuple[int, int], every: int, within: float, only: int | None = None) -> None:
    """Follow the player's car (the model-31 car nearest `spot` at the first sample) and the
    nearest model-4 car: where they are, how fast they move (blocks a second from the position
    change) and how far apart, so a ram and its push show: the gap closing to a car length
    (about 1.5 blocks), the player's speed jumping, the cop's keeping on."""
    n = len(list(run.glob("w_*.bin")))
    times = {}
    log = run / "probe.log"
    if log.exists():
        for m in re.finditer(r"memdump w_(\d+) .*tick=(\d+)", log.read_text()):
            times[int(m.group(1))] = int(m.group(2))
    t0 = times.get(0, 0)
    sec = lambda k: (times.get(k, t0 + STEP_MS * k) - t0) / 1000  # noqa: E731
    first = cars_of(read_pool(run, 0))
    mine = min((i for i, v in first.items() if v[0] == 31), key=lambda i: abs(first[i][1] - spot[0] - 0.5) + abs(first[i][2] - spot[1] - 1.5))
    print(f"player's car: slot {mine} at {first[mine][1:3]}")
    prev = None
    for k in range(n):
        cur = cars_of(read_pool(run, k))
        h = struct.unpack_from("<i", (run / f"w_{k:04d}.bin").read_bytes(), 4)[0]
        if mine not in cur:
            continue
        _, px, py, pa = cur[mine]
        cops = [(i, v) for i, v in cur.items() if v[0] == 4 and (only is None or i == only) and abs(v[1] - px) + abs(v[2] - py) <= 60]
        near = min(cops, key=lambda iv: abs(iv[1][1] - px) + abs(iv[1][2] - py), default=None)
        if prev is not None and k % every == 0:
            dt = (sec(k) - sec(k - every)) or 1.0
            pv = ((px - prev[0]) ** 2 + (py - prev[1]) ** 2) ** 0.5 / dt
            line = f"{sec(k):6.1f}s heads {h} player ({px:7.2f},{py:7.2f}) a{pa:4} {pv:5.2f} b/s"
            if near is not None:
                i, (_, cx, cy, ca) = near
                d = ((cx - px) ** 2 + (cy - py) ** 2) ** 0.5
                if d <= within:
                    pc = prev[2].get(i)
                    cv = ((cx - pc[0]) ** 2 + (cy - pc[1]) ** 2) ** 0.5 / dt if pc else 0.0
                    line += f" | cop slot {i} ({cx:7.2f},{cy:7.2f}) a{ca:4} {cv:5.2f} b/s dist {d:5.2f} d({cx - px:+5.2f},{cy - py:+5.2f})"
            print(line)
        if k % every == 0:
            prev = (px, py, {i: (v[1], v[2]) for i, v in cur.items()})
    print(f"{sec(n - 1):6.1f}s end")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("calibrate")
    p.add_argument("out", type=pathlib.Path)
    p.add_argument("--car", action="store_true")
    sub.add_parser("pages").add_argument("dump", type=pathlib.Path)
    p = sub.add_parser("prepare")
    p.add_argument("out", type=pathlib.Path)
    p.add_argument("--car", action="store_true")
    p.add_argument("--pages", required=True, help="the line `pages` printed")
    p.add_argument("--samples", type=int, default=820)
    p.add_argument("--start", type=int, default=22000)
    p.add_argument("--keys", default="", help='"MS key down up;MS key up up": scripted keys between the dumps')
    p = sub.add_parser("measure")
    p.add_argument("run", type=pathlib.Path)
    p.add_argument("--spot", required=True)
    p.add_argument("--stations", help='"x,y;x,y": the police stations (default NYC\'s)')
    p = sub.add_parser("ram")
    p.add_argument("run", type=pathlib.Path)
    p.add_argument("--spot", required=True)
    p.add_argument("--every", type=int, default=2, help="samples between lines")
    p.add_argument("--within", type=float, default=15.0, help="blocks: show the cop within this")
    p.add_argument("--cop", type=int, help="follow this car slot only")
    args = ap.parse_args()
    if args.cmd == "ram":
        ram(args.run, tuple(int(v) for v in args.spot.split(",")), args.every, args.within, args.cop)
        return 0
    if args.cmd == "calibrate":
        calibrate(args.out, args.car)
    elif args.cmd == "pages":
        pages(args.dump)
    elif args.cmd == "prepare":
        prepare(args.out, args.car, args.samples, args.start, args.pages, args.keys)
    else:
        st = NYC_STATIONS if not args.stations else [tuple(int(v) for v in s.split(",")) for s in args.stations.split(";")]
        measure(args.run, tuple(int(v) for v in args.spot.split(",")), st)
    return 0


if __name__ == "__main__":
    sys.exit(main())
