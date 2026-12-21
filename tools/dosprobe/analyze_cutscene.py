#!/usr/bin/env python3
"""Read a chapter cut-scene's lip-sync overlays and subtitles out of a burst
capture, and write ppc-app's table of them.

The captures come from `scripts/briefing_lipsync.probe` (CUT0) and
`scripts/briefing_lipsync<n>.probe` (CUT1-5, with the overlay
`build/overlays/briefing_all`, which `career` stages: the game's own
`PLAYER_A.DAT` with slot 0's six chapters unlocked and seen), a frame every 30 ms through the replayed
scene. For each `CUT<n><k>T.FON` (the transparent variants, the ones GTA8
draws) this finds where its glyphs sit on the screen, then which glyph, or
none, each frame shows; and when the subtitle line changes.

    analyze_cutscene.py career --out build/overlays/briefing_all
    analyze_cutscene.py measure --scene 0 --capture DIR --prefix lipsync --out cut0.json
    analyze_cutscene.py emit cut0.json ... cut5.json > ../../crates/ppc-app/src/cutscene/timeline.rs

Needs numpy, scipy and Pillow. Payphone City, MIT.
"""

import argparse
import itertools
import json
import pathlib
import re
import struct
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from run import resolve_data_dir  # noqa: E402

# A frame region within this mean squared difference of a glyph shows it.
DRAWN = 4.0
EXACT = 0.5


def dac(c):
    """The VGA DAC's 6-bit colour widened to 8 bits, as GTA8 shows it."""
    c = c.astype(np.int64)
    return ((c & 0xFC) | (c >> 6)).astype(np.float64)


def fon_glyphs(path):
    b = path.read_bytes()
    count, height, at, out = b[0], b[1], 2, []
    raw = []
    for _ in range(count):
        w = b[at]
        raw.append((w, b[at + 1 : at + 1 + w * height]))
        at += 1 + w * height
    pal = dac(np.frombuffer(b[at : at + 768], np.uint8).reshape(256, 3))
    for w, px in raw:
        idx = np.frombuffer(px, np.uint8).reshape(height, w)
        out.append((pal[idx], (idx != 0).astype(np.float64)))
    return out


def find(gtadata, name):
    return next(p for p in gtadata.iterdir() if p.name.upper() == name.upper())


def capture(cap, prefix):
    ticks = {}
    for line in (cap / "probe.log").read_text().splitlines():
        m = re.search(rf"burst {re.escape(prefix)}_(\d+)\.ppm .* tick=(\d+)", line)
        if m:
            ticks[int(m.group(1))] = int(m.group(2))
    return ticks


def load(cap, prefix, i):
    from PIL import Image
    return np.asarray(Image.open(cap / f"{prefix}_{i:04d}.ppm").convert("RGB")).astype(np.float64)


def msd_map(f, rgb, m):
    """Mean squared difference of a masked glyph at every place in `f`."""
    from scipy.signal import fftconvolve
    total = 0
    for c in range(3):
        fc, gc = f[..., c], rgb[..., c] * m
        total = total + (
            fftconvolve(fc * fc, m[::-1, ::-1], "valid")
            - 2 * fftconvolve(fc, gc[::-1, ::-1], "valid")
            + (gc * gc).sum()
        )
    return total / max(m.sum(), 1) / 3


def msd_at(f, rgb, m, x, y):
    h, w = m.shape
    return float((((f[y : y + h, x : x + w] - rgb) ** 2).sum(axis=2) * m).sum() / m.sum() / 3)


def measure(args):
    gtadata = find(resolve_data_dir(args.data), "GTADATA")
    cap = pathlib.Path(args.capture)
    ticks = capture(cap, args.prefix)
    idx = sorted(ticks)
    frames = {i: load(cap, args.prefix, i) for i in idx}
    samples = [frames[i] for i in idx[len(idx) // 10 :: max(1, len(idx) // 12)][:10]]

    overlays = []
    for k in range(10):
        try:
            path = find(gtadata, f"CUT{args.scene}{k}T.FON")
        except StopIteration:
            break
        gl = fon_glyphs(path)
        best = None
        for f in samples:
            for rgb, m in gl:
                mp = msd_map(f, rgb, m)
                y, x = np.unravel_index(np.argmin(mp), mp.shape)
                if best is None or mp[y, x] < best[0]:
                    best = (float(mp[y, x]), int(x), int(y))
        # CUT0's eyes cover the top of its mouth, so the mouth is never exact.
        if best[0] > DRAWN:
            sys.exit(f"CUT{args.scene}{k}T: no place found (msd {best[0]:.2f})")
        overlays.append({"x": best[1], "y": best[2], "glyphs": gl})

    # Each frame against the still with the overlays drawn on it in file order
    # (a later one on top). Overlays whose boxes overlap are judged together,
    # every combination of their glyphs (or none) composed and compared.
    pal = dac(np.frombuffer(find(gtadata, f"CUT{args.scene}.ACT").read_bytes(), np.uint8).reshape(256, 3))
    still = pal[np.frombuffer(find(gtadata, f"CUT{args.scene}.RAT").read_bytes(), np.uint8).reshape(480, 640)]
    boxes = []
    for o in overlays:
        h, w = o["glyphs"][0][1].shape
        boxes.append((o["x"], o["y"], o["x"] + w, o["y"] + h))
    groups = []
    for k, b in enumerate(boxes):
        hit = [g for g in groups if any(
            b[0] < boxes[j][2] and boxes[j][0] < b[2] and b[1] < boxes[j][3] and boxes[j][1] < b[3] for j in g)]
        merged = sorted({k}.union(*hit))
        groups = [g for g in groups if g not in hit] + [merged]
    readings = []
    for i in idx:
        f = frames[i]
        row = [None] * len(overlays)
        for g in groups:
            x0, y0 = min(boxes[k][0] for k in g), min(boxes[k][1] for k in g)
            x1, y1 = max(boxes[k][2] for k in g), max(boxes[k][3] for k in g)
            region, base = f[y0:y1, x0:x1], still[y0:y1, x0:x1]
            best = None
            for combo in itertools.product(*[range(len(overlays[k]["glyphs"]) + 1) for k in g]):
                img = base.copy()
                for k, c in zip(g, combo):
                    if c:
                        rgb, m = overlays[k]["glyphs"][c - 1]
                        bx, by = boxes[k][0] - x0, boxes[k][1] - y0
                        sub = img[by : by + m.shape[0], bx : bx + m.shape[1]]
                        sub[m > 0] = rgb[m > 0]
                d = float(((region - img) ** 2).mean())
                if best is None or d < best[0]:
                    best = (d, combo)
            for k, c in zip(g, best[1]):
                row[k] = (None if c == 0 else c - 1, best[0])
        readings.append((ticks[i], row))

    # The scene runs from the first frame every overlay matches to the last:
    # the frame before is torn, the still half drawn over the map.
    shown = [all(d < EXACT for _, d in row) for _, row in readings]
    first, last = shown.index(True), len(shown) - 1 - shown[::-1].index(True)
    t0 = readings[first][0]
    worst = max(d for _, row in readings[first + 1 : last] for _, d in row)
    steps = []
    for k in range(len(overlays)):
        seq, cur = [], "start"
        for t, row in readings[first : last + 1]:
            g = row[k][0]
            if g != cur:
                seq.append([t - t0, g])
                cur = g
        steps.append(seq)

    cues, prev = [], None
    for i in idx[first : last + 1]:
        band = frames[i][420:452]
        yellow = (band[..., 0] > 180) & (band[..., 1] > 150) & (band[..., 2] < 90)
        cols = np.where(yellow.any(axis=0))[0]
        sig = (int(cols[0]), int(cols[-1])) if len(cols) else None
        if sig != prev:
            cues.append([ticks[i] - t0, sig])
            prev = sig
    cues = [t for t, s in cues if s is not None]

    out = {
        "scene": args.scene,
        "end_ms": readings[last][0] - t0,
        "overlays": [{"x": o["x"], "y": o["y"], "steps": s} for o, s in zip(overlays, steps)],
        "subtitles_ms": cues,
    }
    pathlib.Path(args.out).write_text(json.dumps(out))
    print(
        f"CUT{args.scene}: {out['end_ms']} ms, overlays "
        + ", ".join(f"({o['x']},{o['y']}) {len(o['steps'])} steps" for o in out["overlays"])
        + f", subtitles at {cues}; worst frame msd {worst:.2f}"
    )


def career(args):
    """Stage `PLAYER_A.DAT` with slot 0 current and its chapters all open and seen."""
    src = find(find(resolve_data_dir(args.data), "GTADATA"), "PLAYER_A.DAT")
    b = bytearray(src.read_bytes())
    if len(b) != 0x3F1:
        sys.exit(f"{src}: {len(b)} bytes, not GTA's 0x3f1")
    slot = 0x168  # ppc-formats/src/career.rs: slots of 0x4f from 0x168
    struct.pack_into("<6i", b, slot + 0x0F, *[0] * 6)  # best: unlocked
    struct.pack_into("<6i", b, slot + 0x37, *[1] * 6)  # seen
    b[0x3E0] = 0  # current slot
    out = pathlib.Path(args.out) / "GTADATA" / "PLAYER_A.DAT"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(b)
    print(f"wrote {out}")


def emit(args):
    scenes = sorted((json.loads(pathlib.Path(p).read_text()) for p in args.json), key=lambda s: s["scene"])
    if [s["scene"] for s in scenes] != list(range(len(scenes))):
        sys.exit("emit wants scenes 0, 1, 2, ... in full")
    w = print
    if args.london:
        w("//! Measured with measure_london.py in GTA8_UK (0-3) and GTA8_61 (4).")
        w("//! Generated by analyze_cutscene.py emit --london. Do not edit by hand.")
    else:
        header(w)
    w("")
    w("use super::{NONE, Overlay, Scene};")
    w("")
    w(f"pub const SCENES: [Scene; {len(scenes)}] = [")
    for s in scenes:
        emit_scene(w, s)
    w("];")
    if args.london:
        w("pub const HIDDEN: [&[u32]; 5] = [")
        for s in scenes:
            w(f"    &{s['hidden']},")
        w("];")


def header(w):
    w("//! The cut-scenes' lip-sync overlays and subtitle cues, measured in GTA8.EXE.")
    w("//!")
    w("//! Generated by `tools/dosprobe/analyze_cutscene.py emit` from burst captures")
    w("//! of `tools/dosprobe/scripts/briefing_lipsync*.probe` (a frame every 30 ms;")
    w("//! times are from the still's first frame, give or take one capture).")
    w("//! Do not edit by hand.")


def emit_scene(w, s):
    w(f"    // CUT{s['scene']}")
    w("    Scene {")
    w(f"        subtitles_ms: &{s['subtitles_ms']},".replace("'", ""))
    w("        overlays: &[")
    for o in s["overlays"]:
        w(f"            Overlay {{ x: {o['x']}, y: {o['y']}, steps: &[")
        line = "                "
        for t, g in o["steps"]:
            item = f"({t}, {'NONE' if g is None else g}), "
            if len(line) + len(item) > 99:
                w(line.rstrip())
                line = "                "
            line += item
        w(line.rstrip())
        w("            ] },")
    w("        ],")
    w("    },")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    m = sub.add_parser("measure")
    m.add_argument("--data", help="Game folder containing GTADATA/ (default as run.py)")
    m.add_argument("--scene", type=int, required=True)
    m.add_argument("--capture", required=True, help="The probe's --out directory")
    m.add_argument("--prefix", required=True, help="The burst's prefix")
    m.add_argument("--out", required=True)
    e = sub.add_parser("emit")
    e.add_argument("--london", action="store_true")
    e.add_argument("json", nargs="+")
    c = sub.add_parser("career")
    c.add_argument("--data", help="Game folder containing GTADATA/ (default as run.py)")
    c.add_argument("--out", required=True, help="The overlay directory to stage into")
    args = ap.parse_args()
    {"measure": measure, "emit": emit, "career": career}[args.cmd](args)


if __name__ == "__main__":
    main()
