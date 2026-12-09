"""Slice Nano Banana generated tile sheets into 64x64 RGBA PNGs.

Reads sheet specs from tools/windy_gen/tile_prompts.json and slices each
available sheet PNG/JPG from --sheets-dir (or the artifact directory fallback)
into campaigns/windy_city/src/tiles/. Validates against
campaigns/windy_city/src/tiles/manifest.json.

    python3 tools/windy_gen/slice_tile_sheets.py --skip lid_infield.png
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
PROMPTS_PATH = ROOT / "tools" / "windy_gen" / "tile_prompts.json"
TILES_DIR = ROOT / "campaigns" / "windy_city" / "src" / "tiles"
ARTIFACT_DIR = Path("/Users/alexhayton/.gemini/antigravity/brain/6ea70388-a589-43f0-a67d-d3e34a09097d")
DEFAULT_SHEETS_DIR = ARTIFACT_DIR / "scratch" / "tile_sheets"


def apply_chroma_key(im: Image.Image) -> Image.Image:
    im = im.convert("RGBA")
    px = im.load()
    w, h = im.size
    for y in range(h):
        for x in range(w):
            r, g, b, a = px[x, y]
            # Magenta background key + dark-magenta fringe removal
            if (r > 130 and b > 130 and g < 120 and min(r, b) - g > 28) or (
                min(r, b) - g > 40 and g < 145
            ):
                px[x, y] = (0, 0, 0, 0)
            elif min(r, b) > g + 14:
                # Neutralize residual magenta spill on metal/wire edges
                px[x, y] = (min(r, g + 10), g, min(b, g + 10), a)
    return im


def find_sheet_file(sheet_id: str, sheets_dir: Path) -> Path | None:
    search_dirs = [sheets_dir]
    if sheets_dir != ARTIFACT_DIR:
        search_dirs.append(ARTIFACT_DIR)
    for d in search_dirs:
        if not d.is_dir():
            continue
        for ext in (".png", ".jpg", ".jpeg"):
            exact = d / f"{sheet_id}{ext}"
            if exact.is_file():
                return exact
        matches = []
        for pat in (f"{sheet_id}*.png", f"{sheet_id}*.jpg", f"{sheet_id}*.jpeg"):
            matches.extend(d.glob(pat))
        if matches:
            matches.sort(key=lambda p: p.stat().st_mtime, reverse=True)
            return matches[0]
    return None


def slice_sheet(
    sheet_spec: dict,
    sheet_path: Path,
    out_dir: Path,
    skip: set[str],
) -> list[str]:
    cols = sheet_spec["cols"]
    rows = sheet_spec["rows"]
    inset = float(sheet_spec.get("inset", 0.02))
    chroma_key = bool(sheet_spec.get("chroma_key", False))
    tiles: list[str] = sheet_spec["tiles"]

    im = Image.open(sheet_path).convert("RGBA")
    w, h = im.size
    cell_w = w / cols
    cell_h = h / rows

    written: list[str] = []
    for idx, fname in enumerate(tiles):
        if fname in skip:
            continue
        r = idx // cols
        c = idx % cols
        if r >= rows:
            raise ValueError(f"{sheet_spec['id']}: tile {fname} exceeds {cols}x{rows} grid")
        x0 = c * cell_w + cell_w * inset
        y0 = r * cell_h + cell_h * inset
        x1 = (c + 1) * cell_w - cell_w * inset
        y1 = (r + 1) * cell_h - cell_h * inset
        crop = im.crop((round(x0), round(y0), round(x1), round(y1)))
        if chroma_key:
            crop = apply_chroma_key(crop)
            tile = crop.resize((64, 64), Image.Resampling.NEAREST)
        else:
            tile = crop.resize((64, 64), Image.Resampling.LANCZOS)
        if sheet_spec["id"] == "sheet_01_roads_lanes" and fname == "lid_road_oneway_l.png":
            tile = tile.transpose(Image.Transpose.FLIP_TOP_BOTTOM)
        out_path = out_dir / fname
        tile.save(out_path, format="PNG")
        written.append(fname)
    return written


def main() -> int:
    parser = argparse.ArgumentParser(description="Slice Nano Banana tile sheets into 64x64 tiles.")
    parser.add_argument("--sheets-dir", type=Path, default=DEFAULT_SHEETS_DIR)
    parser.add_argument("--only", nargs="*", help="Only slice sheet IDs matching these names")
    parser.add_argument("--skip", nargs="*", default=[], help="Skip overwriting these tile filenames")
    parser.add_argument("--verify-only", action="store_true", help="Only verify manifest coverage")
    args = parser.parse_args()

    spec = json.loads(PROMPTS_PATH.read_text())
    manifest = json.loads((TILES_DIR / "manifest.json").read_text())
    expected = [e["file"] for bank in ("side", "lid", "aux") for e in manifest[bank]]

    prompt_tiles = [t for s in spec["sheets"] for t in s["tiles"]]
    if len(prompt_tiles) != len(set(prompt_tiles)):
        dups = [t for t in prompt_tiles if prompt_tiles.count(t) > 1]
        raise SystemExit(f"Duplicate tiles in tile_prompts.json: {sorted(set(dups))}")
    if set(prompt_tiles) != set(expected):
        missing = sorted(set(expected) - set(prompt_tiles))
        extra = sorted(set(prompt_tiles) - set(expected))
        raise SystemExit(f"Tile mismatch vs manifest.json: missing={missing}, extra={extra}")

    print(f"Manifest check OK: {len(prompt_tiles)} unique tiles across {len(spec['sheets'])} sheets.")
    if args.verify_only:
        return 0

    skip = set(args.skip)
    total = 0
    for s in spec["sheets"]:
        sid = s["id"]
        if args.only and sid not in args.only:
            continue
        p = find_sheet_file(sid, args.sheets_dir)
        if p is None:
            print(f"MISSING sheet: {sid} (skipped)", file=sys.stderr)
            continue
        written = slice_sheet(s, p, TILES_DIR, skip)
        total += len(written)
        print(f"Sliced {sid} ({p.name}) -> {len(written)} tiles")

    bad = []
    for fname in expected:
        tp = TILES_DIR / fname
        if not tp.is_file():
            bad.append((fname, "missing"))
            continue
        with Image.open(tp) as check_im:
            if check_im.size != (64, 64):
                bad.append((fname, f"size {check_im.size}"))
    if bad:
        print(f"Validation issues ({len(bad)}): {bad[:10]}", file=sys.stderr)
        return 1
    print(f"All {len(expected)} tiles present as 64x64 PNGs ({total} newly sliced).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
