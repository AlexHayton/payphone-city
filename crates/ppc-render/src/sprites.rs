//! Sprites: cars, people, objects and (later) particles, drawn as instanced
//! quads lying flat at their height, palette-indexed like the city.
//!
//! Sources: Carnage3D `src/SpriteBatch.cpp` and `gamedata/shaders/sprites.glsl`
//! (MIT, © 2019 jericho) for flat quads sorted by height then draw order, and
//! `StyleData::GetSpritePaletteIndex` for remaps. Implementation ours.
//!
//! - Sprites go into one 8-bit atlas, shelf-packed, so every sprite and
//!   every remap of it share one texture and one draw.
//! - A sprite's palette comes from the same palette list as the tiles
//!   ([`StyleTables`]): G24 sprite or remap CLUTs, or GRY remap tables.
//! - Instances carry a *draw* angle: clockwise radians applied to the art as
//!   stored. The game's art faces south when unrotated, so a thing heading
//!   `h` (clockwise from north) is drawn at `h + π` ([`draw_angle`]). AmiGTA1
//!   proved this with a test picture (`gta_player.h`, `GTA_SPRITE_ART_SOUTH`:
//!   "draw = heading + 128"); a parked car on the south side of a
//!   NYC road then faces east, with the traffic.
//! - Colour 0 is transparent. Sprites test against the city's depth but do
//!   not write it, so they are drawn in order: lowest first, then in the order
//!   they were added.

use ppc_formats::style::{Colour, SpriteCategory, Style};

use crate::camera::Camera;
use crate::city::{DEPTH_FORMAT, SSR_GBUF_FORMAT};
use crate::style_tables::ATLAS_WIDTH;

/// Where each sprite sits in the atlas: `[x, y, width, height]`.
pub type AtlasRect = [u16; 4];

/// All of a style's sprites, packed into one 8-bit image, and each sprite's
/// deltas (dents, open doors) as images of their own: the delta's pixels on
/// colour 0, so one drawn over the sprite patches it.
#[derive(Debug, Clone)]
pub struct SpriteAtlas {
    /// [`ATLAS_WIDTH`] wide.
    pub pixels: Vec<u8>,
    pub height: usize,
    /// Per sprite index.
    pub rects: Vec<AtlasRect>,
    /// Per sprite index, per delta.
    pub deltas: Vec<Vec<AtlasRect>>,
    /// The garage guide's chevron (ours, painted below), and the palette it
    /// is drawn in.
    pub guide: AtlasRect,
    pub guide_palette: u16,
}

/// The garage guide's chevron: its size in pixels, and how it is painted.
pub const GUIDE_W: usize = 26;
pub const GUIDE_H: usize = 16;
const GUIDE_FILL: [u8; 3] = [255, 210, 40];
const GUIDE_EDGE: [u8; 3] = [60, 40, 0];

/// The palette (in [`crate::style_tables::StyleTables`] numbering) the
/// guide is drawn in, and its colours as RGB: the arrow sprite's own, since
/// every style has one.
fn guide_colours(style: &Style) -> (u16, Vec<[u8; 3]>) {
    let arrow = style.sprite_index(SpriteCategory::Arrow, 0).unwrap_or(0);
    let palette = sprite_palette(style, arrow, SpriteColours::Own);
    let rgb = match &style.colour {
        Colour::G24(c) => c
            .cluts
            .get(palette as usize)
            .map(|p| p.iter().map(|c| [c[0], c[1], c[2]]).collect())
            .unwrap_or_default(),
        Colour::Gry(c) => (0..=255).map(|i| c.rgb8(i)).collect(),
    };
    (palette, rgb)
}

/// The palette index (never 0, which is clear) whose colour is nearest `want`.
fn nearest(rgb: &[[u8; 3]], want: [u8; 3]) -> u8 {
    let dist = |c: &[u8; 3]| {
        (0..3)
            .map(|k| (i32::from(c[k]) - i32::from(want[k])).pow(2))
            .sum::<i32>()
    };
    (1..rgb.len().min(256))
        .min_by_key(|&i| dist(&rgb[i]))
        .unwrap_or(1) as u8
}

/// The guide's art, pointing north: a bold amber chevron with a dark edge,
/// like paint on a road. Clear (0) where nothing is drawn.
fn guide_image(rgb: &[[u8; 3]]) -> Vec<u8> {
    let (fill, edge) = (nearest(rgb, GUIDE_FILL), nearest(rgb, GUIDE_EDGE));
    // Is (x, y) inside the chevron: two arms rising from the middle
    // outward, `thick` rows deep.
    let inside = |x: i32, y: i32| {
        let half = GUIDE_W as i32 / 2;
        let dx = (x - half).abs().min(half - 1);
        // The centre line runs down as it goes out: the tip is at the top.
        let line = 2 + dx * 9 / half;
        (y - line).abs() <= 2 && x >= 0 && x < GUIDE_W as i32
    };
    let mut img = vec![0u8; GUIDE_W * GUIDE_H];
    for y in 0..GUIDE_H as i32 {
        for x in 0..GUIDE_W as i32 {
            let here = inside(x, y);
            let edged = !here
                && [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .iter()
                    .any(|&(a, b)| inside(x + a, y + b));
            img[y as usize * GUIDE_W + x as usize] = if here {
                fill
            } else if edged {
                edge
            } else {
                0
            };
        }
    }
    img
}

impl SpriteAtlas {
    /// Shelf-pack every sprite and delta, tallest first, with one pixel
    /// between them so nothing bleeds.
    pub fn new(style: &Style) -> Self {
        const GAP: usize = 1;
        // (sprite, delta) pairs; `None` is the sprite itself.
        let mut items: Vec<(usize, Option<usize>)> = Vec::new();
        for (i, sp) in style.sprites.iter().enumerate() {
            items.push((i, None));
            items.extend((0..sp.deltas.len()).map(|k| (i, Some(k))));
        }
        let size = |i: usize| {
            let sp = &style.sprites[i];
            (sp.width as usize, sp.height as usize)
        };
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&n| {
            let (w, h) = size(items[n].0);
            (std::cmp::Reverse(h), std::cmp::Reverse(w), n)
        });
        let mut placed = vec![[0u16; 4]; items.len()];
        let (mut x, mut y, mut shelf) = (0usize, 0usize, 0usize);
        for &n in &order {
            let (w, h) = size(items[n].0);
            if x + w > ATLAS_WIDTH {
                x = 0;
                y += shelf + GAP;
                shelf = 0;
            }
            placed[n] = [x as u16, y as u16, w as u16, h as u16];
            x += w + GAP;
            shelf = shelf.max(h);
        }
        let packed = (y + shelf).max(1);
        // The guide's chevron under the sprites.
        let guide = [0, (packed + GAP) as u16, GUIDE_W as u16, GUIDE_H as u16];
        let height = packed + GAP + GUIDE_H;
        let (guide_palette, guide_rgb) = guide_colours(style);
        let mut pixels = vec![0u8; ATLAS_WIDTH * height];
        let chevron = guide_image(&guide_rgb);
        for row in 0..GUIDE_H {
            let at = (guide[1] as usize + row) * ATLAS_WIDTH;
            pixels[at..at + GUIDE_W].copy_from_slice(&chevron[row * GUIDE_W..(row + 1) * GUIDE_W]);
        }
        let mut rects = vec![[0u16; 4]; style.sprites.len()];
        let mut deltas: Vec<Vec<AtlasRect>> = style
            .sprites
            .iter()
            .map(|sp| vec![[0u16; 4]; sp.deltas.len()])
            .collect();
        for (n, &(i, delta)) in items.iter().enumerate() {
            let r = placed[n];
            let (w, h) = size(i);
            let image = match delta {
                None => {
                    rects[i] = r;
                    style.sprite(i).map(|img| img.to_vec())
                }
                Some(k) => {
                    deltas[i][k] = r;
                    let mut img = vec![0u8; w * h];
                    style.apply_delta(i, k, &mut img).ok().map(|()| img)
                }
            };
            let Some(image) = image else {
                continue;
            };
            for row in 0..h {
                let at = (r[1] as usize + row) * ATLAS_WIDTH + r[0] as usize;
                pixels[at..at + w].copy_from_slice(&image[row * w..(row + 1) * w]);
            }
        }
        SpriteAtlas {
            pixels,
            height,
            rects,
            deltas,
            guide,
            guide_palette,
        }
    }
}

/// Which colours a sprite is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpriteColours {
    /// Its own palette.
    Own,
    /// Remap `remap` (1..=12; 0 means none) of car record `car`.
    Car { car: usize, remap: u8 },
    /// A pedestrian dressed in GRY remap table `table` (0 means none), as
    /// the simulation names them.
    Ped { table: u8 },
}

/// The palette, in [`crate::style_tables::StyleTables`] numbering, for a sprite.
pub fn sprite_palette(style: &Style, sprite: usize, colours: SpriteColours) -> u16 {
    match (&style.colour, colours) {
        (Colour::G24(c), SpriteColours::Car { car, remap }) if remap > 0 => c
            .remap_palette(car * ppc_formats::style::CAR_REMAPS + remap as usize - 1)
            .unwrap_or(0),
        (Colour::G24(c), SpriteColours::Ped { table }) if table > 0 => {
            c.ped_palette(table).unwrap_or(0)
        }
        (Colour::G24(c), _) => style
            .sprites
            .get(sprite)
            .and_then(|s| s.clut)
            .and_then(|k| c.sprite_palette(k))
            .unwrap_or(0),
        // GRY palette `k` is remap table `k`; a car's remaps name tables.
        (Colour::Gry(_), SpriteColours::Car { car, remap }) if remap > 0 => style
            .cars
            .get(car)
            .and_then(|c| c.remap8.get(remap as usize - 1))
            .map_or(0, |&t| u16::from(t)),
        (Colour::Gry(_), SpriteColours::Ped { table }) => u16::from(table),
        (Colour::Gry(_), _) => 0,
    }
}

/// Sprite instance flag: render silhouette as a translucent ground shadow.
pub const FLAG_SHADOW: u16 = 1;
/// Sprite instance flag: skip directional lighting and shadows (emissive
/// effects like fire, explosions, projectiles, and mission arrows).
pub const FLAG_UNLIT: u16 = 2;
/// Sprite instance flag: glossy vehicle body with curved normal, micro-normal
/// clearcoat, and pseudo environment reflections.
pub const FLAG_CAR: u16 = 4;

/// Return a ground-shadow copy of `inst`, shifted by `offset` and placed at `z`.
pub fn shadow_of(mut inst: SpriteInstance, offset: [f32; 2], z: f32) -> SpriteInstance {
    inst.pos[0] += offset[0];
    inst.pos[1] += offset[1];
    inst.pos[2] = z;
    inst.palette_flags[1] = FLAG_SHADOW;
    inst
}

/// A faint rim beneath the body, even when directional shadows cancel.
pub fn contact_shadow(inst: SpriteInstance, z: f32) -> SpriteInstance {
    let mut contact = shadow_of(inst, [0.0; 2], z);
    contact.palette_flags[1] |= FLAG_CONTACT;
    contact
}

const FLAG_CONTACT: u16 = 8;

/// Mark `inst` as unlit (emissive / UI-like).
pub fn unlit(mut inst: SpriteInstance) -> SpriteInstance {
    inst.palette_flags[1] |= FLAG_UNLIT;
    inst
}

/// One sprite to draw. 28 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SpriteInstance {
    /// Centre `x, y, z` in map pixels, then the draw angle in radians,
    /// clockwise ([`draw_angle`]).
    pub pos: [f32; 4],
    pub rect: AtlasRect,
    /// Palette, then flags (e.g. [`FLAG_SHADOW`]).
    pub palette_flags: [u16; 2],
}

/// Sprites for one frame, sorted before upload.
#[derive(Debug, Default, Clone)]
pub struct SpriteBatch {
    items: Vec<(f32, u32, SpriteInstance)>,
}

impl SpriteBatch {
    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn push(&mut self, instance: SpriteInstance) {
        let order = self.items.len() as u32;
        self.items.push((instance.pos[2], order, instance));
    }

    /// Add every sprite of `other`, after this batch's own.
    pub fn extend(&mut self, other: &SpriteBatch) {
        for &(_, _, instance) in &other.items {
            self.push(instance);
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Lowest first, then in the order added.
    fn sorted(&mut self) -> Vec<SpriteInstance> {
        self.items
            .sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.items.iter().map(|&(_, _, i)| i).collect()
    }
}

/// Height in map pixels of a startup object's `z`, which counts down from
/// the top of the six-layer map (255 is ground level, 128 px up). Carnage3D
/// `CreateStartupObjects` inverts the layer the same way.
pub fn startup_height(z: i16) -> f32 {
    f32::from(6 * 64 - 1 - z)
}

/// Height in map pixels of a non-vehicle startup object of `kind` at `z`.
/// Tree canopies (`kind` `26..=28`) are raised 8 map pixels above their map
/// `z`, matching `GTA8.EXE` (`0xad5ef..0xad5fe`), so they float above cars
/// and pedestrians with perspective parallax.
pub fn startup_object_height(kind: u8, z: i16) -> f32 {
    let z = if matches!(kind, 26..=28) {
        z.saturating_sub(8)
    } else {
        z
    };
    startup_height(z)
}

/// A map startup object's heading: its rotation field counts 1024 steps a
/// turn, anticlockwise on screen from south (`0` south, `256` east, `512`
/// north, `768` west, matching `GTA8.EXE`), converted to radians clockwise
/// from north.
pub fn startup_heading(rotation: i16) -> f32 {
    script_heading(i32::from(rotation))
}

/// A mission declaration's turn as a clockwise-from-north heading in radians.
/// Script turns and map startup rotations share `GTA8.EXE`'s circle: `0`
/// south, `256` east, `512` north, `768` west (anticlockwise on screen;
/// `docs/M6B_PROBES.md`, TELEPHONE turn).
pub fn script_heading(turn: i32) -> f32 {
    (512 - turn).rem_euclid(1024) as f32 * std::f32::consts::TAU / 1024.0
}

/// The angle to draw a sprite at for a heading: the art faces south.
pub fn draw_angle(heading: f32) -> f32 {
    heading + std::f32::consts::PI
}

/// Render pixels per simulation pixel: the simulation's blocks are 32
/// pixels across (AmiGTA1's units), the renderer's 64.
pub const SIM_SCALE: f32 = 2.0;

/// A simulation position (16.16 world pixels, 32 to a block and to a
/// layer) in render pixels.
pub fn from_sim(pos16: [i32; 3]) -> [f32; 3] {
    pos16.map(|v| v as f32 / 65536.0 * SIM_SCALE)
}

/// A simulation angle (256 steps a turn, clockwise from north) in radians.
pub fn sim_angle(angle: i32) -> f32 {
    (angle & 255) as f32 * std::f32::consts::TAU / 256.0
}

/// A sprite drawn in its own colours at `pos`, turned `angle` radians
/// clockwise.
pub fn own_sprite(
    style: &Style,
    atlas: &SpriteAtlas,
    sprite: usize,
    pos: [f32; 3],
    angle: f32,
) -> Option<SpriteInstance> {
    Some(SpriteInstance {
        pos: [pos[0], pos[1], pos[2], angle],
        rect: *atlas.rects.get(sprite)?,
        palette_flags: [sprite_palette(style, sprite, SpriteColours::Own), 0],
    })
}

/// A person: frame `frame` of the style's ped sprites, dressed in GRY remap
/// table `table` (0 for the sprite's own colours), at `pos`, turned `angle`
/// radians clockwise.
pub fn ped_sprite(
    style: &Style,
    atlas: &SpriteAtlas,
    frame: u16,
    table: u8,
    pos: [f32; 3],
    angle: f32,
) -> Option<SpriteInstance> {
    let sprite = style.sprite_index(SpriteCategory::Ped, usize::from(frame))?;
    Some(SpriteInstance {
        pos: [pos[0], pos[1], pos[2], angle],
        rect: *atlas.rects.get(sprite)?,
        palette_flags: [
            sprite_palette(style, sprite, SpriteColours::Ped { table }),
            0,
        ],
    })
}

/// A vehicle: car table record `car` in colour remap `remap` (0 for its
/// own colours) at `pos`, turned `angle` radians clockwise.
pub fn car_sprite(
    style: &Style,
    atlas: &SpriteAtlas,
    car: usize,
    remap: u8,
    pos: [f32; 3],
    angle: f32,
) -> Option<SpriteInstance> {
    let mut out = Vec::new();
    push_car(&mut out, style, atlas, car, remap, pos, angle, 0);
    out.first().copied()
}

/// A vehicle with its deltas shown: bit `n` of `deltas` draws delta `n`
/// (dents, an open door) over it, in the car's own colours. Pushes nothing
/// if the model has no sprite.
#[allow(clippy::too_many_arguments)]
pub fn push_car(
    out: &mut Vec<SpriteInstance>,
    style: &Style,
    atlas: &SpriteAtlas,
    car: usize,
    remap: u8,
    pos: [f32; 3],
    angle: f32,
    deltas: u32,
) {
    let Some(sprite) = style.cars.get(car).and_then(|c| style.car_sprite(c)) else {
        return;
    };
    let Some(&rect) = atlas.rects.get(sprite) else {
        return;
    };
    let palette = sprite_palette(style, sprite, SpriteColours::Car { car, remap });
    let at = [pos[0], pos[1], pos[2], angle];
    out.push(SpriteInstance {
        pos: at,
        rect,
        palette_flags: [palette, FLAG_CAR],
    });
    // Same place and height, added after: drawn on top of the car.
    for (k, &rect) in atlas.deltas[sprite].iter().enumerate().take(32) {
        if deltas & (1 << k) != 0 {
            out.push(SpriteInstance {
                pos: at,
                rect,
                palette_flags: [palette, FLAG_CAR],
            });
        }
    }
}

/// Sun-projected diagonal offset in render pixels for elevated train shadows.
const CARRIAGE_SHADOW_OFFSET: [f32; 2] = [10.0, 12.0];

/// A train carriage from the style's train sprites: a body between two
/// bogie pieces, all at the body's height and turned `angle` radians. The
/// engine's leading piece is train sprite 4 and the last carriage's
/// trailing piece 3, the other pieces 2; the engine's body is 1, the rest 0
/// (AmiGTA1 `gta_trains_draw`).
#[allow(clippy::too_many_arguments)]
pub fn push_carriage(
    out: &mut Vec<SpriteInstance>,
    style: &Style,
    atlas: &SpriteAtlas,
    body: [f32; 2],
    front: [f32; 2],
    back: [f32; 2],
    z: f32,
    angle: f32,
    first: bool,
    last: bool,
) {
    push_carriage_with_flags(
        out, style, atlas, body, front, back, z, angle, first, last, 0,
    );
}

/// Projected ground shadow for an elevated train carriage at `street_z`,
/// offset diagonally so it stays visible along the street below the girders.
#[allow(clippy::too_many_arguments)]
pub fn push_carriage_shadow(
    out: &mut Vec<SpriteInstance>,
    style: &Style,
    atlas: &SpriteAtlas,
    body: [f32; 2],
    front: [f32; 2],
    back: [f32; 2],
    street_z: f32,
    angle: f32,
    first: bool,
    last: bool,
) {
    let shift = |p: [f32; 2]| {
        [
            p[0] + CARRIAGE_SHADOW_OFFSET[0],
            p[1] + CARRIAGE_SHADOW_OFFSET[1],
        ]
    };
    push_carriage_with_flags(
        out,
        style,
        atlas,
        shift(body),
        shift(front),
        shift(back),
        street_z,
        angle,
        first,
        last,
        FLAG_SHADOW,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_carriage_with_flags(
    out: &mut Vec<SpriteInstance>,
    style: &Style,
    atlas: &SpriteAtlas,
    body: [f32; 2],
    front: [f32; 2],
    back: [f32; 2],
    z: f32,
    angle: f32,
    first: bool,
    last: bool,
    flags: u16,
) {
    let pieces = [
        (front, if first { 4 } else { 2 }),
        (back, if last { 3 } else { 2 }),
        (body, if first { 1 } else { 0 }),
    ];
    for (at, n) in pieces {
        if let Some(sprite) = style.sprite_index(SpriteCategory::Train, n)
            && let Some(mut inst) = own_sprite(style, atlas, sprite, [at[0], at[1], z], angle)
        {
            inst.palette_flags[1] = flags;
            out.push(inst);
        }
    }
}

/// Map object `object`'s sprite, frame `frame` of it (fires and other
/// animated objects keep their frames in a run of sprites).
pub fn object_sprite(
    style: &Style,
    atlas: &SpriteAtlas,
    object: usize,
    frame: usize,
    pos: [f32; 3],
    angle: f32,
) -> Option<SpriteInstance> {
    let sprite = style.object_sprite(style.objects.get(object)?)? + frame;
    own_sprite(style, atlas, sprite, pos, angle)
}

/// An `OBJECT` declaration placed by a mission script (`object` index in
/// the style's object table, `at` in original pixels `[x, y, z]` where `z`
/// counts down from the top of the 6-layer map, and `turn` in 1024 steps
/// per turn).
pub fn mission_object_sprite(
    style: &Style,
    atlas: &SpriteAtlas,
    object: i32,
    at: [i32; 3],
    turn: i32,
) -> Option<SpriteInstance> {
    const STATUS_INVISIBLE: u8 = 3;
    let kind = usize::try_from(object).ok()?;
    let info = style.objects.get(kind)?;
    if info.status == STATUS_INVISIBLE {
        return None;
    }
    let z = if let Ok(k) = u8::try_from(kind) {
        let map_z = at[2]
            .saturating_sub(1)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        startup_object_height(k, map_z)
    } else {
        (6 * 64 - at[2]) as f32
    };
    object_sprite(
        style,
        atlas,
        kind,
        0,
        [at[0] as f32, at[1] as f32, z],
        draw_angle(script_heading(turn)),
    )
}

/// GTA8.EXE's mission arrow at `pos`, turned to `angle` (its own 1024 steps
/// a turn, counter-clockwise from north, `ppc_fixed::dos_trig`): the
/// style's first Arrow sprite, or its 25th with the hi-res HUD art and
/// `*2.FON` fonts (font set 2), as 0xfda00 adds 24. Its art points north,
/// and the original turns sprite art counter-clockwise.
pub fn arrow_sprite(
    style: &Style,
    atlas: &SpriteAtlas,
    pos: [f32; 3],
    angle: i32,
) -> Option<SpriteInstance> {
    arrow_sprite_in(style, atlas, pos, angle, 0)
}

/// [`arrow_sprite`] dressed in ped remap table `table` (0 for its own
/// colours): the mission's red arrow is player 2's (`RED_ARROW_TABLE`).
pub fn arrow_sprite_in(
    style: &Style,
    atlas: &SpriteAtlas,
    pos: [f32; 3],
    angle: i32,
    table: u8,
) -> Option<SpriteInstance> {
    let hires = style.sprite_count(SpriteCategory::Arrow) >= 49;
    let sprite = style.sprite_index(SpriteCategory::Arrow, if hires { 24 } else { 0 })?;
    let turn = -(angle as f32) * std::f32::consts::TAU / 1024.0;
    if table == 0 {
        return own_sprite(style, atlas, sprite, pos, turn);
    }
    Some(SpriteInstance {
        pos: [pos[0], pos[1], pos[2], turn],
        rect: *atlas.rects.get(sprite)?,
        palette_flags: [
            sprite_palette(style, sprite, SpriteColours::Ped { table }),
            0,
        ],
    })
}

/// One chevron of the garage guide at `pos`, turned `angle` (the original's
/// 1024 a turn, counter-clockwise from north); its art points north.
pub fn guide_sprite(atlas: &SpriteAtlas, pos: [f32; 3], angle: i32) -> SpriteInstance {
    let turn = -(angle as f32) * std::f32::consts::TAU / 1024.0;
    SpriteInstance {
        pos: [pos[0], pos[1], pos[2], turn],
        rect: atlas.guide,
        palette_flags: [atlas.guide_palette, 0],
    }
}

/// Burnt-out wreck sprite index for a vehicle class (`vtype`), from the
/// style's `WBus` or `WreckedCar` category (AmiGTA1 `wreck_sprite_for`).
pub fn wreck_sprite(style: &Style, vtype: u8) -> Option<usize> {
    let cat = [SpriteCategory::WBus, SpriteCategory::WreckedCar]
        .into_iter()
        .find(|&c| style.sprite_count(c) >= 7)?;
    let off = match vtype {
        3 => 2,
        0 | 1 | 2 | 8 | 9 => 3,
        14 => 4,
        13 => 6,
        _ => 0,
    };
    style.sprite_index(cat, off)
}

/// The map's startup objects that `keep` accepts, as sprites: street
/// furniture, and the vehicles the simulation does not own (trains and
/// trams, until it does). Returns how many were skipped for want of a
/// sprite.
///
/// Invisible collision objects (`status == 3`, such as tree trunks `68` and
/// invisible barriers `65/66/71/72/73`) are intentionally omitted without
/// counting as missing sprites, matching `GTA8.EXE` (`0xad666`, `0x68149`).
/// Tree canopies (`kind` `26..=28`) are raised 8 map pixels above their map
/// `z`, matching `GTA8.EXE` (`0xad5ef..0xad5fe`), so they float above cars
/// and pedestrians with perspective parallax.
pub fn push_startup_objects(
    map: &ppc_formats::cmp::Cmp,
    style: &Style,
    atlas: &SpriteAtlas,
    batch: &mut SpriteBatch,
    keep: impl Fn(&ppc_formats::cmp::StartupObject) -> bool,
) -> usize {
    const STATUS_INVISIBLE: u8 = 3;
    let mut skipped = 0;
    for o in map.objects.iter().filter(|o| keep(o)) {
        // A remap byte of 128 and up marks a car whose model is `kind`.
        let (found, height) = if o.remap >= 128 {
            let found = style
                .cars
                .iter()
                .position(|c| c.model == o.kind)
                .and_then(|car| {
                    let sprite = style.car_sprite(&style.cars[car])?;
                    let colours = SpriteColours::Car {
                        car,
                        remap: o.remap - 128,
                    };
                    Some((sprite, colours))
                });
            (found, startup_height(o.z))
        } else {
            if style
                .objects
                .get(o.kind as usize)
                .is_some_and(|info| info.status == STATUS_INVISIBLE)
            {
                continue;
            }
            let found = style
                .objects
                .get(o.kind as usize)
                .and_then(|info| style.object_sprite(info))
                .map(|s| (s, SpriteColours::Own));
            (found, startup_object_height(o.kind, o.z))
        };
        let Some((sprite, colours)) = found else {
            skipped += 1;
            continue;
        };
        batch.push(SpriteInstance {
            pos: [
                f32::from(o.x),
                f32::from(o.y),
                height,
                draw_angle(startup_heading(o.rotation)),
            ],
            rect: atlas.rects[sprite],
            palette_flags: [sprite_palette(style, sprite, colours), 0],
        });
    }
    skipped
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpriteRunKind {
    Normal,
    Car,
    Shadow,
}

/// The sprite pipeline and atlas.
pub struct SpriteRenderer {
    pipeline: wgpu::RenderPipeline,
    /// Same shader/layout as `pipeline`, but writes stencil = 1 for opaque car
    /// pixels so car headlight beams are cleanly masked behind the car body.
    car_stencil_pipeline: wgpu::RenderPipeline,
    ssr_pipeline: wgpu::RenderPipeline,
    ssr_car_stencil_pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    instances: wgpu::Buffer,
    capacity: usize,
    count: u32,
    /// Contiguous `(kind, instance_range)` draw runs preserving sorted order.
    runs: Vec<(SpriteRunKind, std::ops::Range<u32>)>,
}

impl SpriteRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        atlas: &SpriteAtlas,
        palettes: &wgpu::TextureView,
        atmosphere_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let size = wgpu::Extent3d {
            width: ATLAS_WIDTH as u32,
            height: atlas.height as u32,
            depth_or_array_layers: 1,
        };
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sprite atlas"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &atlas_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_WIDTH as u32),
                rows_per_image: None,
            },
            size,
        );
        let atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tex_entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sprites"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(1, wgpu::TextureSampleType::Uint),
                tex_entry(2, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sprites"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(palettes),
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprites.wgsl"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("shaders/sprites.wgsl"),
                    "\n",
                    include_str!("shaders/shadow_filter.wgsl")
                )
                .into(),
            ),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprites"),
            bind_group_layouts: &[Some(&layout), Some(atmosphere_layout)],
            immediate_size: 0,
        });
        let attributes = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: 16,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x2,
                offset: 24,
                shader_location: 2,
            },
        ];
        let make_pipeline = |label, entry, stencil, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<SpriteInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil,
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let color_target = Some(wgpu::ColorTargetState {
            format: target_format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let gbuf_write_target = Some(wgpu::ColorTargetState {
            format: SSR_GBUF_FORMAT,
            // Match the color target to avoid requiring independent blending.
            // SSR G-buffer output has alpha 1, so alpha blending writes it unchanged.
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let pipeline = make_pipeline(
            "sprites",
            "fs_main",
            wgpu::StencilState::default(),
            std::slice::from_ref(&color_target),
        );
        let car_face = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Replace,
        };
        let car_stencil = wgpu::StencilState {
            front: car_face,
            back: car_face,
            read_mask: 0xff,
            write_mask: 0xff,
        };
        let car_stencil_pipeline = make_pipeline(
            "sprites (car stencil)",
            "fs_main",
            car_stencil.clone(),
            std::slice::from_ref(&color_target),
        );
        let ssr_targets = [color_target.clone(), gbuf_write_target];
        let ssr_pipeline = make_pipeline(
            "sprites (ssr)",
            "fs_main_ssr",
            wgpu::StencilState::default(),
            &ssr_targets,
        );
        let ssr_car_stencil_pipeline = make_pipeline(
            "sprites (ssr car stencil)",
            "fs_main_ssr",
            car_stencil,
            &ssr_targets,
        );
        let capacity = 1024;
        SpriteRenderer {
            pipeline,
            car_stencil_pipeline,
            ssr_pipeline,
            ssr_car_stencil_pipeline,
            bind_group,
            globals,
            instances: Self::instance_buffer(device, capacity),
            capacity,
            count: 0,
            runs: Vec::new(),
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite instances"),
            size: (capacity * std::mem::size_of::<SpriteInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Upload this frame's camera and sprites.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera: &Camera,
        aspect: f32,
        batch: &mut SpriteBatch,
    ) {
        let g = Globals {
            view_proj: camera.view_proj(aspect).to_cols_array_2d(),
            camera: camera.eye.extend(1.0).to_array(),
        };
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        let sorted = batch.sorted();
        if sorted.len() > self.capacity {
            self.capacity = sorted.len().next_power_of_two();
            self.instances = Self::instance_buffer(device, self.capacity);
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&sorted));
        self.count = sorted.len() as u32;
        self.runs.clear();
        let mut i = 0u32;
        let len = self.count;
        let run_kind = |flags: u16| {
            if (flags & FLAG_SHADOW) != 0 {
                SpriteRunKind::Shadow
            } else if (flags & FLAG_CAR) != 0 {
                SpriteRunKind::Car
            } else {
                SpriteRunKind::Normal
            }
        };
        while i < len {
            let kind = run_kind(sorted[i as usize].palette_flags[1]);
            let start = i;
            i += 1;
            while i < len && run_kind(sorted[i as usize].palette_flags[1]) == kind {
                i += 1;
            }
            self.runs.push((kind, start..i));
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, atmosphere: &wgpu::BindGroup) {
        if self.count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, atmosphere, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.set_stencil_reference(1);
        for &(kind, ref range) in &self.runs {
            pass.set_pipeline(match kind {
                SpriteRunKind::Car => &self.car_stencil_pipeline,
                SpriteRunKind::Normal | SpriteRunKind::Shadow => &self.pipeline,
            });
            pass.draw(0..6, range.clone());
        }
    }

    pub fn draw_ssr(&self, pass: &mut wgpu::RenderPass<'_>, atmosphere: &wgpu::BindGroup) {
        if self.count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_bind_group(1, atmosphere, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.set_stencil_reference(1);
        for &(kind, ref range) in &self.runs {
            pass.set_pipeline(match kind {
                SpriteRunKind::Car => &self.ssr_car_stencil_pipeline,
                SpriteRunKind::Normal | SpriteRunKind::Shadow => &self.ssr_pipeline,
            });
            pass.draw(0..6, range.clone());
        }
    }

    pub fn count(&self) -> u32 {
        self.count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(z: f32, tag: u16) -> SpriteInstance {
        SpriteInstance {
            pos: [0.0, 0.0, z, 0.0],
            rect: [tag, 0, 1, 1],
            palette_flags: [0, 0],
        }
    }

    #[test]
    fn a_script_turn_runs_anticlockwise_from_south() {
        // GTA8.EXE's phones and startup objects: 0 south, 256 east, 512 north, 768 west.
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        for (turn, expected) in [
            (0, PI),
            (128, 3.0 * FRAC_PI_4),
            (256, FRAC_PI_2),
            (512, 0.0),
            (768, 3.0 * FRAC_PI_2),
        ] {
            let h = script_heading(turn);
            assert!(
                (h - expected).abs() < 1e-6,
                "script_heading({turn}) = {h}, expected {expected}"
            );
            assert_eq!(h, startup_heading(turn as i16), "turn {turn}");
        }
    }

    #[test]
    fn startup_objects_stand_on_the_ground_and_face_their_heading() {
        use std::f32::consts::{FRAC_PI_2, PI, TAU};
        // z counts down from the map's top: 255 is the ground at 128 px.
        assert_eq!(startup_height(255), 128.0);
        assert_eq!(startup_height(191), 192.0);
        // Rotation 0 is south; the art faces south, so draw_angle is a full turn.
        let south = startup_heading(0);
        assert!((south - PI).abs() < 1e-6);
        assert!((draw_angle(south) - TAU).abs() < 1e-6);
        // Rotation 256 is east; the art faces south, so it turns 270°.
        let east = startup_heading(256);
        assert!((east - FRAC_PI_2).abs() < 1e-6);
        assert!((draw_angle(east) - 3.0 * FRAC_PI_2).abs() < 1e-6);
        // Rotation 512 is north; the art faces south, so it turns 180°.
        let north = startup_heading(512);
        assert!(north.abs() < 1e-6);
        assert!((draw_angle(north) - PI).abs() < 1e-6);
    }

    #[test]
    fn batches_sort_by_height_then_order() {
        let mut b = SpriteBatch::default();
        b.push(inst(128.0, 1));
        b.push(inst(64.0, 2));
        b.push(inst(128.0, 3));
        let order: Vec<u16> = b.sorted().iter().map(|i| i.rect[0]).collect();
        assert_eq!(order, [2, 1, 3]);
    }

    #[test]
    fn tree_startup_objects_float_above_ground() {
        assert_eq!(startup_object_height(26, 255), 136.0);
        assert_eq!(startup_object_height(27, 255), 136.0);
        assert_eq!(startup_object_height(28, 255), 136.0);
        assert_eq!(startup_object_height(1, 255), 128.0);
    }

    #[test]
    fn carriage_shadow_sets_flag_and_sorts_before_elevated_carriage() {
        let mut builder = ppc_formats::style::StyleBuilder::new();
        let clut = builder.add_clut([[255, 255, 255, 255]; 256]);
        let sprite_clut = builder.add_sprite_clut(clut);
        for _ in 0..5 {
            builder
                .add_sprite(SpriteCategory::Train, 4, 4, sprite_clut, vec![1; 16])
                .unwrap();
        }
        let style = builder.build_style().unwrap();
        let atlas = SpriteAtlas::new(&style);

        let mut instances = Vec::new();
        push_carriage(
            &mut instances,
            &style,
            &atlas,
            [100.0, 200.0],
            [100.0, 180.0],
            [100.0, 220.0],
            256.0,
            0.0,
            true,
            false,
        );
        push_carriage_shadow(
            &mut instances,
            &style,
            &atlas,
            [100.0, 200.0],
            [100.0, 180.0],
            [100.0, 220.0],
            192.0,
            0.0,
            true,
            false,
        );

        assert_eq!(instances.len(), 6);
        assert!(instances[..3].iter().all(|i| i.palette_flags[1] == 0));
        assert!(
            instances[3..]
                .iter()
                .all(|i| i.palette_flags[1] == FLAG_SHADOW)
        );
        assert_eq!(instances[3].pos[0], 100.0 + CARRIAGE_SHADOW_OFFSET[0]);
        assert_eq!(instances[3].pos[1], 180.0 + CARRIAGE_SHADOW_OFFSET[1]);

        let mut batch = SpriteBatch::default();
        for inst in instances {
            batch.push(inst);
        }
        let sorted = batch.sorted();
        assert!(
            sorted[..3]
                .iter()
                .all(|i| i.palette_flags[1] == FLAG_SHADOW && i.pos[2] == 192.0)
        );
        assert!(
            sorted[3..]
                .iter()
                .all(|i| i.palette_flags[1] == 0 && i.pos[2] == 256.0)
        );
    }

    #[test]
    fn mission_object_sprite_inverts_z_rotates_and_skips_invisible() {
        use ppc_formats::style::ObjectInfo;

        let mut builder = ppc_formats::style::StyleBuilder::new();
        let clut = builder.add_clut([[255, 255, 255, 255]; 256]);
        let sprite_clut = builder.add_sprite_clut(clut);
        builder
            .add_sprite(SpriteCategory::Object, 4, 4, sprite_clut, vec![1; 16])
            .unwrap();
        let make_info = |status| ObjectInfo {
            width: 4,
            height: 4,
            depth: 4,
            sprite: 0,
            weight: 1,
            aux: 0,
            status,
            into: Vec::new(),
        };
        for i in 0..=47 {
            builder.add_object(make_info(if i == 1 { 3 } else { 1 }));
        }
        let style = builder.build_style().unwrap();
        let atlas = SpriteAtlas::new(&style);

        let ground = mission_object_sprite(&style, &atlas, 47, [4576, 12448, 256], 0).unwrap();
        assert_eq!(ground.pos[0], 4576.0);
        assert_eq!(ground.pos[1], 12448.0);
        assert_eq!(ground.pos[2], 128.0);
        assert!(
            (ground.pos[3] - draw_angle(std::f32::consts::PI)).abs() < 1e-6,
            "turn 0 faces south"
        );
        assert_eq!(
            mission_object_sprite(&style, &atlas, 47, [100, 200, 192], 0)
                .unwrap()
                .pos[2],
            192.0
        );
        assert_eq!(
            mission_object_sprite(&style, &atlas, 47, [100, 200, 128], 0)
                .unwrap()
                .pos[2],
            256.0
        );
        assert_eq!(
            mission_object_sprite(&style, &atlas, 47, [100, 200, 320], 0)
                .unwrap()
                .pos[2],
            64.0
        );
        assert_eq!(
            mission_object_sprite(&style, &atlas, 26, [100, 200, 256], 0)
                .unwrap()
                .pos[2],
            136.0
        );
        assert!(mission_object_sprite(&style, &atlas, 1, [100, 200, 256], 0).is_none());
        assert!(mission_object_sprite(&style, &atlas, -1, [100, 200, 256], 0).is_none());
        assert!(mission_object_sprite(&style, &atlas, 99, [100, 200, 256], 0).is_none());
    }
}
