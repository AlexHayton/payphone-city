"""Master art generator for the Windy City (1993 Chicago) original campaign.

Run with:
    python3 tools/windy_gen/gen_art.py
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC_DIR = ROOT / "campaigns" / "windy_city" / "src"

sys.path.insert(0, str(Path(__file__).resolve().parent))

from art_menu import generate_fonts, generate_menu_art
from art_sprites import generate_objects
from png_io import read_png, write_text_file


def verify_manifest_tiles(tiles_dir: Path) -> list[str]:
    """Read existing Nano Banana tile PNG paths from tiles/manifest.json."""
    manifest = json.loads((tiles_dir / "manifest.json").read_text())
    return [
        str(tiles_dir / entry["file"])
        for bank in ("side", "lid", "aux")
        for entry in manifest[bank]
    ]


def verify_manifest_cars(cars_dir: Path) -> list[str]:
    """Read existing Nano Banana car, delta, and El train PNG paths."""
    manifest = json.loads((cars_dir / "manifest.json").read_text())
    out: list[str] = []
    for v in manifest["vehicles"]:
        out.append(str(cars_dir / v["file"]))
        for df in v["deltas"]:
            out.append(str(cars_dir / df))
    for t in manifest["train"]:
        out.append(str(cars_dir / t["file"]))
    return out


def verify_manifest_peds(peds_dir: Path) -> list[str]:
    """Read existing Nano Banana ped PNG paths from peds/manifest.json."""
    manifest = json.loads((peds_dir / "manifest.json").read_text())
    return [str(peds_dir / fr["file"]) for fr in manifest["frames"]]

EXPECTED_MENU_FILES = (
    [f"F_LOGO{i}.png" for i in range(8)]
    + ["F_LOWER0.png", "F_LOWER1.png"]
    + [f"F_PLAY{i}.png" for i in range(1, 9)]
    + ["F_PLAYN.png", "F_BMG.png", "F_DMA.png"]
)


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate Windy City art assets.")
    parser.add_argument(
        "--force",
        action="store_true",
        help="Overwrite existing generated art and manifest files.",
    )
    parser.add_argument(
        "--force-menu",
        action="store_true",
        help="Regenerate procedural menu PNGs even if custom menu art already exists.",
    )
    args = parser.parse_args()

    force_all = args.force
    force_menu = args.force or args.force_menu
    existing_before = {str(p) for p in SRC_DIR.rglob("*.png")}

    menu_dir = SRC_DIR / "menu"
    existing_menu = [menu_dir / name for name in EXPECTED_MENU_FILES]
    if not force_menu and all(p.is_file() for p in existing_menu):
        menu_files = [str(p) for p in existing_menu]
    else:
        menu_files = generate_menu_art(menu_dir, overwrite=force_menu)
    font_files = generate_fonts(SRC_DIR / "fonts", overwrite=force_all)
    tile_files = verify_manifest_tiles(SRC_DIR / "tiles")
    car_files = verify_manifest_cars(SRC_DIR / "sprites" / "cars")
    ped_files = verify_manifest_peds(SRC_DIR / "sprites" / "peds")
    obj_files = generate_objects(SRC_DIR / "sprites" / "objects", overwrite=force_all)

    all_pngs = menu_files + font_files + tile_files + car_files + ped_files + obj_files
    created = [p for p in all_pngs if p not in existing_before]
    preserved_assets = set(tile_files) | set(car_files) | set(ped_files)
    if force_all:
        written_set = set(all_pngs) - preserved_assets
    else:
        written_set = set(created) | (set(menu_files) if force_menu else set())
    preserved_count = len(all_pngs) - len(written_set)

    for p in all_pngs:
        w, h, rgba = read_png(p)
        if w <= 0 or h <= 0 or len(rgba) != w * h * 4:
            raise RuntimeError(f"PNG verification failed for {p}")

    manifests = {
        "fonts": "fonts/manifest.json",
        "tiles": "tiles/manifest.json",
        "cars": "sprites/cars/manifest.json",
        "peds": "sprites/peds/manifest.json",
        "objects": "sprites/objects/manifest.json",
    }
    for rel in manifests.values():
        json.loads((SRC_DIR / rel).read_text())

    summary = {
        "campaign": "windy_city",
        "license": "100% original procedural art",
        "counts": {
            "menu": len(menu_files),
            "fonts": len(font_files),
            "tiles": len(tile_files),
            "cars_and_train": len(car_files),
            "peds": len(ped_files),
            "objects_and_hud": len(obj_files),
            "total_pngs": len(all_pngs),
        },
        "manifests": manifests,
    }
    art_manifest_path = SRC_DIR / "art_manifest.json"
    existing_counts = None
    if art_manifest_path.is_file():
        try:
            existing_counts = json.loads(art_manifest_path.read_text()).get("counts")
        except Exception:
            existing_counts = None
    write_text_file(
        art_manifest_path,
        json.dumps(summary, indent=2) + "\n",
        overwrite=bool(
            force_all or force_menu or created or existing_counts != summary["counts"]
        ),
    )
    print(
        f"Generated {len(written_set)} PNGs and preserved {preserved_count} existing PNGs "
        f"({len(all_pngs)} verified) under {SRC_DIR}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
