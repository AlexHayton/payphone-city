#!/usr/bin/env python3
"""Time a gunman's shots in a `gang_fire*` probe's frames.

The player stands at the middle of the 640x400 frame. A pistol bullet in
flight is drawn as a 2x2 block of (243,243,243) that moves about 26 screen px
a game frame at rest; nothing else on the probe's road is that colour. Each
bullet is followed from frame to frame. One that first shows `--near` px or
more from the player is a shot (a nearer one is debris or a bullet already
seen). For each shot this prints when it was first seen, the gap from the
last in ms and in game frames (43 ms, as every burst frame is one), and how
close its line came to the player's centre (or `--target`), in screen px
(108 to a block at rest; + to the bullet's right), with where it
was last seen.

    python3 tools/dosprobe/analyze_gunfire.py tools/dosprobe/out/gang_fire_21 [--prefix f]

Payphone City, MIT.
"""

import argparse
import math
import pathlib
import re

import numpy as np
from PIL import Image

BURST_RE = re.compile(r"^probe: burst (\S+)\.ppm (\d+)x(\d+) bpp=\d+ tick=(\d+)$")
FRAME_MS = 300 / 7  # 23.333 frames a second
CENTRE = (320.0, 200.0)


def frames(out: pathlib.Path, prefix: str) -> list[tuple[int, pathlib.Path]]:
    got = []
    for line in (out / "probe.log").read_text(errors="replace").splitlines():
        m = BURST_RE.match(line.strip())
        if m and m.group(1).startswith(prefix + "_") and m.group(2) == "640" and m.group(3) == "400":
            png = out / f"{m.group(1)}.png"
            got.append((int(m.group(4)), png if png.is_file() else out / f"{m.group(1)}.ppm"))
    return got


def marks(img: np.ndarray) -> list[tuple[float, float]]:
    """Centres of the bullet-white blobs below the HUD's top line."""
    body = img[30:, :, :]
    white = (body.min(axis=2) >= 236) & (body.max(axis=2) - body.min(axis=2) <= 6)
    ys, xs = np.nonzero(white)
    pts = sorted(zip(xs.tolist(), (ys + 30).tolist()))
    blobs: list[list[tuple[int, int]]] = []
    for p in pts:
        for b in blobs:
            if any(abs(p[0] - q[0]) <= 2 and abs(p[1] - q[1]) <= 2 for q in b):
                b.append(p)
                break
        else:
            blobs.append([p])
    return [(sum(x for x, _ in b) / len(b), sum(y for _, y in b) / len(b)) for b in blobs if len(b) <= 12]


def miss(track: list[tuple[int, float, float]], at: tuple[float, float]) -> float:
    """How far the bullet's line passes from `at`, signed: positive is to
    the bullet's right (north of a bullet flying west)."""
    (_, x0, y0), (_, x1, y1) = track[0], track[-1]
    dx, dy = x1 - x0, y1 - y0
    n = math.hypot(dx, dy)
    if n == 0:
        return math.hypot(at[0] - x0, at[1] - y0)
    return (dx * (y0 - at[1]) - dy * (x0 - at[0])) / n


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("out", type=pathlib.Path)
    ap.add_argument("--prefix", default="f")
    ap.add_argument("--near", type=float, default=200.0, help="screen px from the player a new bullet must be")
    ap.add_argument("--target", help="X,Y on screen of the man fired at (default the player, 320,200)")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()
    at = tuple(float(v) for v in args.target.split(",")) if args.target else CENTRE

    # A bullet is drawn only on some frames, so a track waits up to
    # GAP frames for its next sighting, within 30 px a frame of travel.
    GAP = 5
    live: list[tuple[int, list[tuple[int, float, float]]]] = []  # (frame index last seen, track)
    done: list[list[tuple[int, float, float]]] = []
    before: list[tuple[float, float]] = []
    for k, (tick, path) in enumerate(frames(args.out, args.prefix)):
        img = np.asarray(Image.open(path).convert("RGB")).astype(int)
        # A mark that has not moved since the last frame is not a bullet.
        found = marks(img)
        seen = [m for m in found if m not in before]
        before = found
        if args.verbose and seen:
            print(f"  {path.name} {tick} " + " ".join(f"({x:.0f},{y:.0f})" for x, y in seen))
        taken = set()
        for x, y in seen:
            best = None
            for j, (last, t) in enumerate(live):
                if j in taken:
                    continue
                _, lx, ly = t[-1]
                d = math.hypot(x - lx, y - ly)
                if 0 < d <= 30 * (k - last) + 15 and (best is None or d < best[0]):
                    best = (d, j)
            if best is not None:
                j = best[1]
                live[j][1].append((tick, x, y))
                live[j] = (k, live[j][1])
                taken.add(j)
            else:
                live.append((k, [(tick, x, y)]))
                taken.add(len(live) - 1)
        done.extend(t for last, t in live if k - last > GAP and len(t) > 1)
        live = [(last, t) for last, t in live if k - last <= GAP]
    done.extend(t for _, t in live if len(t) > 1)

    shots = [t for t in done if math.hypot(t[0][1] - at[0], t[0][2] - at[1]) >= args.near]
    shots.sort(key=lambda t: t[0][0])
    # Two blobs of one bullet (it breaks up as it hits) make one shot.
    shots = [t for j, t in enumerate(shots) if j == 0 or t[0][0] - shots[j - 1][0][0] > 2 * FRAME_MS]
    prev = None
    for t in shots:
        tick, x, y = t[0]
        gap = "" if prev is None else f"  +{tick - prev} ms ({(tick - prev) / FRAME_MS:.1f} frames)"
        _, ex, ey = t[-1]
        print(f"shot {tick} ms from ({x:.0f},{y:.0f}){gap}; line {miss(t, at):+.0f} px off him; last seen ({ex:.0f},{ey:.0f})")
        prev = tick
    print(f"{len(shots)} shots")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
