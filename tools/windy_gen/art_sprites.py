"""Original parametric top-down vehicles, El train, peds (0..=188), and props."""

from __future__ import annotations

import json
import math
import random
from pathlib import Path

from font_glyphs import draw_text
from png_io import Color, Image, lerp_color, rgb, write_text_file

# Canonical 8-shade paint ramp for remappable car bodies (exclusive to body paint).
PAINT_RAMP: list[Color] = [
    (68, 8, 14, 255),     # 0: deep crease / seam
    (96, 12, 20, 255),    # 1: dark shadow
    (132, 18, 28, 255),   # 2: panel shadow
    (168, 24, 36, 255),   # 3: midtone dark
    (204, 32, 44, 255),   # 4: base body
    (228, 48, 58, 255),   # 5: lit bevel
    (244, 82, 88, 255),   # 6: roof highlight
    (252, 124, 128, 255), # 7: crisp specular edge
]

# 12 Chicago car colour remaps (name, [hue_deg, light, sat], preview base RGB)
CAR_REMAP_PRESETS = [
    ("Lakefront Crimson", [0, 0, 0], [204, 32, 44]),
    ("Loop Midnight Navy", [215, -25, 10], [34, 58, 118]),
    ("Lincoln Park Emerald", [145, -18, 5], [32, 118, 72]),
    ("Gold Coast Champagne", [42, 25, -35], [198, 178, 134]),
    ("Wabash Charcoal", [210, -30, -85], [68, 74, 84]),
    ("Steel Mill Silver", [205, 35, -90], [174, 182, 192]),
    ("Burnished Copper", [22, -5, 10], [186, 86, 42]),
    ("Electric Teal", [185, 0, 15], [28, 148, 166]),
    ("Syndicate Plum", [285, -18, -10], [98, 42, 112]),
    ("Mustard Gold", [46, 10, 18], [218, 166, 38]),
    ("Ivory Pearl", [45, 55, -75], [230, 226, 214]),
    ("Bordeaux Maroon", [345, -28, 5], [116, 22, 42]),
]

# Canonical pedestrian colour bands for PED_REMAPS.
PED_BANDS = {
    "skin": [(238, 190, 150, 255), (200, 148, 110, 255)],
    "hair": [(86, 50, 30, 255), (52, 30, 18, 255)],
    "jacket": [(68, 184, 236, 255), (44, 152, 212, 255), (28, 108, 164, 255)],
    "trousers": [(76, 92, 132, 255), (52, 64, 96, 255)],
}


def _draw_car_base(
    w: int,
    h: int,
    pal: list[Color],
    hood_y0: int,
    cabin_y0: int,
    cabin_y1: int,
    trunk_y0: int,
    style: str,
) -> Image:
    """Render a south-facing (+y is front/hood) top-down vehicle."""
    img = Image(w, h)
    outline = (14, 16, 20, 255)
    tire = (22, 24, 28, 255)
    glass_d = (28, 46, 68, 255)
    glass_l = (66, 104, 138, 255)
    chrome = (196, 206, 218, 255)
    headlight = (255, 246, 192, 255)
    taillight = (255, 112, 34, 255)

    # Tires slightly recessed along wheel arches (leaving 4px margin for door swing)
    for wy in (10, h - 18):
        img.fill_rect(2, wy, 3, 9, tire)
        img.fill_rect(w - 5, wy, 3, 9, tire)

    # Main body shell (4px side margin so open doors remain visible inside sprite bounds)
    bx0, bw = 4, w - 8
    img.fill_rect(bx0, 2, bw, h - 4, pal[3])
    img.fill_rect(bx0 + 1, 1, bw - 2, h - 2, pal[4])
    # Side shading (lit left/west bevel, shaded right/east edge)
    img.fill_rect(bx0 + 1, 3, 2, h - 6, pal[5])
    img.fill_rect(bx0 + bw - 3, 3, 2, h - 6, pal[2])
    img.draw_rect(bx0, 1, bw, h - 2, outline)

    if style == "boxtruck":
        # Rear cargo box (y=2..trunk_y0) + front cab (trunk_y0..h-2)
        box_h = trunk_y0 - 2
        img.fill_rect(bx0 + 1, 2, bw - 2, box_h, pal[4])
        img.fill_rect(bx0 + 2, 3, bw - 4, box_h - 2, pal[5])
        # Roof ribs on box
        for ry in range(8, trunk_y0 - 4, 8):
            img.fill_rect(bx0 + 3, ry, bw - 6, 2, pal[3])
            img.fill_rect(bx0 + 3, ry + 1, bw - 6, 1, pal[6])
        img.fill_rect(bx0 + 2, 2, bw - 4, 2, (176, 184, 196, 255))  # rear roll-up lip
        # Gap between box and cab
        img.fill_rect(bx0 + 1, trunk_y0, bw - 2, 2, outline)
        # Cab roof + south windshield
        cab_y = trunk_y0 + 3
        img.fill_rect(bx0 + 3, cab_y, bw - 6, h - cab_y - 10, pal[6])
        img.fill_rect(bx0 + 3, h - 13, bw - 6, 5, glass_d)
        img.fill_rect(bx0 + 5, h - 12, bw - 10, 2, glass_l)
        # Side mirrors
        img.fill_rect(2, cab_y + 6, 2, 4, chrome)
        img.fill_rect(w - 4, cab_y + 6, 2, 4, chrome)
    elif style == "van":
        # Full-body surveillance van: rear doors (-y), long roof, south windshield, short hood
        img.fill_rect(bx0 + 3, 5, bw - 6, 3, glass_d)
        img.fill_rect(w // 2, 2, 1, 5, pal[0])  # rear split door seam
        img.fill_rect(bx0 + 3, 9, bw - 6, cabin_y1 - 9, pal[5])
        img.fill_rect(bx0 + 5, 11, bw - 10, cabin_y1 - 13, pal[6])
        # Side tinted surveillance windows
        img.fill_rect(bx0 + 2, 14, 2, 14, glass_d)
        img.fill_rect(bx0 + bw - 4, 14, 2, 14, glass_d)
        # Front windshield & short hood (+y)
        img.fill_rect(bx0 + 3, cabin_y1, bw - 6, 7, glass_d)
        img.fill_rect(bx0 + 5, cabin_y1 + 2, bw - 10, 2, glass_l)
        img.fill_rect(bx0 + 3, hood_y0, bw - 6, h - 4 - hood_y0, pal[4])
        img.fill_rect(bx0 + 5, hood_y0 + 1, bw - 10, max(2, h - 7 - hood_y0), pal[5])
        # Rooftop HVAC vent pod + surveillance radome & twin whip antennas
        img.fill_rect(w // 2 - 5, 14, 10, 10, (44, 50, 58, 255))
        img.draw_rect(w // 2 - 5, 14, 10, 10, (128, 136, 148, 255))
        for vy in (16, 19, 22):
            img.fill_rect(w // 2 - 3, vy, 6, 1, (24, 28, 34, 255))
        img.fill_circle(w // 2, 34, 3.5, (56, 64, 74, 255))
        img.fill_circle(w // 2, 34, 1.5, (206, 216, 228, 255))
        img.fill_rect(bx0 + 4, 12, 1, 16, (172, 182, 194, 255))
        img.fill_rect(bx0 + bw - 5, 12, 1, 16, (172, 182, 194, 255))
    elif style == "bus":
        # Long city transit bus with rear engine grille, roof AC pods & wide windshield
        img.fill_rect(bx0 + 2, 3, bw - 4, h - 14, pal[5])
        img.fill_rect(bx0 + 5, 6, bw - 10, h - 22, pal[6])
        # Rear engine vent slats (-y top)
        for vy in range(4, 9, 2):
            img.fill_rect(bx0 + 5, vy, bw - 10, 1, (38, 44, 52, 255))
        # Side passenger window bands
        for wy in range(14, h - 18, 12):
            img.fill_rect(bx0 + 1, wy, 2, 8, glass_d)
            img.fill_rect(bx0 + bw - 3, wy, 2, 8, glass_d)
        # Roof ribs & twin HVAC pods
        for ry in range(12, h - 20, 10):
            img.fill_rect(bx0 + 6, ry, bw - 12, 1, pal[3])
        for ay in (22, 56):
            img.fill_rect(w // 2 - 8, ay, 16, 16, (186, 194, 204, 255))
            img.draw_rect(w // 2 - 8, ay, 16, 16, (68, 76, 86, 255))
            img.fill_circle(w // 2, ay + 8, 5.0, (44, 50, 58, 255))
        # Emergency roof hatch
        img.fill_rect(w // 2 - 4, 43, 8, 8, (162, 170, 180, 255))
        img.draw_rect(w // 2 - 4, 43, 8, 8, (64, 70, 80, 255))
        # Destination header & split south windshield
        img.fill_rect(bx0 + 5, h - 15, bw - 10, 3, (242, 194, 68, 255))
        img.fill_rect(bx0 + 3, h - 11, bw - 6, 7, glass_d)
        img.fill_rect(bx0 + 5, h - 10, bw - 10, 2, glass_l)
        img.fill_rect(w // 2, h - 11, 1, 7, outline)
        # Side mirrors
        img.fill_rect(2, h - 12, 2, 5, chrome)
        img.fill_rect(w - 4, h - 12, 2, 5, chrome)
    elif style == "ambulance":
        # Ambulance patient box (y=2..45) + cab (y=46..h-3)
        img.fill_rect(bx0 + 2, 3, bw - 4, 42, pal[5])
        img.fill_rect(bx0 + 4, 5, bw - 8, 38, pal[6])
        img.fill_rect(w // 2, 2, 1, 4, (148, 156, 166, 255))  # rear door seam
        # Cab roof + windshield + hood
        img.fill_rect(bx0 + 1, 45, bw - 2, 2, outline)
        img.fill_rect(bx0 + 3, 47, bw - 6, 6, pal[5])
        img.fill_rect(bx0 + 3, 53, bw - 6, 6, glass_d)
        img.fill_rect(bx0 + 5, 54, bw - 10, 2, glass_l)
        img.fill_rect(bx0 + 3, hood_y0, bw - 6, h - 4 - hood_y0, pal[4])
        img.fill_rect(bx0 + 5, hood_y0 + 1, bw - 10, max(2, h - 7 - hood_y0), pal[5])
        # Side mirrors
        img.fill_rect(2, 51, 2, 4, chrome)
        img.fill_rect(w - 4, 51, 2, 4, chrome)
    elif style == "fireengine":
        # Rear hose/equipment body (y=2..75) + forward crew cab (y=76..h-3)
        img.fill_rect(bx0 + 2, 3, bw - 4, 72, pal[4])
        img.fill_rect(bx0 + 4, 5, bw - 8, 68, pal[5])
        # Pump panel & side compartment lockers
        for py in range(14, 70, 14):
            img.fill_rect(bx0 + 1, py, 3, 9, (186, 196, 208, 255))
            img.fill_rect(bx0 + bw - 4, py, 3, 9, (186, 196, 208, 255))
        # Cab divider, crew roof, split windshield & grill hood
        img.fill_rect(bx0 + 1, 75, bw - 2, 2, outline)
        img.fill_rect(bx0 + 3, 77, bw - 6, 13, pal[5])
        img.fill_rect(bx0 + 5, 79, bw - 10, 9, pal[6])
        img.fill_rect(bx0 + 3, 90, bw - 6, 7, glass_d)
        img.fill_rect(bx0 + 5, 91, bw - 10, 2, glass_l)
        img.fill_rect(w // 2, 90, 1, 7, outline)
        img.fill_rect(bx0 + 3, 97, bw - 6, h - 100, pal[4])
        img.fill_rect(2, 86, 2, 5, chrome)
        img.fill_rect(w - 4, 86, 2, 5, chrome)
    else:
        # Rear trunk panel (-y top)
        img.fill_rect(bx0 + 3, 4, bw - 6, cabin_y0 - 4, pal[3])
        img.fill_rect(bx0 + 4, 5, bw - 8, 2, pal[5])
        # Rear window
        rw_h = 5 if style != "muscle" else 7
        img.fill_rect(bx0 + 4, cabin_y0, bw - 8, rw_h, glass_d)
        img.fill_rect(bx0 + 6, cabin_y0 + 1, bw - 12, 2, glass_l)
        # Roof & side windows
        roof_y = cabin_y0 + rw_h
        roof_h = cabin_y1 - roof_y
        img.fill_rect(bx0 + 3, roof_y, bw - 6, roof_h, pal[5])
        img.fill_rect(bx0 + 5, roof_y + 2, bw - 10, max(2, roof_h - 4), pal[6])
        # Side glass strips
        img.fill_rect(bx0 + 2, roof_y + 1, 2, max(2, roof_h - 2), glass_d)
        img.fill_rect(bx0 + bw - 4, roof_y + 1, 2, max(2, roof_h - 2), glass_d)
        # Front windshield (+y side of cabin)
        img.fill_rect(bx0 + 4, cabin_y1, bw - 8, 7, glass_d)
        img.fill_rect(bx0 + 6, cabin_y1 + 2, bw - 12, 2, glass_l)
        # Front hood (+y bottom)
        img.fill_rect(bx0 + 3, hood_y0, bw - 6, h - 4 - hood_y0, pal[4])
        img.fill_rect(bx0 + 5, hood_y0 + 2, bw - 10, max(2, h - 8 - hood_y0), pal[5])
        # Door seam lines
        img.fill_rect(bx0 + 1, roof_y + 2, 1, roof_h + 2, pal[0])
        img.fill_rect(bx0 + bw - 2, roof_y + 2, 1, roof_h + 2, pal[0])
        if style == "muscle":
            # Twin hood scoop / power bulge
            img.fill_rect(w // 2 - 3, hood_y0 + 3, 6, 7, pal[2])
            img.fill_rect(w // 2 - 2, hood_y0 + 4, 4, 4, pal[6])
        elif style == "towncar":
            # Formal vinyl rear quarter & hood ornament
            img.fill_rect(bx0 + 4, roof_y, bw - 8, 5, (38, 40, 48, 255))
            img.fill_rect(w // 2 - 1, h - 5, 2, 2, chrome)

    # Chrome front & rear bumpers
    img.fill_rect(bx0 + 2, 1, bw - 4, 2, chrome)
    img.fill_rect(bx0 + 2, h - 3, bw - 4, 2, chrome)
    # Rear taillights at -y (top)
    img.fill_rect(bx0 + 2, 2, 5, 2, taillight)
    img.fill_rect(bx0 + bw - 7, 2, 5, 2, taillight)
    # Front headlights at +y (bottom)
    img.fill_rect(bx0 + 2, h - 4, 5, 2, headlight)
    img.fill_rect(bx0 + bw - 7, h - 4, 5, 2, headlight)
    return img


def _make_car_deltas(
    base: Image,
    is_cpd: bool = False,
    lightbar_y: int | None = None,
    has_amber_flasher: bool = False,
    windscreen_y: int | None = None,
    door_hinge_y: int | None = None,
) -> list[tuple[str, Image]]:
    """Create the 11 standard deltas (0..=10) + optional emergency lightbar deltas."""
    w, h = base.width, base.height
    dent_d = (36, 38, 42, 255)
    dent_m = (72, 76, 84, 255)
    dent_l = (128, 134, 144, 255)

    def blank() -> Image:
        return Image(w, h)

    # 6 panel dent deltas: FR=0, BL=1, ML=2, FL=3, BR=4, MR=5
    # Facing SOUTH (+y): Left flank = +x (right of PNG), Right flank = -x (left of PNG).
    panel_boxes = [
        ("delta_0_fr", 1, h - 16, 7, 13),
        ("delta_1_bl", w - 8, 3, 7, 13),
        ("delta_2_ml", w - 7, h // 2 - 8, 6, 16),
        ("delta_3_fl", w - 8, h - 16, 7, 13),
        ("delta_4_br", 1, 3, 7, 13),
        ("delta_5_mr", 1, h // 2 - 8, 6, 16),
    ]
    out: list[tuple[str, Image]] = []
    for name, bx, by, bw, bh in panel_boxes:
        d = blank()
        d.fill_rect(bx + 1, by + 1, bw - 2, bh - 2, dent_d)
        d.fill_rect(bx + 2, by + 2, bw - 4, bh - 4, dent_m)
        d.draw_line(bx + 1, by + 2, bx + bw - 2, by + bh - 3, dent_l)
        d.draw_line(bx + bw - 2, by + 3, bx + 2, by + bh - 2, dent_d)
        out.append((name, d))

    # 4 door-open deltas (indices 6..=9) on driver's left (+x, right edge of PNG)
    hinge_y = door_hinge_y if door_hinge_y is not None else int(h * 0.55)
    hinge_x = w - 4
    door_len = 11
    for step, deg in enumerate((16, 34, 52, 70), start=1):
        d = blank()
        ang = math.radians(deg)
        tip_x = min(w - 1, int(round(hinge_x + math.sin(ang) * 5.0)))
        tip_y = max(2, int(round(hinge_y - math.cos(ang) * door_len)))
        d.draw_line(hinge_x - 1, hinge_y, tip_x, tip_y, (16, 18, 22, 255), thickness=3)
        d.draw_line(hinge_x - 1, hinge_y, tip_x, tip_y, (212, 220, 232, 255), thickness=1)
        out.append((f"delta_{5 + step}_door{step}", d))

    # Delta 10: smashed windscreen
    ws = blank()
    wy = windscreen_y if windscreen_y is not None else int(h * 0.56)
    ws.fill_rect(6, wy, w - 12, 6, (44, 58, 74, 255))
    ws.draw_line(7, wy + 1, w - 8, wy + 5, (214, 232, 246, 255))
    ws.draw_line(w - 8, wy + 1, 7, wy + 5, (214, 232, 246, 255))
    ws.draw_line(w // 2, wy, w // 2 + 2, wy + 6, (238, 248, 255, 255))
    out.append(("delta_10_windscreen", ws))

    if is_cpd or lightbar_y is not None:
        ly = lightbar_y if lightbar_y is not None else int(h * 0.43)
        for phase in (1, 2):
            lb = blank()
            red = (255, 48, 48, 255) if phase == 1 else (120, 28, 32, 255)
            if has_amber_flasher:
                sec = (255, 248, 224, 255) if phase == 2 else (196, 98, 28, 255)
            else:
                sec = (54, 152, 255, 255) if phase == 2 else (28, 56, 118, 255)
            lb.fill_rect(7, ly, 7, 4, red)
            lb.fill_rect(w - 14, ly, 7, 4, sec)
            lb.fill_rect(14, ly + 1, w - 28, 2, (240, 246, 255, 255))
            if has_amber_flasher:
                # Rear box corner warning strobes
                lb.fill_rect(6, 3, 4, 3, sec if phase == 1 else red)
                lb.fill_rect(w - 10, 3, 4, 3, red if phase == 1 else sec)
            out.append((f"delta_{10 + phase}_lightbar{phase}", lb))

    return out


def _generate_el_train(cars_dir: Path, *, overwrite: bool = False) -> list[dict]:
    """Generate CTA 2400-series El train segments for SpriteCategory::Train 0..=4."""
    steel = (146, 158, 172, 255)
    steel_hi = (204, 214, 226, 255)
    steel_sh = (92, 102, 116, 255)
    outline = (16, 20, 26, 255)
    stripe_green = (38, 122, 74, 255)
    stripe_brown = (126, 64, 34, 255)
    glass = (26, 38, 54, 255)

    def make_body(is_engine: bool) -> Image:
        w, h = 40, 104
        img = Image(w, h)
        img.fill_rect(2, 0, w - 4, h, steel)
        img.fill_rect(4, 0, w - 8, h, steel_hi)
        img.fill_rect(8, 0, w - 16, h, steel)
        img.draw_rect(2, 0, w - 4, h, outline)
        # Ravenswood CTA side accent stripes
        img.fill_rect(3, 0, 2, h, stripe_green)
        img.fill_rect(w - 5, 0, 2, h, stripe_green)
        img.fill_rect(5, 0, 1, h, stripe_brown)
        img.fill_rect(w - 6, 0, 1, h, stripe_brown)
        # Corrugated roof ribs + twin AC pods
        for ry in range(4, h - 4, 6):
            img.fill_rect(8, ry, w - 16, 1, steel_sh)
        for ay in (20, 68):
            img.fill_rect(11, ay, 18, 14, steel_sh)
            img.draw_rect(11, ay, 18, 14, outline)
            img.fill_circle(20, ay + 7, 4.0, (54, 62, 74, 255))
        # Passenger side door windows
        for dy in (14, 46, 78):
            img.fill_rect(3, dy, 2, 10, glass)
            img.fill_rect(w - 5, dy, 2, 10, glass)
        if is_engine:
            # Lead motor cab roof cowl & pantograph / horn cluster near +y south front
            img.fill_rect(9, h - 22, 22, 18, (64, 72, 84, 255))
            img.draw_rect(9, h - 22, 22, 18, outline)
            img.fill_rect(12, h - 10, 16, 4, (238, 194, 78, 255))  # destination board
        return img

    def make_bogie(kind: str) -> Image:
        w, h = 36, 32
        img = Image(w, h)
        # Rail axle frame & coupler
        img.fill_rect(4, 4, w - 8, h - 8, (48, 54, 64, 255))
        img.draw_rect(4, 4, w - 8, h - 8, outline)
        for wy in (6, 20):
            img.fill_rect(2, wy, 4, 6, (26, 28, 34, 255))
            img.fill_rect(w - 6, wy, 4, 6, (26, 28, 34, 255))
        # Rubber vestibule diaphragm
        img.fill_rect(10, 2, w - 20, h - 4, (68, 72, 80, 255))
        if kind == "nose":
            # South-facing (+y bottom) cowcatcher & glowing headlights
            img.fill_rect(8, h - 5, w - 16, 4, steel_sh)
            img.fill_rect(8, h - 4, 5, 3, (255, 246, 184, 255))
            img.fill_rect(w - 13, h - 4, 5, 3, (255, 246, 184, 255))
            img.fill_rect(15, h - 4, 6, 3, (255, 224, 112, 255))
        elif kind == "tail":
            # North-facing (-y top) red tail marker lamps & coupler
            img.fill_rect(8, 1, 5, 3, (240, 42, 42, 255))
            img.fill_rect(w - 13, 1, 5, 3, (240, 42, 42, 255))
            img.fill_rect(15, 0, 6, 4, (84, 90, 98, 255))
        return img

    entries = [
        (0, "el_body.png", make_body(False)),
        (1, "el_engine.png", make_body(True)),
        (2, "el_bogie.png", make_bogie("mid")),
        (3, "el_tail.png", make_bogie("tail")),
        (4, "el_nose.png", make_bogie("nose")),
    ]
    out_meta = []
    for idx, fname, img in entries:
        img.write_png(cars_dir / fname, overwrite=overwrite)
        out_meta.append({"train_index": idx, "file": fname, "width": img.width, "height": img.height})
    return out_meta


def generate_cars(cars_dir: Path, *, overwrite: bool = False) -> list[str]:
    """Generate all 10 vehicles + deltas + El train segments."""
    cars_dir.mkdir(parents=True, exist_ok=True)
    written: list[str] = []

    # Custom fixed palettes for non-remappable fleet vehicles.
    cpd_pal: list[Color] = [
        (16, 22, 34, 255),
        (24, 38, 68, 255),
        (32, 50, 88, 255),
        (224, 230, 238, 255),
        (238, 242, 248, 255),
        (248, 250, 255, 255),
        (255, 255, 255, 255),
        (250, 252, 255, 255),
    ]
    taxi_pal: list[Color] = [
        (96, 68, 10, 255),
        (146, 102, 16, 255),
        (182, 128, 20, 255),
        (216, 158, 26, 255),
        (238, 178, 34, 255),
        (250, 202, 58, 255),
        (255, 220, 96, 255),
        (255, 236, 148, 255),
    ]
    bus_pal: list[Color] = [
        (52, 58, 66, 255),
        (124, 132, 142, 255),
        (168, 176, 186, 255),
        (206, 212, 220, 255),
        (228, 234, 240, 255),
        (242, 246, 250, 255),
        (252, 254, 255, 255),
        (255, 255, 255, 255),
    ]
    amb_pal: list[Color] = [
        (68, 74, 84, 255),
        (158, 164, 174, 255),
        (198, 204, 212, 255),
        (224, 228, 234, 255),
        (240, 244, 248, 255),
        (248, 250, 254, 255),
        (255, 255, 255, 255),
        (255, 255, 255, 255),
    ]
    fire_pal: list[Color] = [
        (62, 8, 12, 255),
        (98, 12, 18, 255),
        (134, 18, 24, 255),
        (170, 24, 30, 255),
        (204, 30, 38, 255),
        (228, 46, 52, 255),
        (246, 78, 82, 255),
        (254, 118, 120, 255),
    ]

    specs = [
        ("muscle", 32, 64, PAINT_RAMP, 40, 14, 34, 4, "muscle", True),
        ("sedan", 30, 60, PAINT_RAMP, 38, 14, 32, 4, "sedan", True),
        ("towncar", 32, 68, PAINT_RAMP, 44, 15, 37, 4, "towncar", True),
        ("cpd", 30, 62, cpd_pal, 39, 14, 33, 4, "sedan", False),
        ("taxi", 30, 60, taxi_pal, 38, 14, 32, 4, "sedan", False),
        ("boxtruck", 38, 96, PAINT_RAMP, 68, 16, 64, 66, "boxtruck", True),
        ("fedvan", 32, 66, PAINT_RAMP, 56, 8, 49, 4, "van", True),
        ("bus", 38, 104, bus_pal, 96, 10, 92, 4, "bus", False),
        ("ambulance", 32, 70, amb_pal, 59, 6, 46, 46, "ambulance", False),
        ("fireengine", 38, 104, fire_pal, 97, 6, 76, 76, "fireengine", False),
    ]

    car_manifest = []
    for name, w, h, pal, hy0, cy0, cy1, ty0, style, remappable in specs:
        img = _draw_car_base(w, h, pal, hy0, cy0, cy1, ty0, style)
        lightbar_y: int | None = None
        has_amber_flasher = False
        windscreen_y: int | None = None
        door_hinge_y: int | None = None

        if name == "cpd":
            # Chicago CPD dark navy hood (+y) and trunk (-y), white center doors/roof, blue municipal stripe
            img.fill_rect(6, 3, w - 12, cy0 - 3, (26, 42, 78, 255))
            img.fill_rect(6, hy0, w - 12, h - 4 - hy0, (26, 42, 78, 255))
            # Chicago municipal blue flank stripes + roof lightbar housing
            img.fill_rect(5, cy0 + 4, 2, cy1 - cy0 - 2, (62, 168, 224, 255))
            img.fill_rect(w - 7, cy0 + 4, 2, cy1 - cy0 - 2, (62, 168, 224, 255))
            ly = int(h * 0.43)
            img.fill_rect(8, ly, w - 16, 4, (56, 62, 72, 255))
            img.fill_rect(9, ly + 1, 5, 2, (190, 36, 42, 255))
            img.fill_rect(w - 14, ly + 1, 5, 2, (42, 108, 210, 255))
            # Front pushbar on +y bumper
            img.fill_rect(9, h - 2, w - 18, 2, (48, 54, 64, 255))
        elif name == "taxi":
            # Black-and-white checker side trim + glowing roof TAXI topper
            for cy in range(cy0 + 2, cy1 + 2, 3):
                c = (20, 22, 26, 255) if ((cy // 3) % 2 == 0) else (246, 246, 242, 255)
                img.fill_rect(5, cy, 2, 3, c)
                img.fill_rect(w - 7, cy, 2, 3, c)
            ly = int(h * 0.43)
            img.fill_rect(10, ly, w - 20, 4, (255, 240, 148, 255))
            img.draw_rect(10, ly, w - 20, 4, (32, 28, 18, 255))
        elif name == "fedvan":
            windscreen_y = 49
            door_hinge_y = 46
        elif name == "bus":
            # CTA 1990s white/blue/green flank & bumper stripes
            img.fill_rect(5, 6, 2, h - 14, (26, 94, 174, 255))
            img.fill_rect(w - 7, 6, 2, h - 14, (26, 94, 174, 255))
            img.fill_rect(7, 8, 1, h - 18, (34, 146, 84, 255))
            img.fill_rect(w - 8, 8, 1, h - 18, (34, 146, 84, 255))
            img.fill_rect(6, h - 6, w - 12, 2, (26, 94, 174, 255))
            windscreen_y = h - 11
            door_hinge_y = h - 16
        elif name == "ambulance":
            # Chicago Fire Dept red-orange stripes, roof cross & lightbar
            red_or = (228, 56, 32, 255)
            img.fill_rect(5, 4, 2, 40, red_or)
            img.fill_rect(w - 7, 4, 2, 40, red_or)
            img.fill_rect(8, h - 9, w - 16, 2, red_or)
            # Roof star-of-life / medical cross
            img.fill_rect(w // 2 - 2, 18, 4, 14, red_or)
            img.fill_rect(w // 2 - 7, 23, 14, 4, red_or)
            # Cab lightbar housing
            ly = 47
            img.fill_rect(7, ly, w - 14, 4, (56, 62, 72, 255))
            img.fill_rect(8, ly + 1, 5, 2, (216, 44, 38, 255))
            img.fill_rect(w - 13, ly + 1, 5, 2, (242, 246, 252, 255))
            lightbar_y = ly
            has_amber_flasher = True
            windscreen_y = 53
            door_hinge_y = 50
        elif name == "fireengine":
            # Gold trim stripe, chrome hook & ladder rack + rungs, cab lightbar
            gold = (234, 188, 62, 255)
            img.fill_rect(5, 4, 1, h - 8, gold)
            img.fill_rect(w - 6, 4, 1, h - 8, gold)
            # Chrome ladder assembly on rear deck (y=6..72)
            img.fill_rect(13, 7, 12, 66, (52, 14, 18, 255))  # ladder shadow well
            img.fill_rect(14, 6, 2, 66, (214, 224, 236, 255))
            img.fill_rect(22, 6, 2, 66, (214, 224, 236, 255))
            for ry in range(9, 71, 5):
                img.fill_rect(16, ry, 6, 1, (186, 196, 210, 255))
            # Cab lightbar housing
            ly = 81
            img.fill_rect(7, ly, w - 14, 4, (56, 62, 72, 255))
            img.fill_rect(8, ly + 1, 6, 2, (224, 44, 38, 255))
            img.fill_rect(w - 14, ly + 1, 6, 2, (248, 248, 252, 255))
            lightbar_y = ly
            has_amber_flasher = True
            windscreen_y = 90
            door_hinge_y = 84

        base_fname = f"{name}.png"
        base_path = cars_dir / base_fname
        img.write_png(base_path, overwrite=overwrite)
        written.append(str(base_path))

        deltas = _make_car_deltas(
            img,
            is_cpd=(name == "cpd"),
            lightbar_y=lightbar_y,
            has_amber_flasher=has_amber_flasher,
            windscreen_y=windscreen_y,
            door_hinge_y=door_hinge_y,
        )
        delta_files = []
        for dname, dimg in deltas:
            df = f"{name}_{dname}.png"
            dp = cars_dir / df
            dimg.write_png(dp, overwrite=overwrite)
            written.append(str(dp))
            delta_files.append(df)

        car_manifest.append({
            "name": name,
            "file": base_fname,
            "width": w,
            "height": h,
            "facing": "south",
            "remappable": remappable,
            "deltas": delta_files,
        })

    train_meta = _generate_el_train(cars_dir, overwrite=overwrite)
    for t in train_meta:
        written.append(str(cars_dir / t["file"]))

    manifest = {
        "facing": "south",
        "paint_ramp_rgba": [list(c) for c in PAINT_RAMP],
        "car_remaps": [
            {"index": i, "name": n, "hls": hls, "preview_rgb": prev}
            for i, (n, hls, prev) in enumerate(CAR_REMAP_PRESETS)
        ],
        "vehicles": car_manifest,
        "train": train_meta,
    }
    write_text_file(cars_dir / "manifest.json", json.dumps(manifest, indent=2) + "\n", overwrite=overwrite)
    return written


def _rot2d(lx: float, ly: float, angle: float) -> tuple[float, float]:
    """Rotate local `(lx, ly)` clockwise in screen/top-down XY (`+x` right, `+y` south)."""
    ca, sa = math.cos(angle), math.sin(angle)
    return (lx * ca - ly * sa, lx * sa + ly * ca)


def _dist_seg(px: float, py: float, ax: float, ay: float, bx: float, by: float) -> tuple[float, float]:
    """Return `(distance, t)` from point `(px, py)` to segment `(a -> b)`."""
    vx, vy = bx - ax, by - ay
    denom = vx * vx + vy * vy
    if denom <= 1e-9:
        return math.hypot(px - ax, py - ay), 0.0
    t = max(0.0, min(1.0, ((px - ax) * vx + (py - ay) * vy) / denom))
    qx, qy = ax + vx * t, ay + vy * t
    return math.hypot(px - qx, py - qy), t


def _draw_capsule(
    img: Image,
    ax: float,
    ay: float,
    bx: float,
    by: float,
    radius: float,
    col_hi: Color,
    col_mid: Color,
    col_sh: Color,
    *,
    light_bias: float = 0.0,
) -> None:
    """Rasterize a crisp top-left directional-shaded capsule onto `img`."""
    pad = int(math.ceil(radius + 1.5))
    x0 = max(0, int(math.floor(min(ax, bx))) - pad)
    x1 = min(img.width - 1, int(math.ceil(max(ax, bx))) + pad)
    y0 = max(0, int(math.floor(min(ay, by))) - pad)
    y1 = min(img.height - 1, int(math.ceil(max(ay, by))) + pad)
    vx, vy = bx - ax, by - ay
    denom = vx * vx + vy * vy
    for py in range(y0, y1 + 1):
        for px in range(x0, x1 + 1):
            if denom <= 1e-9:
                dx, dy = px - ax, py - ay
                d = math.hypot(dx, dy)
            else:
                t = max(0.0, min(1.0, ((px - ax) * vx + (py - ay) * vy) / denom))
                qx, qy = ax + vx * t, ay + vy * t
                dx, dy = px - qx, py - qy
                d = math.hypot(dx, dy)
            if d <= radius:
                shade = (dx + dy) / max(0.5, radius) + light_bias
                if shade < -0.55:
                    img.put(px, py, col_hi)
                elif shade > 0.45:
                    img.put(px, py, col_sh)
                else:
                    img.put(px, py, col_mid)


def _draw_ped_pose(
    l_leg: float = 0.0,
    r_leg: float = 0.0,
    l_arm: float = 0.0,
    r_arm: float = 0.0,
    arm_spread: float = 0.0,
    yaw: float = 0.0,
    crouch: float = 0.0,
    body_dx: float = 0.0,
    body_dy: float = 0.0,
    lying: bool = False,
    face_up: bool = False,
    armed: bool = False,
    punch: float = 0.0,
    bike: bool = False,
    sit: bool = False,
    vault_t: float | None = None,
    cop: bool = False,
) -> Image:
    """Render a crisp 20x20 top-down ped facing SOUTH (+y) with locked anatomy."""
    img = Image(20, 20)
    skin_l, skin_s = PED_BANDS["skin"]
    hair_l, hair_s = PED_BANDS["hair"]
    if cop:
        # 1993 Chicago Police Department uniform (navy shirt, darker navy trousers, peaked cap)
        jac_h = (52, 76, 124, 255)
        jac_m = (28, 46, 86, 255)
        jac_s = (18, 30, 58, 255)
        trs_l = (24, 38, 70, 255)
        trs_s = (16, 26, 48, 255)
        cap_l = (34, 56, 102, 255)
        cap_s = (20, 34, 68, 255)
        cap_band = (210, 218, 232, 255)
        badge_gold = (232, 198, 74, 255)
        visor_d = (18, 22, 30, 255)
    else:
        jac_h, jac_m, jac_s = PED_BANDS["jacket"]
        trs_l, trs_s = PED_BANDS["trousers"]
    shoe_d = (22, 24, 28, 255)
    shoe_l = (46, 50, 58, 255)
    seam = (24, 30, 42, 255)
    gun_d = (44, 50, 60, 255)
    gun_l = (148, 158, 170, 255)
    outline = (14, 14, 18, 255)

    cx, cy = 9.5 + body_dx, 9.5 + body_dy

    if lying:
        # Supine or prone figure lying along Y (y=1..18), locked shoulder & head width.
        # 1. Legs & boots (y=11..17)
        for side, sx_off in ((-1.0, -1.8), (1.0, 1.8)):
            lx = cx + sx_off
            _draw_capsule(img, lx, 11.5, lx, 15.5, 1.15, trs_l, trs_l, trs_s)
            _draw_capsule(img, lx, 16.0, lx, 17.2, 1.05, shoe_l, shoe_d, shoe_d)

        # 2. Arms resting beside torso (staying inside 12px outer / 10px inner jacket width)
        for side in (-1.0, 1.0):
            ax = cx + side * 4.5
            _draw_capsule(img, cx + side * 3.8, 7.0, ax, 10.6, 1.05, jac_h, jac_m, jac_s)
            img.fill_circle(ax, 11.4, 0.85, skin_l if face_up else skin_s)

        # 3. Torso / jacket (x=5..14, y=6..11 -> 10px wide)
        for py in range(5, 13):
            for px in range(4, 16):
                dx = (px - cx) / 4.4
                dy = (py - 8.5) / 2.7
                if abs(dx) ** 2.6 + abs(dy) ** 2.6 <= 1.0:
                    if face_up and abs(px - cx) <= 0.6 and 6 <= py <= 9:
                        img.put(px, py, seam)
                    elif (px - cx) + (py - 8.5) < -1.5:
                        img.put(px, py, jac_h)
                    elif (px - cx) + (py - 8.5) > 1.8:
                        img.put(px, py, jac_s)
                    else:
                        img.put(px, py, jac_m)
        if cop and face_up:
            # Left chest gold CPD star/shield
            img.put(int(round(cx + 1.5)), 7, badge_gold)

        # 4. Head (y=2..5, centered at cx)
        for py in range(1, 7):
            for px in range(6, 14):
                dx = (px - cx) / 2.4
                dy = (py - 3.6) / 2.1
                if dx * dx + dy * dy <= 1.0:
                    if cop:
                        if face_up and py >= 5 and abs(px - cx) <= 1.5:
                            img.put(px, py, visor_d)
                        elif face_up and py == 4 and abs(px - cx) <= 1.8:
                            img.put(px, py, cap_band)
                        else:
                            img.put(px, py, cap_l if (px - cx) + (py - 3.6) <= 0.2 else cap_s)
                    elif face_up:
                        if py <= 2:
                            img.put(px, py, hair_l if px <= cx else hair_s)
                        elif (px - cx) + (py - 3.6) > 1.1:
                            img.put(px, py, skin_s)
                        else:
                            img.put(px, py, skin_l)
                    else:
                        img.put(px, py, hair_l if (px - cx) + (py - 3.6) <= 0.2 else hair_s)
        if cop and face_up:
            img.put(int(round(cx)), 3, badge_gold)

        img.add_outline(outline)
        return img

    def xform(lx: float, ly: float) -> tuple[float, float]:
        rx, ry = _rot2d(lx, ly, yaw)
        return (cx + rx, cy + ry)

    # 1. Legs & shoes (drawn underneath torso; forward leg extends south, back leg stays lateral behind hip)
    if vault_t is not None:
        stride_arc = math.sin(vault_t * math.pi)
        l_leg = -1.2 + 4.2 * vault_t
        r_leg = -1.6 + 3.8 * vault_t + 0.5 * stride_arc

    for side, off in ((-1.0, r_leg), (1.0, l_leg)):
        hip_x = side * 2.1
        if sit or bike:
            hip_y = 1.2
            foot_y = 4.0
            shoe_y = 4.6
        else:
            # Asymmetric top-down foreshortening: forward leg reaches south, trailing leg bends under hip
            hip_y = 0.8 + (off * 0.15 if off >= 0 else off * 0.10)
            stride = off * 0.95 if off >= 0 else off * 0.50
            foot_y = 2.6 + stride * (1.0 - 0.15 * crouch)
            shoe_y = foot_y + (1.2 if off >= -0.4 else -0.8)

        hx, hy = xform(hip_x, hip_y)
        fx, fy = xform(hip_x, foot_y)
        sx, sy = xform(hip_x, shoe_y)

        # Back leg shaded slightly darker for crisp leg separation
        leg_bias = 0.25 if off < -0.5 else -0.15
        _draw_capsule(img, hx, hy, fx, fy, 1.15, trs_l, trs_l, trs_s, light_bias=leg_bias)
        _draw_capsule(
            img,
            fx,
            fy,
            sx,
            sy,
            1.15,
            shoe_l if off >= 0 else shoe_d,
            shoe_d,
            shoe_d,
            light_bias=leg_bias,
        )

    # 2. Arms, sleeves & hands (anchored cleanly inside shoulder corners)
    l_sh = xform(3.9, 0.0)
    r_sh = xform(-3.9, 0.0)

    if armed:
        # Two-handed pistol aim: defined shoulders + bent forearms meeting at grip
        l_el = xform(3.5, 2.2)
        r_el = xform(-3.5, 2.2)
        l_ha = xform(0.8, 3.9)
        r_ha = xform(-0.8, 4.0)
    elif bike or sit:
        spread = arm_spread * 0.6
        l_el = xform(4.0 + spread * 0.4, 1.8)
        r_el = xform(-4.0 - spread * 0.4, 1.8)
        l_ha = xform(2.5 + spread * 0.3, 3.8)
        r_ha = xform(-2.5 - spread * 0.3, 3.8)
    elif vault_t is not None:
        reach = 3.0 * math.sin(max(0.15, min(0.95, vault_t)) * math.pi) + 1.0
        l_el = xform(4.0, 1.4 + reach * 0.35)
        r_el = xform(-4.0, 1.4 + reach * 0.35)
        l_ha = xform(2.8, 2.0 + reach)
        r_ha = xform(-2.8, 2.0 + reach)
    else:
        # Arms hang cleanly along torso sides in stand (l_arm=r_arm=0) and swing smoothly
        l_el_y = 1.3 + l_arm * 0.50
        r_el_y = 1.3 + r_arm * 0.50 - max(0.0, punch) * 0.3
        l_ha_x = 4.4 + arm_spread - max(0.0, l_arm) * 0.25
        r_ha_x = -4.4 - arm_spread + max(0.0, r_arm) * 0.25 + (1.7 * max(0.0, punch))
        l_ha_y = 2.6 + l_arm * 0.80
        r_ha_y = 2.6 + r_arm * 0.80 + (2.9 * punch if punch >= 0 else 1.5 * punch)
        l_el = xform(4.3 + arm_spread * 0.5, l_el_y)
        r_el = xform(-4.3 - arm_spread * 0.5 + (0.6 * max(0.0, punch)), r_el_y)
        l_ha = xform(l_ha_x, l_ha_y)
        r_ha = xform(r_ha_x, r_ha_y)

    forearm_r = 0.85 if punch > 0.2 else 1.00
    _draw_capsule(img, l_sh[0], l_sh[1], l_el[0], l_el[1], 1.05, jac_h, jac_m, jac_s)
    _draw_capsule(img, l_el[0], l_el[1], l_ha[0], l_ha[1], forearm_r, jac_h, jac_m, jac_s)
    _draw_capsule(img, r_sh[0], r_sh[1], r_el[0], r_el[1], 1.05, jac_h, jac_m, jac_s)
    _draw_capsule(img, r_el[0], r_el[1], r_ha[0], r_ha[1], forearm_r, jac_h, jac_m, jac_s)

    hand_r = 0.78
    _draw_capsule(img, l_ha[0], l_ha[1], l_ha[0], l_ha[1], hand_r, skin_l, skin_l, skin_s)
    r_hand_r = 1.05 if punch > 0.6 else hand_r
    _draw_capsule(img, r_ha[0], r_ha[1], r_ha[0], r_ha[1], r_hand_r, skin_l, skin_l, skin_s)

    if armed:
        # Crisp 1px-wide handgun extending south from clasped hands (2px with highlight)
        g0 = xform(0.0, 4.3)
        g1 = xform(0.0, 6.9)
        img.draw_line(int(round(g0[0])), int(round(g0[1])), int(round(g1[0])), int(round(g1[1])), gun_d, thickness=1)
        s0 = xform(-0.6, 4.5)
        s1 = xform(-0.6, 6.4)
        img.draw_line(int(round(s0[0])), int(round(s0[1])), int(round(s1[0])), int(round(s1[1])), gun_l, thickness=1)

    # 3. Torso / Shoulders (locked superellipse ~10px wide x 6.5px deep in local space)
    t_rx = 4.65
    t_ry = 3.25 * (1.0 - 0.08 * crouch)
    torso_cy_local = -0.05 + crouch * 0.20
    ca, sa = math.cos(-yaw), math.sin(-yaw)
    for py in range(4, 16):
        for px in range(3, 17):
            wx, wy = px - cx, py - cy
            lx = wx * ca - wy * sa
            ly = wx * sa + wy * ca - torso_cy_local
            nx = abs(lx) / t_rx
            ny = abs(ly) / t_ry
            if (nx ** 2.6 + ny ** 2.6) <= 1.0:
                if abs(lx) <= 0.55 and ly > 1.5:
                    img.put(px, py, seam)
                elif (wx + wy) < -1.8:
                    img.put(px, py, jac_h)
                elif (wx + wy) > 2.0 or ly < -1.5:
                    img.put(px, py, jac_s)
                else:
                    img.put(px, py, jac_m)
    if cop:
        # Left chest gold CPD badge (character's left = +x when facing south)
        bx, by = xform(2.0, 1.3 - crouch * 0.1)
        img.put(int(round(bx)), int(round(by)), badge_gold)

    # 4. Head (locked 6x5 overhead silhouette seated slightly back from chest center)
    head_cy_local = -1.65 + crouch * 0.25 + (0.20 if armed else 0.0)
    hcx, hcy = xform(0.0, head_cy_local)
    for py in range(3, 13):
        for px in range(5, 15):
            wx, wy = px - hcx, py - hcy
            lx = wx * ca - wy * sa
            ly = wx * sa + wy * ca
            if cop:
                # Peaked navy CPD uniform cap with visor along south brow and white cap band
                if abs(lx) <= 1.85 and 1.25 <= ly <= 2.45:
                    img.put(px, py, visor_d)
                elif (lx / 2.75) ** 2 + ((ly + 0.25) / 2.30) ** 2 <= 1.0:
                    if 0.65 <= ly <= 1.35 and abs(lx) <= 2.35:
                        img.put(px, py, cap_band)
                    elif (wx + wy) <= 0.2:
                        img.put(px, py, cap_l)
                    else:
                        img.put(px, py, cap_s)
            else:
                # Face/brow peek on south edge
                if abs(lx) <= 1.75 and 1.2 <= ly <= 2.35:
                    img.put(px, py, skin_s if wx > 0.4 else skin_l)
                # Rounded hair crown
                if (lx / 2.65) ** 2 + ((ly + 0.25) / 2.25) ** 2 <= 1.0:
                    if ly > 1.35 and abs(lx) <= 1.35:
                        continue
                    if (wx + wy) <= 0.2:
                        img.put(px, py, hair_l)
                    else:
                        img.put(px, py, hair_s)
    if cop:
        cbx, cby = xform(0.0, head_cy_local + 0.35)
        img.put(int(round(cbx)), int(round(cby)), badge_gold)

    img.add_outline(outline)
    return img


def generate_peds(peds_dir: Path, *, overwrite: bool = False) -> list[str]:
    """Generate 20x20 top-down ped frames 0..=377 facing SOUTH (0..188 civ, 189..377 CPD cop)."""
    peds_dir.mkdir(parents=True, exist_ok=True)
    written: list[str] = []

    frames_meta = []
    for idx in range(378):
        is_cop = idx >= 189
        base = idx % 189
        if 0 <= base <= 7:
            # Smooth 8-frame walk cycle (half-step offset so no frame collapses to flat stand)
            ph = (base + 0.5) * math.pi / 4.0
            s = math.sin(ph)
            img = _draw_ped_pose(
                l_leg=2.6 * s,
                r_leg=-2.6 * s,
                l_arm=-1.6 * s,
                r_arm=1.6 * s,
                yaw=0.10 * s,
                cop=is_cop,
            )
            tag = "walk"
        elif 8 <= base <= 15:
            # Smooth 8-frame run cycle (wider stride, vigorous arm pump, locked torso & head)
            ph = (base - 8 + 0.5) * math.pi / 4.0
            s = math.sin(ph)
            img = _draw_ped_pose(
                l_leg=3.4 * s,
                r_leg=-3.4 * s,
                l_arm=-2.3 * s,
                r_arm=2.3 * s,
                yaw=0.16 * s,
                crouch=0.16,
                cop=is_cop,
            )
            tag = "run"
        elif 16 <= base <= 23:
            # EXIT_FIRST (16..=23): twisting out of car seat into stand
            t = (base - 16) / 7.0
            img = _draw_ped_pose(
                l_leg=1.2 * math.sin(t * math.pi),
                r_leg=-0.8 * (1.0 - t),
                yaw=-0.55 * (1.0 - t),
                crouch=0.25 * (1.0 - t),
                sit=(base <= 17),
                cop=is_cop,
            )
            tag = "exit_car"
        elif 24 <= base <= 37:
            # ENTER_SEQ = [26, 26, 27, 27, 25, 29, 30, 31, 32, 33]
            if base == 24:
                img = _draw_ped_pose(cop=is_cop)
            elif base in (25, 26, 27):
                # Reaching for car door handle & stepping up
                reach = 0.55 if base == 26 else 0.75
                img = _draw_ped_pose(
                    l_leg=1.4 if base == 25 else 0.6,
                    r_leg=-0.5 if base == 25 else 0.0,
                    l_arm=reach * 2.0,
                    arm_spread=0.5,
                    yaw=0.35,
                    crouch=0.12,
                    cop=is_cop,
                )
            elif base in (28, 29, 30):
                # Twisting sideways into seat
                u = (base - 27) / 3.0
                img = _draw_ped_pose(
                    l_leg=0.8 * (1.0 - u),
                    yaw=0.65 * (1.0 - u * 0.5),
                    crouch=0.35,
                    cop=is_cop,
                )
            else:
                # 31..=37 settling into seat
                img = _draw_ped_pose(crouch=0.35, sit=True, cop=is_cop)
            tag = "enter_car"
        elif 38 <= base <= 40:
            # FALL_FIRST (38..=40): reeling backward
            t = (base - 38) / 2.0
            img = _draw_ped_pose(
                l_leg=-0.8 * t,
                r_leg=0.8 * t,
                l_arm=-1.2 * t,
                r_arm=-1.0 * t,
                arm_spread=1.3 * (0.5 + 0.5 * t),
                yaw=-0.25 * t,
                crouch=0.45 * t,
                cop=is_cop,
            )
            tag = "fall"
        elif base == 41:
            # SLIDE_UNDER (41): flat supine sliding pose
            img = _draw_ped_pose(lying=True, face_up=True, cop=is_cop)
            tag = "slide_under"
        elif base == 42:
            img = _draw_ped_pose(lying=True, face_up=True, cop=is_cop)
            tag = "lies"
        elif base == 43:
            img = _draw_ped_pose(lying=True, face_up=False, cop=is_cop)
            tag = "body"
        elif base == 44:
            img = _draw_ped_pose(lying=True, face_up=True, cop=is_cop)
            tag = "body_back"
        elif 45 <= base <= 49:
            # Pulled out of car / stumbling
            t = (base - 45) / 4.0
            img = _draw_ped_pose(
                l_leg=-1.2 * (1.0 - t),
                r_leg=1.2 * (1.0 - t),
                arm_spread=1.2 * (1.0 - t),
                yaw=0.40 * (1.0 - t),
                crouch=0.35 * (1.0 - t),
                cop=is_cop,
            )
            tag = "pulled"
        elif 50 <= base <= 55:
            # PUNCH_FIRST (50..=55): windup -> full right jab -> follow -> recovery
            punch_curve = (-0.55, 1.0, 0.92, 0.55, 0.22, 0.0)[base - 50]
            yaw_curve = (-0.24, 0.28, 0.24, 0.14, 0.05, 0.0)[base - 50]
            img = _draw_ped_pose(
                l_leg=-0.7 * punch_curve,
                r_leg=0.9 * punch_curve,
                l_arm=-0.9 * max(0.0, punch_curve),
                punch=punch_curve,
                yaw=yaw_curve,
                cop=is_cop,
            )
            tag = "punch"
        elif base == 80:
            img = _draw_ped_pose(arm_spread=1.1, yaw=0.45, crouch=0.3, cop=is_cop)
            tag = "pull_grab"
        elif 81 <= base <= 88:
            # Bike mount (81..83), seated riding (84), dismount (85..88)
            spread = 0.0 if base == 84 else 0.35
            img = _draw_ped_pose(crouch=0.25, bike=True, arm_spread=spread, cop=is_cop)
            tag = "bike"
        elif 89 <= base <= 90:
            img = _draw_ped_pose(armed=True, cop=is_cop)
            tag = "armed_stand"
        elif 91 <= base <= 96:
            # VAULT_FIRST (91..=96): smooth leap across car roof
            t = (base - 91) / 5.0
            img = _draw_ped_pose(crouch=0.45, vault_t=t, cop=is_cop)
            tag = "vault"
        elif base == 97:
            img = _draw_ped_pose(crouch=0.35, sit=True, cop=is_cop)
            tag = "sit_in_car"
        elif base == 98:
            img = _draw_ped_pose(cop=is_cop)
            tag = "stand"
        elif 99 <= base <= 114:
            # ARMED_OFFSET (99) + walk (0..=7) / run (8..=15)
            arm_base = base - 99
            ph = ((arm_base % 8) + 0.5) * math.pi / 4.0
            amp = 2.6 if arm_base < 8 else 3.4
            s = math.sin(ph)
            img = _draw_ped_pose(
                l_leg=amp * s,
                r_leg=-amp * s,
                armed=True,
                crouch=0.12 if arm_base >= 8 else 0.0,
                cop=is_cop,
            )
            tag = "armed_move"
        elif 173 <= base <= 188:
            # RUN_PUNCH_OFFSET (173) + walk/run (0..=15)
            rp_base = base - 173
            ph = ((rp_base % 8) + 0.5) * math.pi / 4.0
            amp = 2.6 if rp_base < 8 else 3.4
            s = math.sin(ph)
            p_val = (0.35, 0.95, 0.85, 0.30, 0.55, 0.95, 0.75, 0.25)[rp_base % 8]
            img = _draw_ped_pose(
                l_leg=amp * s,
                r_leg=-amp * s,
                l_arm=-1.5 * s,
                punch=p_val,
                yaw=0.18 * p_val,
                crouch=0.14 if rp_base >= 8 else 0.05,
                cop=is_cop,
            )
            tag = "run_punch"
        else:
            ph = ((base % 8) + 0.5) * math.pi / 4.0
            s = math.sin(ph)
            img = _draw_ped_pose(
                l_leg=2.6 * s,
                r_leg=-2.6 * s,
                l_arm=-1.6 * s,
                r_arm=1.6 * s,
                yaw=0.10 * s,
                cop=is_cop,
            )
            tag = "action"

        if is_cop:
            tag = f"cop_{tag}"
        fname = f"ped_{idx:03d}.png"
        p = peds_dir / fname
        img.write_png(p, overwrite=overwrite)
        written.append(str(p))
        frames_meta.append({"index": idx, "file": fname, "tag": tag})

    manifest_path = peds_dir / "manifest.json"
    existing_count = None
    if manifest_path.is_file():
        try:
            existing_count = json.loads(manifest_path.read_text()).get("count")
        except Exception:
            existing_count = None
    manifest = {
        "frame_size": [20, 20],
        "facing": "south",
        "count": len(frames_meta),
        "colour_bands_rgba": {k: [list(c) for c in v] for k, v in PED_BANDS.items()},
        "sample_remaps": {
            "commuter_slate": {"jacket": [96, 108, 124], "trousers": [48, 52, 62]},
            "cpd_officer": {"jacket": [28, 46, 86], "trousers": [24, 38, 70]},
            "city_hall_courier": {"jacket": [182, 148, 96], "trousers": [54, 48, 42]},
            "krishna": {"jacket": [238, 126, 36], "trousers": [216, 102, 24]},
        },
        "frames": frames_meta,
    }
    write_text_file(
        manifest_path,
        json.dumps(manifest, indent=2) + "\n",
        overwrite=bool(overwrite or existing_count != 378),
    )
    return written


_BAYER4 = (
    (0.0 / 16.0, 8.0 / 16.0, 2.0 / 16.0, 10.0 / 16.0),
    (12.0 / 16.0, 4.0 / 16.0, 14.0 / 16.0, 6.0 / 16.0),
    (3.0 / 16.0, 11.0 / 16.0, 1.0 / 16.0, 9.0 / 16.0),
    (15.0 / 16.0, 7.0 / 16.0, 13.0 / 16.0, 5.0 / 16.0),
)

_FIRE_RAMP: list[tuple[float, tuple[int, int, int]]] = [
    (0.00, (44, 24, 20)),
    (0.22, (136, 26, 12)),
    (0.45, (224, 60, 16)),
    (0.68, (255, 142, 28)),
    (0.86, (255, 224, 88)),
    (1.00, (255, 252, 226)),
]


def _make_fbm(seed: int, grid_n: int = 24):
    rng = random.Random(seed)
    grid = [[rng.random() for _ in range(grid_n)] for _ in range(grid_n)]

    def vnoise(x: float, y: float) -> float:
        xi = int(math.floor(x)) % grid_n
        yi = int(math.floor(y)) % grid_n
        xf = x - math.floor(x)
        yf = y - math.floor(y)
        u = xf * xf * (3.0 - 2.0 * xf)
        v = yf * yf * (3.0 - 2.0 * yf)
        x1 = (xi + 1) % grid_n
        y1 = (yi + 1) % grid_n
        a, b = grid[yi][xi], grid[yi][x1]
        c, d = grid[y1][xi], grid[y1][x1]
        return (a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + d * u) * v

    def fbm(x: float, y: float) -> float:
        return (
            0.56 * vnoise(x, y)
            + 0.29 * vnoise(x * 2.11 + 5.7, y * 2.11 + 9.3)
            + 0.15 * vnoise(x * 4.23 + 13.1, y * 4.23 + 2.9)
        )

    return fbm


def _sample_rgb_ramp(ramp: list[tuple[float, tuple[int, int, int]]], val: float) -> Color:
    v = max(0.0, min(1.0, val))
    for i in range(len(ramp) - 1):
        t0, c0 = ramp[i]
        t1, c1 = ramp[i + 1]
        if v <= t1:
            f = (v - t0) / max(1e-6, t1 - t0)
            return (
                int(round(c0[0] + (c1[0] - c0[0]) * f)),
                int(round(c0[1] + (c1[1] - c0[1]) * f)),
                int(round(c0[2] + (c1[2] - c0[2]) * f)),
                255,
            )
    c = ramp[-1][1]
    return (c[0], c[1], c[2], 255)


def _add_pixel_outline(img: Image, outline: Color = (14, 16, 20, 255)) -> Image:
    """Return a copy of `img` with a crisp 4-connected 1px dark pixel outline."""
    out = img.copy()
    w, h = img.width, img.height
    for y in range(h):
        for x in range(w):
            if img.get(x, y)[3] > 0:
                continue
            for nx, ny in ((x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)):
                if 0 <= nx < w and 0 <= ny < h and img.get(nx, ny)[3] > 0:
                    out.put(x, y, outline)
                    break
    return out


def _generate_explosion_frames(save) -> None:
    """Synthesize 12 64x64 volumetric action-movie explosion frames (00..=11)."""
    rng = random.Random(199308)

    # 2D smooth value noise grid + fBM for organic fireball folds & smoke curls.
    grid_n = 32
    noise_grid = [[rng.random() for _ in range(grid_n)] for _ in range(grid_n)]

    def vnoise(x: float, y: float) -> float:
        xi = int(math.floor(x)) % grid_n
        yi = int(math.floor(y)) % grid_n
        xf = x - math.floor(x)
        yf = y - math.floor(y)
        u = xf * xf * (3.0 - 2.0 * xf)
        v = yf * yf * (3.0 - 2.0 * yf)
        x1 = (xi + 1) % grid_n
        y1 = (yi + 1) % grid_n
        a = noise_grid[yi][xi]
        b = noise_grid[yi][x1]
        c = noise_grid[y1][xi]
        d = noise_grid[y1][x1]
        return (a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + d * u) * v

    def fbm(x: float, y: float) -> float:
        return (
            0.55 * vnoise(x, y)
            + 0.30 * vnoise(x * 2.07 + 7.3, y * 2.07 + 11.1)
            + 0.15 * vnoise(x * 4.19 + 19.7, y * 4.19 + 3.9)
        )

    # 4x4 Bayer matrix normalized 0..1 for crisp 1-bit alpha dissipation.
    bayer4 = (
        (0.0 / 16.0, 8.0 / 16.0, 2.0 / 16.0, 10.0 / 16.0),
        (12.0 / 16.0, 4.0 / 16.0, 14.0 / 16.0, 6.0 / 16.0),
        (3.0 / 16.0, 11.0 / 16.0, 1.0 / 16.0, 9.0 / 16.0),
        (15.0 / 16.0, 7.0 / 16.0, 13.0 / 16.0, 5.0 / 16.0),
    )

    # Billowing fireball / smoke lobes evolving continuously over t = 0..1.
    # Mix large main plumes with medium asymmetric sub-puffs for dramatic variation.
    lobes: list[tuple[float, float, float, float, float, float, float]] = []
    lobes.append((0.0, 0.0, 4.5, 14.0, 0.0, 0.22, 1.0))
    for i in range(22):
        ang = (2.0 * math.pi * i) / 22.0 + rng.uniform(-0.26, 0.26)
        big = (i % 3 == 0)
        reach = rng.uniform(13.5, 22.5) if big else rng.uniform(6.5, 16.0)
        r_start = rng.uniform(3.0, 6.2)
        r_peak = rng.uniform(10.5, 14.8) if big else rng.uniform(5.2, 9.6)
        spin = rng.uniform(-0.42, 0.42)
        heat_bias = rng.uniform(-0.22, 0.16)
        phase = rng.uniform(0.0, 6.28)
        lobes.append((ang, reach, r_start, r_peak, spin, heat_bias, phase))

    # Flying hot debris & spark streaks shooting outward in frames 0..8.
    sparks: list[tuple[float, float, float, float, float]] = []
    for i in range(26):
        ang = rng.uniform(0.0, 2.0 * math.pi)
        v0 = rng.uniform(26.0, 48.0) if i < 10 else rng.uniform(18.0, 36.0)
        t_start = rng.uniform(0.0, 0.16)
        t_life = rng.uniform(0.32, 0.68)
        size = rng.uniform(1.3, 2.2) if i < 8 else rng.uniform(0.8, 1.5)
        sparks.append((ang, v0, t_start, t_life, size))

    # Blackbody fire & volumetric smoke color palettes (opaque, crisp 16-color quantization friendly).
    fire_ramp: list[tuple[float, tuple[int, int, int]]] = [
        (0.00, (34, 30, 32)),    # deep charcoal soot
        (0.16, (66, 28, 20)),    # charred ember umber
        (0.32, (138, 24, 12)),   # deep crimson
        (0.48, (224, 58, 16)),   # fiery red-orange
        (0.64, (255, 138, 24)),  # bright orange plasma
        (0.80, (255, 224, 86)),  # hot yellow flare
        (0.93, (255, 250, 214)), # incandescent white-gold
        (1.00, (255, 254, 244)), # blinding flash white
    ]

    smoke_ramp: list[tuple[float, tuple[int, int, int]]] = [
        (0.00, (28, 26, 28)),    # deep oily soot
        (0.35, (52, 48, 46)),    # dark charcoal smoke
        (0.68, (86, 80, 76)),    # warm grey roll
        (1.00, (124, 116, 108)), # inner-lit smoke highlight
    ]

    def sample_ramp(ramp: list[tuple[float, tuple[int, int, int]]], val: float) -> tuple[int, int, int]:
        v = max(0.0, min(1.0, val))
        for idx in range(len(ramp) - 1):
            t0, c0 = ramp[idx]
            t1, c1 = ramp[idx + 1]
            if v <= t1:
                f = (v - t0) / max(1e-6, t1 - t0)
                return (
                    int(round(c0[0] + (c1[0] - c0[0]) * f)),
                    int(round(c0[1] + (c1[1] - c0[1]) * f)),
                    int(round(c0[2] + (c1[2] - c0[2]) * f)),
                )
        return ramp[-1][1]

    for ef in range(12):
        ex = Image(64, 64)
        t = ef / 11.0
        # Rapid aerodynamic expansion with deceleration.
        exp_curve = 1.0 - math.exp(-4.6 * t)
        # Central fireball cools steadily into billowing smoke.
        global_heat = max(0.0, 1.15 - t * 1.32)
        smoke_fade = 1.0 if t < 0.50 else max(0.0, 1.0 - (t - 0.50) / 0.54)

        # Active lobe centers & radii for this frame.
        frame_lobes: list[tuple[float, float, float, float]] = []
        for ang, reach, r_start, r_peak, spin, heat_bias, phase in lobes:
            dist = reach * exp_curve
            a = ang + spin * t
            lx = 32.0 + math.cos(a) * dist
            ly = 32.0 + math.sin(a) * dist
            # Lobe puffs up quickly, swells into smoke, then thins at the end.
            rad = r_start + (r_peak - r_start) * math.sin(min(1.0, t * 1.18) * math.pi * 0.68)
            if t > 0.72:
                rad *= 1.0 + (t - 0.72) * 0.45
            frame_lobes.append((lx, ly, rad, heat_bias + 0.08 * math.sin(phase + t * 4.0)))

        # Faint, broken pressure shockwave ring (frames 0..2).
        shock_r = 10.5 + 19.0 * (t / 0.22) if ef <= 2 else -1.0
        shock_w = 1.15 - 0.15 * ef

        for y in range(64):
            for x in range(64):
                dx_c = x + 0.5 - 32.0
                dy_c = y + 0.5 - 32.0
                dist_c = math.hypot(dx_c, dy_c)
                if dist_c > 31.5:
                    continue

                ang_c = math.atan2(dy_c, dx_c)
                # Advected domain turbulence for crinkled cauliflower flame/smoke edges.
                turb = fbm((x + 0.5) * 0.13 - math.cos(ang_c) * t * 2.4, (y + 0.5) * 0.13 - math.sin(ang_c) * t * 2.4)
                turb_fine = fbm((x + 0.5) * 0.28 + 5.1, (y + 0.5) * 0.28 + 9.4)
                ridge = 1.0 - abs(turb * 2.0 - 1.0)  # Dark rolling smoke fissures between fire plumes

                best_field = 0.0
                best_heat = 0.0
                best_rim_light = 0.0

                for lx, ly, rad, h_bias in frame_lobes:
                    ddx = (x + 0.5) - lx
                    ddy = (y + 0.5) - ly
                    d = math.hypot(ddx, ddy)
                    eff_r = rad * (0.72 + 0.54 * turb)
                    if d < eff_r:
                        u = 1.0 - d / eff_r
                        inner_dot = 0.0
                        if lx != 32.0 or ly != 32.0:
                            to_cx = (32.0 - lx) / max(1e-4, math.hypot(32.0 - lx, 32.0 - ly))
                            to_cy = (32.0 - ly) / max(1e-4, math.hypot(32.0 - lx, 32.0 - ly))
                            inner_dot = max(0.0, (ddx * to_cx + ddy * to_cy) / max(1.0, d))
                        # Dark soot veins wrap outer folds while inner pockets glow incandescent.
                        vein_cool = -0.24 * (1.0 - ridge) * min(1.0, t * 2.2)
                        local_h = (
                            global_heat * (0.50 + 0.62 * u)
                            + h_bias
                            + 0.20 * inner_dot
                            + vein_cool
                            + (turb_fine - 0.5) * 0.26
                        )
                        if u > best_field:
                            best_field = u
                            best_heat = local_h
                            best_rim_light = 0.46 * u + 0.36 * inner_dot + 0.24 * turb_fine

                # Blinding star flash spikes on frames 0..2.
                flash_boost = 0.0
                if ef <= 2:
                    rays = 0.5 + 0.5 * math.cos(ang_c * 7.0 + turb * 3.8)
                    flash_r = (15.5 - ef * 3.2) * (0.58 + 0.62 * rays)
                    if dist_c < flash_r:
                        fu = 1.0 - dist_c / flash_r
                        flash_boost = fu * (1.0 - ef * 0.26)
                        best_field = max(best_field, fu * 0.96)
                        best_heat = max(best_heat, 0.74 + 0.34 * fu)

                # Smoke dissipates organically (asymmetric center clearing in frames 8..11).
                if t > 0.68:
                    hollow_r = 14.5 * ((t - 0.68) / 0.32) * (0.48 + 1.05 * turb)
                    if dist_c < hollow_r:
                        best_field *= max(0.0, (dist_c / max(1.0, hollow_r)) ** 1.6 - 0.18)

                # Density threshold + 4x4 Bayer dithering during late smoke breakup.
                density = best_field * (0.45 + 0.55 * smoke_fade)
                threshold = 0.14 + (0.28 * (1.0 - smoke_fade))
                bayer = bayer4[y & 3][x & 3]

                visible = False
                if density > threshold + 0.16:
                    visible = True
                elif density > threshold - 0.08:
                    prob = (density - (threshold - 0.08)) / 0.24
                    visible = prob > bayer

                if visible:
                    fire_amt = max(0.0, min(1.0, (best_heat - 0.16) / 0.34))
                    fire_rgb = sample_ramp(fire_ramp, best_heat + flash_boost * 0.35)
                    smoke_rgb = sample_ramp(smoke_ramp, best_rim_light)
                    col = (
                        int(round(smoke_rgb[0] * (1.0 - fire_amt) + fire_rgb[0] * fire_amt)),
                        int(round(smoke_rgb[1] * (1.0 - fire_amt) + fire_rgb[1] * fire_amt)),
                        int(round(smoke_rgb[2] * (1.0 - fire_amt) + fire_rgb[2] * fire_amt)),
                        255,
                    )
                    ex.put(x, y, col)
                elif shock_r > 0.0:
                    # Faint, broken hot-dust / pressure wave ring on frames 0..2.
                    ring_d = abs(dist_c - shock_r)
                    if ring_d <= shock_w * (0.45 + 0.65 * turb_fine) and turb > 0.44:
                        wave_col = lerp_color((255, 240, 184, 255), (146, 134, 122, 255), min(1.0, ef * 0.42))
                        ex.put(x, y, (wave_col[0], wave_col[1], wave_col[2], 255))

        # Overlay flying hot debris & sparks with radial trails (frames 0..8).
        if ef <= 8:
            for ang, v0, t_start, t_life, size in sparks:
                if t < t_start or t > t_start + t_life:
                    continue
                lt = (t - t_start) / t_life
                dist = 6.0 + v0 * (1.0 - math.exp(-3.2 * lt)) * 0.72
                if dist > 30.0:
                    continue
                sx = 32.0 + math.cos(ang) * dist
                sy = 32.0 + math.sin(ang) * dist
                spark_heat = max(0.32, 0.96 - lt * 0.65)
                sc = sample_ramp(fire_ramp, spark_heat)
                trail_len = int(round(2.5 * (1.0 - lt * 0.5) * size))
                for step in range(trail_len + 1):
                    px = int(round(sx - math.cos(ang) * step))
                    py = int(round(sy - math.sin(ang) * step))
                    if 0 <= px < 64 and 0 <= py < 64:
                        tc = sample_ramp(fire_ramp, max(0.28, spark_heat - step * 0.14))
                        ex.put(px, py, (tc[0], tc[1], tc[2], 255))
                if size > 1.35:
                    px = int(round(sx))
                    py = int(round(sy))
                    for ox, oy in ((1, 0), (0, 1)):
                        if 0 <= px + ox < 64 and 0 <= py + oy < 64:
                            ex.put(px + ox, py + oy, (sc[0], sc[1], sc[2], 255))

        save(f"explosion_{ef:02d}.png", ex)


def _generate_hud_weapons(save) -> None:
    """Generate clean, transparent-background HUD weapon icons (64x36, no text)."""
    gun_dk = (48, 54, 62, 255)
    gun_md = (84, 92, 104, 255)
    gun_lt = (134, 144, 158, 255)
    gun_hi = (196, 208, 220, 255)
    poly_dk = (32, 36, 42, 255)
    poly_md = (50, 56, 64, 255)
    wood_dk = (112, 62, 30, 255)
    wood_md = (158, 92, 44, 255)
    wood_hi = (202, 128, 68, 255)
    olive_dk = (66, 86, 48, 255)
    olive_md = (98, 124, 70, 255)
    olive_hi = (138, 168, 98, 255)
    brass_dk = (164, 114, 30, 255)
    brass_hi = (232, 184, 68, 255)
    tank_dk = (142, 28, 22, 255)
    tank_md = (204, 52, 38, 255)
    tank_hi = (240, 106, 78, 255)

    # 0: Beretta 92FS Pistol
    p = Image(64, 36)
    p.fill_rect(45, 9, 5, 3, gun_lt)
    p.fill_rect(45, 9, 5, 1, gun_hi)
    p.fill_rect(14, 8, 32, 6, gun_md)
    p.fill_rect(14, 8, 32, 1, gun_hi)
    p.fill_rect(14, 9, 32, 2, gun_lt)
    p.fill_rect(14, 12, 32, 2, gun_dk)
    p.fill_rect(31, 8, 8, 3, gun_hi)
    p.fill_rect(31, 10, 8, 1, gun_lt)
    p.fill_rect(15, 6, 3, 2, gun_dk)
    p.fill_rect(43, 6, 2, 2, gun_dk)
    p.fill_rect(12, 9, 2, 3, gun_lt)
    for sx in (16, 18, 20, 22):
        p.draw_line(sx, 9, sx - 1, 12, gun_dk)
    p.fill_rect(15, 14, 29, 2, poly_md)
    p.fill_rect(26, 15, 16, 1, poly_dk)
    p.fill_poly([(15, 15), (24, 15), (20, 29), (12, 29)], poly_md)
    p.fill_poly([(16, 16), (22, 16), (19, 27), (14, 27)], wood_md)
    p.fill_poly([(16, 17), (18, 17), (15, 26), (14, 26)], wood_dk)
    p.put(18, 21, gun_lt)
    p.fill_rect(11, 29, 10, 2, poly_dk)
    p.draw_line(23, 16, 24, 21, gun_dk)
    p.draw_line(24, 21, 31, 21, gun_dk)
    p.draw_line(31, 21, 32, 16, gun_dk)
    p.draw_line(26, 16, 27, 19, gun_hi)
    save("hud_weapon_0.png", _add_pixel_outline(p))

    # 1: H&K MP5 Submachine Gun
    s = Image(64, 36)
    s.fill_rect(5, 11, 3, 9, poly_dk)
    s.fill_rect(7, 12, 8, 2, gun_lt)
    s.fill_rect(7, 16, 8, 2, gun_dk)
    s.fill_rect(15, 10, 29, 5, gun_md)
    s.fill_rect(15, 10, 29, 1, gun_hi)
    s.fill_rect(15, 14, 29, 2, gun_dk)
    s.fill_rect(17, 7, 4, 3, gun_dk)
    s.put(18, 8, gun_lt)
    s.fill_rect(35, 9, 9, 2, gun_lt)
    s.fill_rect(36, 7, 2, 2, gun_hi)
    s.fill_rect(47, 7, 3, 6, gun_dk)
    s.put(48, 9, gun_lt)
    s.fill_rect(47, 12, 11, 2, gun_md)
    s.fill_rect(53, 11, 5, 4, gun_dk)
    s.fill_rect(54, 12, 3, 1, gun_lt)
    s.fill_poly([(34, 13), (47, 12), (47, 16), (34, 18)], poly_md)
    for hx in range(36, 46, 2):
        s.put(hx, 15, poly_dk)
    s.fill_rect(15, 15, 18, 3, poly_md)
    s.fill_poly([(15, 17), (21, 17), (19, 28), (13, 28)], poly_md)
    s.fill_poly([(15, 18), (17, 18), (15, 27), (13, 27)], poly_dk)
    s.put(18, 16, (218, 62, 52, 255))
    s.draw_line(21, 18, 22, 22, poly_dk)
    s.draw_line(22, 22, 27, 22, poly_dk)
    s.draw_line(27, 22, 28, 18, poly_dk)
    s.draw_line(23, 18, 24, 20, gun_lt)
    s.fill_poly([(28, 17), (33, 17), (36, 31), (31, 31)], gun_md)
    s.fill_poly([(32, 18), (33, 18), (36, 30), (35, 30)], gun_lt)
    s.fill_poly([(28, 18), (29, 18), (32, 30), (31, 30)], gun_dk)
    save("hud_weapon_1.png", _add_pixel_outline(s))

    # 2: Soviet-era RPG-7 Rocket Launcher
    r = Image(64, 36)
    r.fill_poly([(3, 12), (12, 15), (12, 20), (3, 23)], gun_md)
    r.fill_rect(3, 12, 2, 11, gun_dk)
    r.draw_line(4, 13, 11, 15, gun_lt)
    r.fill_rect(12, 15, 34, 5, gun_md)
    r.fill_rect(12, 15, 34, 1, gun_hi)
    r.fill_rect(12, 19, 34, 1, gun_dk)
    r.fill_rect(20, 14, 16, 7, wood_md)
    r.fill_rect(20, 14, 16, 2, wood_hi)
    r.fill_rect(20, 19, 16, 2, wood_dk)
    r.fill_rect(20, 14, 2, 7, gun_dk)
    r.fill_rect(34, 14, 2, 7, gun_dk)
    r.fill_rect(26, 9, 4, 5, gun_dk)
    r.fill_rect(27, 10, 2, 2, (98, 212, 224, 255))
    r.fill_rect(42, 11, 2, 4, gun_dk)
    r.fill_poly([(24, 21), (28, 21), (27, 28), (23, 28)], wood_md)
    r.fill_poly([(34, 20), (38, 20), (37, 28), (33, 28)], wood_md)
    r.draw_line(38, 20, 42, 22, gun_dk)
    r.draw_line(38, 23, 42, 22, gun_dk)
    r.fill_rect(45, 16, 4, 3, gun_lt)
    r.fill_poly([(48, 13), (52, 11), (57, 16), (57, 19), (52, 24), (48, 22)], olive_md)
    r.fill_poly([(49, 13), (52, 11), (56, 15), (50, 15)], olive_hi)
    r.fill_poly([(49, 20), (56, 19), (52, 24), (49, 22)], olive_dk)
    r.fill_rect(57, 16, 4, 3, gun_lt)
    r.put(60, 17, gun_hi)
    save("hud_weapon_2.png", _add_pixel_outline(r))

    # 3: Tactical Flamethrower
    f = Image(64, 36)
    f.fill_rect(5, 13, 6, 7, poly_dk)
    f.fill_rect(5, 13, 3, 9, poly_md)
    f.fill_rect(11, 12, 16, 6, gun_md)
    f.fill_rect(11, 12, 16, 1, gun_hi)
    f.fill_rect(16, 8, 17, 2, gun_lt)
    f.fill_rect(16, 10, 2, 2, gun_dk)
    f.fill_rect(31, 10, 2, 2, gun_dk)
    f.fill_rect(27, 12, 20, 5, gun_lt)
    f.fill_rect(27, 12, 20, 1, gun_hi)
    f.fill_rect(27, 16, 20, 1, gun_dk)
    for vx in range(29, 46, 3):
        f.fill_rect(vx, 13, 2, 3, poly_dk)
    f.fill_rect(20, 20, 20, 9, tank_md)
    f.fill_rect(21, 19, 18, 2, tank_hi)
    f.fill_rect(21, 28, 18, 1, tank_dk)
    f.fill_rect(22, 21, 15, 1, (255, 172, 148, 255))
    f.fill_rect(19, 21, 2, 7, gun_dk)
    f.fill_rect(39, 21, 2, 7, gun_dk)
    f.fill_rect(24, 19, 2, 10, gun_md)
    f.fill_rect(35, 19, 2, 10, gun_md)
    f.draw_line(19, 24, 16, 22, gun_lt)
    f.draw_line(16, 22, 17, 17, gun_lt)
    f.fill_poly([(11, 18), (16, 18), (14, 28), (9, 28)], poly_md)
    f.draw_line(16, 18, 17, 22, gun_dk)
    f.draw_line(17, 22, 21, 20, gun_dk)
    f.fill_rect(47, 11, 4, 7, brass_dk)
    f.fill_rect(47, 12, 4, 2, brass_hi)
    f.fill_rect(51, 13, 2, 3, brass_hi)
    f.fill_rect(47, 18, 4, 2, gun_dk)
    f.fill_poly([(53, 14), (56, 10), (59, 13), (57, 17), (53, 16)], (255, 92, 28, 255))
    f.fill_poly([(53, 14), (56, 12), (57, 15), (53, 16)], (255, 206, 62, 255))
    f.put(54, 14, (255, 250, 196, 255))
    save("hud_weapon_3.png", _add_pixel_outline(f))


def _generate_payphones(save) -> None:
    """Detailed top-down 1990s Chicago brushed-steel & glass payphone booth (24x24)."""
    for f in range(3):
        ph = Image(24, 24)
        ox = 4 + (0 if f == 0 else (-1 if f == 1 else 1))
        oy = 4
        # Brushed aluminum & blue-tinted glass booth roof
        ph.fill_rect(ox, oy, 16, 16, (148, 158, 170, 255))
        ph.fill_rect(ox + 1, oy + 1, 14, 14, (58, 118, 164, 255))
        ph.fill_rect(ox + 2, oy + 2, 12, 12, (40, 86, 126, 255))
        # Diagonal glass reflection glint & recessed handset silhouette inside
        ph.draw_line(ox + 2, oy + 5, ox + 5, oy + 2, (144, 206, 238, 255))
        ph.draw_line(ox + 2, oy + 9, ox + 9, oy + 2, (112, 178, 218, 255))
        ph.fill_rect(ox + 5, oy + 5, 6, 7, (26, 32, 40, 255))
        ph.fill_rect(ox + 6, oy + 6, 4, 4, (196, 204, 214, 255))
        ph.fill_rect(ox + 7, oy + 7, 2, 2, (52, 60, 72, 255))
        # Brushed metal roof trim & corner brackets
        ph.draw_rect(ox, oy, 16, 16, (188, 198, 210, 255))
        for cx, cy in ((ox, oy), (ox + 14, oy), (ox, oy + 14), (ox + 14, oy + 14)):
            ph.fill_rect(cx, cy, 2, 2, (226, 232, 240, 255))
        ph = _add_pixel_outline(ph)
        if f != 0:
            # Acoustic golden ring-wave arcs & glowing top indicator
            ph.fill_rect(ox + 6, oy + 1, 4, 2, (255, 224, 88, 255))
            wave_c = (255, 222, 82, 255) if f == 1 else (255, 152, 42, 255)
            spread = 2 if f == 1 else 3
            for dy in range(-3, 4):
                curve = 0 if abs(dy) <= 1 else 1
                lx = ox - spread + curve
                rx = ox + 15 + spread - curve
                if 0 <= lx < 24:
                    ph.put(lx, 12 + dy, wave_c)
                if 0 <= rx < 24:
                    ph.put(rx, 12 + dy, wave_c)
        save(f"payphone_{f}.png", ph)


def _generate_fire_and_combat_fx(save) -> None:
    """Turbulent bullet splat, jagged muzzle flashes, flame jet, and looping fire."""
    fbm_fire = _make_fbm(199311)

    # Bullet metallic impact spark (12x12)
    sp = Image(12, 12)
    for rx, ry in ((1, 5), (10, 6), (5, 1), (6, 10), (2, 2), (9, 3), (3, 9), (9, 9)):
        sp.draw_line(6, 6, rx, ry, (255, 156, 36, 255))
    sp.fill_circle(6, 6, 2.2, (255, 234, 122, 255))
    sp.fill_rect(5, 5, 2, 2, (255, 254, 232, 255))
    save("splat.png", sp)

    # Jagged asymmetric muzzle flashes (16x16)
    for mf in range(2):
        muz = Image(16, 16)
        spikes = 7 if mf == 0 else 9
        r_max = 6.8 if mf == 0 else 7.6
        for y in range(16):
            for x in range(16):
                dx = x + 0.5 - 8.0
                dy = y + 0.5 - 8.0
                d = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                ray = 0.5 + 0.5 * math.cos(ang * spikes + mf * 1.4)
                n = fbm_fire(x * 0.45 + mf * 7.0, y * 0.45 + 3.0)
                eff_r = (2.4 + 4.4 * ray) * (0.75 + 0.45 * n)
                if d < eff_r and d < r_max:
                    u = 1.0 - d / max(1.0, eff_r)
                    heat = min(1.0, 0.36 + 0.72 * u)
                    muz.put(x, y, _sample_rgb_ramp(_FIRE_RAMP, heat))
        for sx, sy in ((2, 3), (13, 4), (3, 13), (12, 12)) if mf == 1 else ((3, 4), (12, 11)):
            muz.put(sx, sy, (255, 224, 96, 255))
        save(f"muzzle_{mf}.png", muz)

    # Expanding turbulent flamethrower puffs (16x24, 4 frames)
    for ff in range(4):
        fj = Image(16, 24)
        cy = 15.5 - ff * 2.1
        rad = 4.2 + ff * 1.45
        for y in range(24):
            for x in range(16):
                dx = x + 0.5 - 8.0
                dy = y + 0.5 - cy
                d = math.hypot(dx * 1.05, dy * 0.85)
                n = fbm_fire(x * 0.32 + ff * 3.1, y * 0.28 - ff * 2.4)
                eff_r = rad * (0.70 + 0.58 * n)
                if d < eff_r:
                    u = 1.0 - d / max(1.0, eff_r)
                    heat = max(0.14, 1.02 - ff * 0.09 - (1.0 - u) * 0.62 + (n - 0.5) * 0.32)
                    bayer = _BAYER4[y & 3][x & 3]
                    if u > 0.22 or (u / 0.22) > bayer:
                        fj.put(x, y, _sample_rgb_ramp(_FIRE_RAMP, heat))
        save(f"flame_jet_{ff}.png", fj)

    # Seamless 8-frame looping street/wreck fire plume (24x24)
    for f in range(8):
        fi = Image(24, 24)
        phase = 2.0 * math.pi * f / 8.0
        ox = math.cos(phase) * 2.2
        oy = math.sin(phase) * 2.2
        for y in range(24):
            for x in range(24):
                dx = x + 0.5 - (12.0 + math.sin(phase + y * 0.18) * 1.2)
                dy = (y + 0.5 - 12.5) * 0.92
                d = math.hypot(dx, dy)
                ang = math.atan2(dy, dx)
                n = fbm_fire((x + 0.5) * 0.24 + ox, (y + 0.5) * 0.24 + oy)
                lick = 0.5 + 0.5 * math.cos(ang * 4.0 + phase + n * 3.0)
                eff_r = (7.2 + 3.4 * lick) * (0.72 + 0.50 * n)
                if d < eff_r and d < 11.4:
                    u = 1.0 - d / max(1.0, eff_r)
                    bayer = _BAYER4[y & 3][x & 3]
                    if u > 0.20 or (u / 0.20) > bayer:
                        heat = min(1.0, 0.22 + 0.84 * u + (n - 0.5) * 0.28)
                        fi.put(x, y, _sample_rgb_ramp(_FIRE_RAMP, heat))
        # Two rising looping embers per frame
        for e_off in (0, 4):
            ef = (f + e_off) % 8
            ex = int(round(12.0 + math.sin(ef * 1.2 + e_off) * 4.5))
            ey = int(round(9.0 - ef * 0.9))
            if 1 <= ex < 23 and 1 <= ey < 23:
                fi.put(ex, ey, (255, 224, 96, 255))
        save(f"fire_{f}.png", fi)


def _generate_crate_smash(save) -> None:
    """Tumbling wooden planks, iron corner shards & fading sawdust (20x20, 12 frames)."""
    shards = [
        (-1.0, -0.9, 5.2, 2.2, 0.4, 0.35),
        (1.0, -0.8, 4.8, 2.0, -0.5, -0.42),
        (-0.9, 1.0, 5.0, 2.2, 1.1, -0.38),
        (0.95, 0.9, 4.6, 2.0, -1.0, 0.44),
        (0.1, -1.1, 3.8, 1.8, 0.8, 0.50),
        (-1.1, 0.15, 3.6, 1.8, -0.7, -0.48),
        (1.1, 0.05, 3.6, 1.8, 1.4, 0.40),
        (-0.1, 1.1, 3.8, 1.8, -1.3, -0.45),
    ]
    wood_lt = (206, 154, 92, 255)
    wood_md = (158, 108, 58, 255)
    wood_dk = (94, 58, 28, 255)
    iron = (68, 76, 86, 255)
    dust = (176, 146, 104, 255)
    fbm_dust = _make_fbm(199319)

    for cf in range(12):
        cs = Image(20, 20)
        planks = Image(20, 20)
        t = cf / 11.0
        # Expanding & Bayer-dissipating sawdust cloud in frames 0..7 (no outline on dust specks)
        if cf <= 7:
            dust_r = 4.5 + t * 8.5
            fade = max(0.0, 1.0 - t * 1.25)
            for y in range(20):
                for x in range(20):
                    d = math.hypot(x + 0.5 - 10.0, y + 0.5 - 10.0)
                    n = fbm_dust(x * 0.35, y * 0.35)
                    if d < dust_r * (0.7 + 0.5 * n):
                        u = (1.0 - d / max(1.0, dust_r)) * fade
                        if u > _BAYER4[y & 3][x & 3] * 0.72 + 0.12:
                            cs.put(x, y, dust)

        # Tumbling outward-flying crate planks (outlined cleanly without outlining dust)
        reach = 1.8 + 7.2 * (1.0 - math.exp(-3.2 * t))
        shrink = max(0.45, 1.0 - max(0.0, t - 0.55) * 1.1)
        for idx, (vx, vy, plen, pwid, ang0, spin) in enumerate(shards):
            cx = 10.0 + vx * reach
            cy = 10.0 + vy * reach
            ang = ang0 + spin * cf
            ca, sa = math.cos(ang), math.sin(ang)
            hl = plen * 0.5 * shrink
            hw = pwid * 0.5
            for y in range(20):
                for x in range(20):
                    dx = x + 0.5 - cx
                    dy = y + 0.5 - cy
                    lx = dx * ca + dy * sa
                    ly = -dx * sa + dy * ca
                    if abs(lx) <= hl and abs(ly) <= hw:
                        if idx < 4 and lx > hl - 1.1:
                            planks.put(x, y, iron)
                        elif ly < -hw + 0.9:
                            planks.put(x, y, wood_lt)
                        elif ly > hw - 0.9:
                            planks.put(x, y, wood_dk)
                        else:
                            planks.put(x, y, wood_md)
        outlined_planks = _add_pixel_outline(planks, (36, 24, 14, 255))
        for y in range(20):
            for x in range(20):
                px = outlined_planks.get(x, y)
                if px[3] > 0:
                    cs.put(x, y, px)
        save(f"crate_smash_{cf:02d}.png", cs)


def _generate_hud_powerups(save) -> None:
    """Clean, text-free, transparent-background HUD powerup icons (44x38)."""
    for state, suffix in ((False, "off"), (True, "on")):
        # 1. Tactical Kevlar Vest (hud_armour_off/on.png)
        v = Image(44, 38)
        hi = (140, 248, 255, 255) if state else (86, 100, 114, 255)
        md = (56, 186, 218, 255) if state else (60, 70, 80, 255)
        dk = (32, 114, 146, 255) if state else (40, 46, 54, 255)
        strap = (38, 48, 60, 255)
        # Shoulder straps + buckles
        v.fill_rect(12, 4, 5, 6, md)
        v.fill_rect(27, 4, 5, 6, md)
        v.fill_rect(12, 4, 5, 2, hi)
        v.fill_rect(27, 4, 5, 2, hi)
        v.fill_rect(13, 8, 3, 2, strap)
        v.fill_rect(28, 8, 3, 2, strap)
        # Main vest torso & lower waist flaps
        v.fill_poly([(10, 9), (17, 9), (19, 13), (25, 13), (27, 9), (34, 9), (35, 32), (9, 32)], md)
        v.fill_rect(10, 9, 7, 2, hi)
        v.fill_rect(27, 9, 7, 2, hi)
        v.fill_rect(9, 27, 26, 5, dk)
        # Ceramic chest armor plate + mag pouches
        v.fill_rect(14, 15, 16, 10, dk)
        v.fill_rect(15, 16, 14, 8, hi)
        v.fill_rect(15, 18, 14, 6, md)
        v.draw_line(15, 16, 28, 16, hi)
        for px in (11, 18, 25, 30):
            v.fill_rect(px, 27, 4, 4, strap)
            v.fill_rect(px, 27, 4, 1, hi)
        save(f"hud_armour_{suffix}.png", _add_pixel_outline(v))

        # 2. Ornate Brass/Gold Jail Key (hud_jailfree_off/on.png)
        k = Image(44, 38)
        g_hi = (255, 240, 140, 255) if state else (118, 106, 82, 255)
        g_md = (232, 174, 44, 255) if state else (86, 76, 58, 255)
        g_dk = (146, 94, 20, 255) if state else (54, 48, 38, 255)
        # Bow ring on left (diamond/oval with open center)
        k.fill_circle(12, 18, 7.5, g_md)
        k.fill_circle(12, 17, 6.0, g_hi)
        k.fill_circle(12, 18, 5.5, g_md)
        k.fill_circle(12, 18, 3.0, (0, 0, 0, 0))
        # Collar + cylindrical shaft + tip
        k.fill_rect(18, 14, 3, 8, g_hi)
        k.fill_rect(18, 19, 3, 3, g_dk)
        k.fill_rect(21, 16, 17, 4, g_md)
        k.fill_rect(21, 16, 17, 1, g_hi)
        k.fill_rect(21, 19, 17, 1, g_dk)
        # Stepped bit teeth hanging down on right
        k.fill_rect(29, 20, 8, 7, g_md)
        k.fill_rect(29, 20, 2, 7, g_hi)
        k.fill_rect(35, 20, 2, 7, g_dk)
        k.fill_rect(32, 24, 2, 3, (0, 0, 0, 0))  # notch between teeth
        save(f"hud_jailfree_{suffix}.png", _add_pixel_outline(k))

        # 3. Winged Turbo Lightning Badge (hud_speed_off/on.png)
        t = Image(44, 38)
        w_hi = (122, 252, 164, 255) if state else (82, 106, 90, 255)
        w_dk = (36, 164, 88, 255) if state else (46, 60, 52, 255)
        b_hi = (255, 242, 120, 255) if state else (112, 108, 86, 255)
        b_md = (255, 162, 36, 255) if state else (76, 72, 58, 255)
        # Twin swept horizontal aerodynamic wings
        for side_dir in (-1, 1):
            cx = 22
            for row, span in ((11, 16), (16, 14), (21, 11)):
                x0 = cx + side_dir * 4
                x1 = cx + side_dir * span
                xa, xb = min(x0, x1), max(x0, x1)
                t.fill_rect(xa, row, xb - xa, 3, w_dk)
                t.fill_rect(xa, row, xb - xa, 1, w_hi)
        # Central lightning bolt
        t.fill_poly([(24, 5), (16, 18), (22, 18), (19, 32), (29, 17), (23, 17)], b_md)
        t.fill_poly([(23, 7), (18, 17), (22, 17), (25, 10)], b_hi)
        save(f"hud_speed_{suffix}.png", _add_pixel_outline(t))


def generate_objects(obj_dir: Path, *, overwrite: bool = False) -> list[str]:
    """Generate props, projectiles, fire/explosion frames, arrow, and HUD icons."""
    obj_dir.mkdir(parents=True, exist_ok=True)
    written: list[str] = []

    def save(name: str, img: Image) -> None:
        p = obj_dir / name
        img.write_png(p, overwrite=overwrite)
        written.append(str(p))

    # 1. Mission Arrow pointing NORTH (-y, top of PNG) as arrow_sprite documents
    arrow = Image(24, 24)
    arrow.fill_poly([(12, 1), (22, 13), (15, 13), (15, 22), (9, 22), (9, 13), (2, 13)], (14, 12, 10, 255))
    arrow.fill_poly([(12, 3), (20, 12), (14, 12), (14, 21), (10, 21), (10, 12), (4, 12)], (252, 198, 54, 255))
    arrow.fill_poly([(12, 4), (17, 11), (13, 11), (13, 19), (11, 19), (11, 11), (7, 11)], (255, 236, 132, 255))
    save("arrow.png", arrow)

    # 2. Payphone booth (OBJ_PHONE = 0x28): 3 frames (0 still, 1/2 rocking ring)
    _generate_payphones(save)

    # 3. Courier briefcase
    bc = Image(18, 14)
    bc.fill_rect(2, 3, 14, 9, (98, 56, 30, 255))
    bc.draw_rect(2, 3, 14, 9, (28, 18, 12, 255))
    bc.fill_rect(6, 1, 6, 2, (48, 32, 20, 255))  # handle
    bc.fill_rect(4, 3, 2, 9, (224, 184, 72, 255))  # brass clasp straps
    bc.fill_rect(12, 3, 2, 9, (224, 184, 72, 255))
    save("briefcase.png", bc)

    # 4. Bullet (south-facing +y) & Muzzle flashes
    bul = Image(8, 16)
    bul.fill_rect(3, 2, 2, 9, (255, 196, 68, 255))
    bul.fill_rect(3, 11, 2, 3, (255, 248, 192, 255))
    bul.fill_rect(3, 0, 2, 2, (255, 120, 32, 180))
    save("bullet.png", bul)

    # 4b. Bullet impact splat, muzzle flashes, flame jet, looping fire
    _generate_fire_and_combat_fx(save)

    # 5. Rocket (pointing north -y along flight)
    for rf in range(2):
        rkt = Image(12, 24)
        rkt.fill_rect(4, 3, 4, 12, (148, 156, 164, 255))
        rkt.fill_poly([(6, 0), (9, 4), (3, 4)], (216, 56, 42, 255))
        rkt.fill_rect(2, 12, 8, 2, (74, 80, 88, 255))
        ex_h = 7 if rf == 0 else 9
        rkt.fill_rect(4, 15, 4, ex_h, (255, 164, 48, 235))
        rkt.fill_rect(5, 15, 2, ex_h - 2, (255, 242, 160, 255))
        save(f"rocket_{rf}.png", rkt)

    _generate_explosion_frames(save)

    # 7. Trash can, Dumpster, Crate (+ smash), Cone, Barricade
    tc = Image(16, 16)
    tc.fill_circle(8, 8, 6.0, (24, 26, 30, 255))
    tc.fill_circle(8, 8, 5.0, (124, 132, 142, 255))
    tc.fill_circle(8, 8, 3.0, (158, 166, 176, 255))
    tc.fill_rect(7, 7, 2, 2, (74, 80, 88, 255))
    save("trashcan.png", tc)

    dmp = Image(28, 44)
    dmp.fill_rect(2, 2, 24, 40, (28, 78, 52, 255))
    dmp.draw_rect(2, 2, 24, 40, (14, 26, 18, 255))
    dmp.fill_rect(4, 4, 20, 36, (38, 102, 68, 255))
    for ly in (10, 18, 26, 34):
        dmp.fill_rect(4, ly, 20, 2, (22, 54, 38, 255))
    dmp.fill_rect(1, 8, 2, 6, (68, 74, 82, 255))
    dmp.fill_rect(25, 8, 2, 6, (68, 74, 82, 255))
    save("dumpster.png", dmp)

    cr = Image(20, 20)
    cr.fill_rect(2, 2, 16, 16, (158, 112, 64, 255))
    cr.draw_rect(2, 2, 16, 16, (72, 46, 22, 255))
    cr.draw_line(3, 3, 16, 16, (112, 76, 38, 255))
    cr.draw_line(16, 3, 3, 16, (112, 76, 38, 255))
    save("crate.png", cr)

    _generate_crate_smash(save)

    cone = Image(12, 12)
    cone.fill_circle(6, 6, 4.5, (236, 98, 24, 255))
    cone.fill_circle(6, 6, 2.5, (246, 246, 246, 255))
    cone.fill_circle(6, 6, 1.2, (236, 98, 24, 255))
    save("traffic_cone.png", cone)

    bar = Image(32, 16)
    bar.fill_rect(2, 4, 28, 8, (216, 116, 34, 255))
    bar.draw_rect(2, 4, 28, 8, (32, 24, 18, 255))
    for bx in range(4, 28, 8):
        bar.fill_rect(bx, 5, 4, 6, (244, 244, 238, 255))
    save("barricade.png", bar)

    # 8. Original 1990s Backlit Pager / LCD HUD sprites (SpriteCategory::Arrow HUD slots)
    def draw_chicago_star(img: Image, cx: float, cy: float, r_out: float, r_in: float, col: Color) -> None:
        pts: list[tuple[float, float]] = []
        for i in range(12):
            ang = -math.pi / 2 + i * math.pi / 6
            r = r_out if i % 2 == 0 else r_in
            pts.append((cx + math.cos(ang) * r, cy + math.sin(ang) * r))
        img.fill_poly(pts, col, blend=True)

    def make_lcd_bezel(w: int, h: int, rim_col: Color) -> Image:
        card = Image(w, h)
        # Outer brushed charcoal bezel with chamfered 1px corners
        card.fill_rect(1, 0, w - 2, h, (12, 14, 18, 255))
        card.fill_rect(0, 1, w, h - 2, (12, 14, 18, 255))
        card.fill_rect(1, 1, w - 2, h - 2, (36, 40, 48, 255))
        card.fill_rect(2, 1, w - 4, 1, (82, 90, 102, 255))
        card.fill_rect(1, 2, 1, h - 4, (68, 74, 86, 255))
        card.fill_rect(2, h - 2, w - 4, 1, (18, 20, 24, 255))
        # Recessed backlit EL LCD display window
        card.draw_rect(3, 3, w - 6, h - 6, rim_col)
        for y in range(4, h - 4):
            t = (y - 4) / max(1, h - 9)
            base = lerp_color((16, 38, 24, 255), (24, 54, 30, 255), t)
            if y % 2 == 0:
                base = rgb(base[0] - 2, base[1] - 3, base[2] - 2)
            card.fill_rect(4, y, w - 8, 1, base)
        return card

    # hud_pager.png (160x60): 1990s alphanumeric belt-clip pager housing
    pager = Image(160, 60)
    # Top belt-clip latch tab
    pager.fill_rect(108, 0, 30, 4, (16, 18, 22, 255))
    pager.fill_rect(110, 1, 26, 2, (64, 70, 82, 255))
    # Main brushed charcoal housing with chamfered corners
    pager.fill_rect(2, 3, 156, 55, (12, 14, 18, 255))
    pager.fill_rect(1, 4, 158, 53, (12, 14, 18, 255))
    for y in range(4, 57):
        col = (38, 42, 50, 255) if y % 2 == 0 else (33, 37, 45, 255)
        pager.fill_rect(2, y, 156, 1, col)
    # Bevel highlights & shadows
    pager.fill_rect(3, 4, 154, 1, (92, 100, 114, 255))
    pager.fill_rect(2, 5, 1, 51, (76, 84, 96, 255))
    pager.fill_rect(3, 56, 154, 1, (16, 18, 22, 255))
    pager.fill_rect(157, 5, 1, 51, (18, 20, 26, 255))
    # Left rubberized belt-clip grip ribs
    for gy in range(13, 47, 5):
        pager.fill_rect(5, gy, 6, 2, (20, 22, 28, 255))
        pager.fill_rect(5, gy + 2, 6, 1, (58, 64, 74, 255))
    # Recessed bezel frame around LCD window (PAGER_WIN: x=18..142, y=12..38)
    pager.fill_rect(15, 9, 130, 32, (16, 18, 22, 255))
    pager.draw_rect(16, 10, 128, 30, (58, 66, 74, 255))
    pager.fill_rect(17, 11, 126, 1, (10, 12, 14, 255))
    # Backlit green-amber EL LCD screen (exact 18..142, 12..38)
    for y in range(12, 38):
        t = (y - 12) / 25.0
        c = lerp_color((22, 56, 26, 255), (38, 82, 34, 255), t)
        if y % 2 == 0:
            c = rgb(c[0] - 2, c[1] - 4, c[2] - 2)
        pager.fill_rect(18, y, 124, 1, c)
    # Subtle warm amber EL side glow accents inside LCD corners
    pager.fill_rect(18, 12, 3, 26, (48, 84, 34, 255))
    pager.fill_rect(139, 12, 3, 26, (48, 84, 34, 255))
    # Recessed LED socket at PAGER_LED_X=22, PAGER_LED_Y=38 (8x8 area)
    pager.fill_rect(22, 39, 8, 8, (18, 20, 24, 255))
    pager.fill_circle(26, 42, 3.0, (54, 24, 20, 255))
    # Small "CHI-93" backlit LCD badge
    pager.fill_rect(36, 43, 44, 10, (14, 18, 16, 255))
    pager.draw_rect(36, 43, 44, 10, (66, 74, 82, 255))
    pager.fill_rect(37, 44, 42, 8, (22, 48, 26, 255))
    draw_text(pager, "CHI-93", 58, 45, 1, 1, (194, 248, 108, 255), center=True)
    # Three crisp tactile pixel buttons on lower right bezel
    for bx, top_c, body_c, pip_c in (
        (86, (94, 102, 116, 255), (48, 54, 64, 255), (112, 224, 244, 255)),
        (106, (92, 184, 112, 255), (38, 102, 56, 255), (186, 255, 138, 255)),
        (126, (236, 174, 68, 255), (146, 92, 26, 255), (255, 228, 124, 255)),
    ):
        pager.fill_rect(bx, 43, 16, 10, (14, 16, 20, 255))
        pager.fill_rect(bx + 1, 44, 14, 8, body_c)
        pager.fill_rect(bx + 1, 44, 14, 2, top_c)
        pager.fill_rect(bx + 6, 47, 4, 2, pip_c)
    save("hud_pager.png", pager)

    # hud_pager_led.png (8x8): glowing amber/red LCD indicator dot
    led = Image(8, 8)
    led.fill_circle(4, 4, 3.5, (72, 18, 12, 255))
    led.fill_circle(4, 4, 2.8, (236, 72, 24, 255))
    led.fill_circle(4, 4, 1.8, (255, 186, 56, 255))
    led.put(3, 3, (255, 246, 192, 255))
    save("hud_pager_led.png", led)

    # hud_car_plaque.png (227x34): matching 1990s backlit LCD status bar
    plaque = Image(227, 34)
    plaque.fill_rect(1, 0, 225, 34, (12, 14, 18, 255))
    plaque.fill_rect(0, 1, 227, 32, (12, 14, 18, 255))
    for y in range(1, 33):
        c = (38, 42, 50, 255) if y % 2 == 0 else (32, 36, 44, 255)
        plaque.fill_rect(1, y, 225, 1, c)
    plaque.fill_rect(2, 1, 223, 1, (88, 96, 110, 255))
    plaque.fill_rect(2, 32, 223, 1, (16, 18, 22, 255))
    # Side status indicator pips
    plaque.fill_rect(4, 14, 3, 6, (242, 176, 56, 255))
    plaque.fill_rect(220, 14, 3, 6, (72, 220, 132, 255))
    # Recessed green-amber backlit LCD readout strip
    plaque.draw_rect(9, 4, 209, 26, (66, 74, 84, 255))
    for y in range(5, 29):
        t = (y - 5) / 23.0
        c = lerp_color((20, 50, 24, 255), (32, 70, 30, 255), t)
        if y % 2 == 0:
            c = rgb(c[0] - 2, c[1] - 3, c[2] - 2)
        plaque.fill_rect(10, y, 207, 1, c)
    save("hud_car_plaque.png", plaque)

    _generate_hud_weapons(save)

    amb_hi = (255, 220, 88, 255)
    amb_lo = (206, 132, 34, 255)
    cyn_hi = (104, 244, 248, 255)
    cyn_lo = (48, 172, 198, 255)
    red_hi = (255, 112, 68, 255)
    grn_hi = (146, 252, 112, 255)
    dark_px = (10, 22, 14, 255)

    # hud_brief_icon_0..5.png (48x60): handset, speech bubble, mobile phone, dossier, CPD star, skull
    for b_idx, (b_lbl, rim_c) in enumerate((
        ("TEL", (212, 164, 58, 255)),
        ("TLK", (68, 188, 212, 255)),
        ("MOB", (112, 212, 92, 255)),
        ("INF", (224, 178, 72, 255)),
        ("CPD", (72, 168, 232, 255)),
        ("KIL", (224, 78, 62, 255)),
    )):
        bi = make_lcd_bezel(48, 60, rim_c)
        if b_idx == 0:
            # Classic payphone handset + ring waves
            bi.fill_rect(13, 14, 9, 7, amb_hi)
            bi.fill_rect(26, 14, 9, 7, amb_hi)
            bi.fill_rect(18, 12, 12, 5, amb_lo)
            bi.draw_rect(13, 14, 9, 7, dark_px)
            bi.draw_rect(26, 14, 9, 7, dark_px)
            # Coiled cord down left side
            for cy in range(22, 39, 4):
                bi.fill_rect(15, cy, 4, 2, amb_lo)
            # Ring arcs
            bi.draw_rect(11, 9, 26, 2, grn_hi)
        elif b_idx == 1:
            # Speech bubble with 3 dots
            bi.fill_rect(10, 14, 28, 18, dark_px)
            bi.fill_rect(11, 15, 26, 16, cyn_hi)
            bi.fill_rect(13, 17, 22, 12, (20, 52, 48, 255))
            bi.fill_poly([(16, 31), (22, 31), (14, 38)], cyn_hi)
            for dx in (17, 23, 29):
                bi.fill_rect(dx, 22, 3, 3, amb_hi)
        elif b_idx == 2:
            # 1990s brick mobile phone with telescoping antenna
            bi.fill_rect(30, 8, 2, 10, amb_hi)
            bi.fill_rect(16, 16, 16, 26, dark_px)
            bi.fill_rect(17, 17, 14, 24, (74, 88, 96, 255))
            bi.fill_rect(19, 19, 10, 7, grn_hi)  # tiny green LCD
            for ky in range(28, 39, 3):
                for kx in range(19, 29, 3):
                    bi.fill_rect(kx, ky, 2, 2, amb_hi)
        elif b_idx == 3:
            # Intelligence dossier folder
            bi.fill_rect(12, 12, 10, 4, amb_lo)
            bi.fill_rect(12, 15, 24, 26, dark_px)
            bi.fill_rect(13, 16, 22, 24, amb_hi)
            bi.fill_rect(15, 19, 18, 3, red_hi)
            for ly in (25, 29, 33):
                bi.fill_rect(15, ly, 16, 2, dark_px)
        elif b_idx == 4:
            # Chicago 6-point CPD star badge
            bi.fill_circle(24, 27, 13.0, (24, 48, 86, 255))
            draw_chicago_star(bi, 24, 27, 11.0, 5.0, amb_hi)
            draw_chicago_star(bi, 24, 27, 8.0, 3.6, cyn_hi)
            bi.fill_circle(24, 27, 2.5, (24, 48, 86, 255))
        else:
            # Skull icon
            bi.fill_circle(24, 23, 9.5, dark_px)
            bi.fill_circle(24, 23, 8.5, amb_hi)
            bi.fill_rect(18, 30, 12, 8, amb_lo)
            bi.fill_rect(19, 21, 4, 4, dark_px)
            bi.fill_rect(25, 21, 4, 4, dark_px)
            bi.fill_rect(23, 26, 2, 3, dark_px)
            for tx in range(20, 29, 3):
                bi.fill_rect(tx, 33, 2, 4, dark_px)
        draw_text(bi, b_lbl, 24, 46, 1, 1, grn_hi, outline=dark_px, center=True)
        save(f"hud_brief_icon_{b_idx}.png", bi)

    # hud_cop_off/on.png (28x28): original Chicago 6-point CPD star badge
    for state, suffix in ((False, "off"), (True, "on")):
        cop = Image(28, 28)
        rim = (12, 16, 24, 255)
        bg_c = (32, 62, 112, 255) if state else (28, 34, 44, 255)
        star_outer = (255, 214, 72, 255) if state else (76, 86, 102, 255)
        star_inner = (138, 234, 255, 255) if state else (54, 62, 74, 255)
        cop.fill_circle(14, 14, 13.0, rim)
        cop.fill_circle(14, 14, 11.5, bg_c)
        if state:
            # Red/blue police flash pips along badge rim
            cop.fill_circle(7, 7, 2.0, (255, 64, 56, 255))
            cop.fill_circle(21, 7, 2.0, (64, 168, 255, 255))
        draw_chicago_star(cop, 14, 14, 10.0, 4.6, star_outer)
        draw_chicago_star(cop, 14, 14, 6.2, 2.8, star_inner)
        cop.fill_circle(14, 14, 2.0, bg_c)
        save(f"hud_cop_{suffix}.png", cop)

    _generate_hud_powerups(save)

    manifest = {
        "arrow": {"file": "arrow.png", "facing": "north", "category": "Arrow"},
        "objects": {
            "payphone": ["payphone_0.png", "payphone_1.png", "payphone_2.png"],
            "briefcase": ["briefcase.png"],
            "bullet": ["bullet.png"],
            "muzzle": ["muzzle_0.png", "muzzle_1.png"],
            "rocket": ["rocket_0.png", "rocket_1.png"],
            "flame_jet": [f"flame_jet_{i}.png" for i in range(4)],
            "splat": ["splat.png"],
            "fire": [f"fire_{i}.png" for i in range(8)],
            "explosion_64x64": [f"explosion_{i:02d}.png" for i in range(12)],
            "trashcan": ["trashcan.png"],
            "dumpster": ["dumpster.png"],
            "crate": ["crate.png"],
            "crate_smash": [f"crate_smash_{i:02d}.png" for i in range(12)],
            "traffic_cone": ["traffic_cone.png"],
            "barricade": ["barricade.png"],
        },
    }
    write_text_file(obj_dir / "manifest.json", json.dumps(manifest, indent=2) + "\n", overwrite=overwrite)
    return written


def _cli() -> int:
    import argparse

    parser = argparse.ArgumentParser(description="Generate Windy City procedural sprite sheets.")
    parser.add_argument("--peds", action="store_true", help="Regenerate Windy City ped frames (0..=188).")
    parser.add_argument("--force", action="store_true", help="Overwrite existing PNG and manifest files.")
    args = parser.parse_args()

    if not args.peds:
        parser.print_help()
        return 1

    root = Path(__file__).resolve().parents[2]
    peds_dir = root / "campaigns" / "windy_city" / "src" / "sprites" / "peds"
    written = generate_peds(peds_dir, overwrite=args.force)
    print(f"Generated {len(written)} ped frames under {peds_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(_cli())
