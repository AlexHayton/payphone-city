"""Measure GTA8 London replay captures. Supply the chapter index and burst folder."""
import json
import sys
from pathlib import Path

import numpy as np

from analyze_cutscene import capture, dac, find, fon_glyphs, resolve_data_dir


def locate(frames, glyphs):
    # Match opaque pixels at a few offsets, then check the entire mask.
    for f in frames:
        pixels = f.view("V3").reshape(480, 640)
        for rgb, mask in glyphs:
            h, w = mask.shape
            yy, xx = np.nonzero(mask)
            colors = rgb.astype("u1").view("V3").reshape(h, w)
            y, x = np.where(pixels == colors[yy[0], xx[0]])
            y, x = y - yy[0], x - xx[0]
            valid = (x >= 0) & (y >= 0) & (y <= 480-h) & (x <= 640-w)
            y, x = y[valid], x[valid]
            for dy, dx in zip(yy[::50], xx[::50]):
                keep = pixels[y+dy, x+dx] == colors[dy, dx]
                y, x = y[keep], x[keep]
                if not len(x):
                    break
            for a, b in zip(y, x):
                if np.array_equal(f[a+yy, b+xx], rgb[yy, xx]):
                    return int(b), int(a)
    return None


def measure(index, folder):
    uk = find(find(resolve_data_dir(None), "GTADATA"), "UK")
    ticks = capture(folder, "scene")
    def read(i):
        data = (folder / f"scene_{i:04}.ppm").read_bytes()
        return np.frombuffer(data, "u1")[-921600:].reshape(480, 640, 3)
    stem = f"CUT{index % 4}"
    pal = dac(np.fromfile(find(uk, stem+".ACT"), "u1").reshape(256, 3)).astype("u1")
    still = pal[np.fromfile(find(uk, stem+".RAT"), "u1").reshape(480, 640)]
    samples = [read(i) for i in list(ticks)[10::17]]
    overlays, boxes = [], []
    for k in range(10):
        try:
            glyphs = fon_glyphs(find(uk, f"{stem}{k}T.FON"))
        except StopIteration:
            break
        pos = locate(samples, glyphs)
        print(k, pos, flush=True)
        if pos is None:
            continue
        assert k == len(boxes), "missing intermediate overlay"
        x, y = pos
        h, w = glyphs[0][1].shape
        base = still[y:y+h, x:x+w]
        choices = [base] + [np.where(m[..., None], rgb, base).astype("u1") for rgb, m in glyphs]
        boxes.append((x, y, w, h, np.stack(choices)))
        overlays.append(dict(x=x, y=y, font=k, steps=[]))
    cues, prev, start = [], None, None
    errors = [0]*len(boxes)
    hidden = []
    for i, tick in ticks.items():
        f = read(i)
        if not np.array_equal(f[50:400:40, 20], still[50:400:40, 20]):
            continue
        if start is None:
            start = tick
        t = tick - start
        for k, (x, y, w, h, choices) in enumerate(boxes):
            diff = np.count_nonzero(choices != f[y:y+h, x:x+w], axis=(1,2,3))
            g = int(diff.argmin())
            errors[k] += int(diff[g] > 0)
            steps = overlays[k]["steps"]
            value = g-1 if g else None
            if not steps or steps[-1][1] != value:
                steps.append([t, value])
        band = f[440:475]
        sig = int(np.count_nonzero(band != still[440:475]))
        if sig != prev and sig:
            cues.append((t, sig))
        if prev and not sig:
            hidden.append(t)
        prev = sig
    print("duration", t, "steps", [len(o["steps"]) for o in overlays], "errors", errors, "cues", cues[:25], "hidden", hidden)
    assert not any(errors) and len(cues) == [4,7,7,10,4][index]
    out = dict(scene=index, overlays=overlays, subtitles_ms=[c[0] for c in cues], end_ms=t)
    out["hidden"] = hidden
    (folder/"timing.json").write_text(json.dumps(out))


if __name__ == "__main__":
    measure(int(sys.argv[1]), Path(sys.argv[2]))
