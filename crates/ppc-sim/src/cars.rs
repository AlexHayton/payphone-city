//! Cars in the world: the ones parked by the map, and the player getting
//! into one, driving it and getting out.
//!
//! Ported from AmiGTA1's main loop (`gta_main.c`, MIT): the door point and
//! door-side rules, the walk to the door and the ten-step get-in, the
//! nine-step get-out with the car still rolling, the ramp climb judged at
//! the nose, the jump off a ramp with nothing beyond it, bodywork damage
//! from walls, and the vault over a car's roof. Parked cars come from the map's startup objects, as in
//! the original (Carnage3D `CreateStartupObjects`).

use crate::hash::{SimHash, StateHasher};
use crate::map::{LAYERS, SimMap, ground};
use crate::vehicle::{CLASS_BIKE, EXIT_MAX_SPEED, Pedals, Veh, veh_layer};
use ppc_fixed::trig::{cos, sin};
use ppc_formats::cmp::StartupObject;
use ppc_formats::style::CarInfo;

/// How far the player reaches for a car: 48 world px from its centre.
pub const REACH: i32 = 48;
/// How close the walker may come to a car's body, in px.
pub const PED_CAR_MARGIN: i32 = 3;
/// Get-in steps and ticks per step: ped frames 26 26 27 27 25 29..33.
pub const ENTER_SEQ: [u16; 10] = [26, 26, 27, 27, 25, 29, 30, 31, 32, 33];
pub const ENTER_TICKS: i32 = 4;
/// Get-out: ped frames 16..23, four ticks each.
pub const EXIT_FIRST: u16 = 16;
pub const EXIT_FRAMES: i32 = 8;
pub const EXIT_TICKS: i32 = 4;
/// A bike: mount 81..83, ride 84, dismount 86..88.
pub const BIKE_ENTER_FIRST: u16 = 81;
pub const BIKE_SIT: u16 = 84;
/// A driver seen in a convertible.
pub const SIT_IN_CAR: u16 = 97;
pub const BIKE_EXIT_FIRST: u16 = 86;
pub const BIKE_FRAMES: i32 = 3;
/// Along and across offsets from the hinge through the eight exit steps.
const EXIT_ALONG: [i64; 8] = [0, 0, -1, -1, -1, -2, -2, -2];
const EXIT_LAT: [i64; 8] = [1, 2, 2, 2, 3, 3, 3, 3];
/// The jump: lift and gravity a tick, and the height cap (five blocks).
const LIFT: i64 = 1 << 16;
const GRAVITY: i64 = 1 << 16;
const Z_MAX: i64 = 160 << 16;
/// The vault: a state lasts four ticks (the get-in's clock), he may spend
/// at most 30 states on a roof (enough for a bus lengthways) before he is
/// put down, and a vehicle must stand lower than 20 (the car table's
/// `vert`: 10 for a saloon, 24 for a bus) to be vaulted rather than slid
/// under.
pub const VAULT_TICKS: i32 = 4;
pub const VAULT_HOLD_MAX: i32 = 30;
pub const VAULT_MAX_VERT: i16 = 20;
/// Maximum ticks spent sliding under a tall vehicle.
pub const SLIDE_MAX_TICKS: i32 = 80;
/// Damage at which a car is a write-off.
pub const WRECKED: i32 = 100;
/// How long the player's own car burns once it is a write-off, in ticks:
/// time to get out (AmiGTA1's; not measured in `GTA8.EXE`).
pub const FUSE: i32 = 120;
/// A car in the street that is written off blows up on the next game frame
/// (23.333 Hz), unless a blast wrote it off: then [`BLAST_FUSE`] frames after
/// that blast. Measured in M6b under DOSBox-X: a car the pistol or a tank
/// shell writes off goes up one frame later, and each car the blasts catch
/// along a chain ten frames after the one before (`tank_chain_view`,
/// `docs/M6B_PROBES.md`). AmiGTA1 burns every one 120 ticks.
pub const HIT_FUSE: i32 = 1;
pub const BLAST_FUSE: i32 = 10;
/// The style's damage deltas on a car sprite: front right, back left,
/// middle left, front left, back right, middle right, and the windscreen.
pub const DELTA_FR: u32 = 0;
pub const DELTA_BL: u32 = 1;
pub const DELTA_ML: u32 = 2;
pub const DELTA_FL: u32 = 3;
pub const DELTA_BR: u32 = 4;
pub const DELTA_MR: u32 = 5;
pub const DELTA_WINDSCREEN: u32 = 10;
/// Every damage delta: what a write-off shows.
pub const DAMAGE_MASK: u32 = 0x3f | (1 << DELTA_WINDSCREEN);
/// The door's four opening deltas start here.
pub const DELTA_DOOR: u32 = 6;
/// The door's frame through the eight exit steps (0 shut, 1..4 opening).
const EXIT_DOOR: [u32; 8] = [1, 2, 3, 4, 4, 4, 3, 2];
/// How long the door takes to open and close on the way in, in ticks.
pub const DOOR_TICKS: i32 = 40;
/// The get-in tick at which the door is fully open: a driver is pulled
/// out then.
pub const DOOR_OPEN: i32 = 20;

/// The door delta `tick` ticks into the get-in, if it is open: four frames
/// opening (`d1..d3` 4 ticks each, `d4` 12 ticks) and three closing (4 ticks
/// each), matching `GTA8.EXE`. Still closing briefly after sitting down.
pub fn door_delta(tick: i32) -> Option<u32> {
    let f = match tick {
        2..6 => 1,
        6..10 => 2,
        10..14 => 3,
        14..26 => 4,
        26..30 => 3,
        30..34 => 2,
        34..38 => 1,
        _ => return None,
    };
    Some(DELTA_DOOR + f - 1)
}

/// The door delta at exit `step` and within-step `tick`, if open.
pub fn exit_door_delta(step: i32, tick: i32) -> Option<u32> {
    let f = if step == 7 && tick >= EXIT_TICKS / 2 {
        1
    } else {
        EXIT_DOOR[step.clamp(0, 7) as usize]
    };
    match f {
        0 => None,
        f => Some(DELTA_DOOR + f - 1),
    }
}

/// Vehicle classes on rails: trains and trams have their own code.
const TRAIN: u8 = 8;
const TRAM: u8 = 9;

/// A vehicle standing in the street.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Parked {
    /// Index into the style's car table.
    pub model: usize,
    /// Centre, 16.16 world px.
    pub x: i32,
    pub y: i32,
    /// Heading, 0..256.
    pub face: i32,
    pub layer: i32,
    /// Colour remap, 0 for none.
    pub remap: u8,
    pub damage: i32,
    /// Dented panels, kept when the player gets in and out.
    pub dmg_bits: u32,
    /// Burnt out: nobody gets in.
    pub wrecked: bool,
}

impl SimHash for Parked {
    fn sim_hash(&self, h: &mut StateHasher) {
        h.u32(self.model as u32);
        h.i32(self.x);
        h.i32(self.y);
        h.i32(self.face);
        h.i32(self.layer);
        h.u8(self.remap);
        h.i32(self.damage);
        h.u32(self.dmg_bits);
        h.bool(self.wrecked);
    }
}

/// The car table record of a map object that is a vehicle the simulation
/// owns: anything with a remap byte of 128 or more, except trains and
/// trams.
pub fn sim_vehicle(o: &StartupObject, cars: &[CarInfo]) -> Option<usize> {
    if o.remap < 128 {
        return None;
    }
    let model = cars.iter().position(|c| c.model == o.kind)?;
    (!matches!(cars[model].vtype, TRAIN | TRAM)).then_some(model)
}

/// Convert a 1024-step map or script turn (`0` south, `256` east, `512` north,
/// `768` west, anticlockwise on screen) to a 256-step simulation heading
/// (`0` north, `64` east, `128` south, `192` west, clockwise).
pub fn angle_from_1024(turn: i32) -> i32 {
    (512i32.wrapping_sub(turn) >> 2) & 255
}

/// The map's parked vehicles. A startup object's position is in the
/// original's pixels (64 a block), its height counts down from the top of
/// the map and its rotation is 1024 steps anticlockwise on screen from
/// south (`0` south, `256` east, `512` north, `768` west).
pub fn parked_from_map(map: &SimMap, cars: &[CarInfo]) -> Vec<Parked> {
    map.cmp()
        .objects
        .iter()
        .filter_map(|o| {
            let model = sim_vehicle(o, cars)?;
            let height = 6 * 64 - 1 - i32::from(o.z);
            Some(Parked {
                model,
                x: i32::from(o.x) << 15,
                y: i32::from(o.y) << 15,
                face: angle_from_1024(i32::from(o.rotation)),
                layer: (height >> 6).clamp(0, 5),
                remap: o.remap - 128,
                damage: 0,
                dmg_bits: 0,
                wrecked: false,
            })
        })
        .collect()
}

/// Can a person get into this vehicle? It needs a door, or to be a bike.
pub fn enterable(ci: &CarInfo) -> bool {
    !ci.doors.is_empty() || ci.vtype == CLASS_BIKE
}

/// Which panel a hit at `(hx, hy)` lands on, for a car centred at
/// `(cx, cy)` facing `face`: thirds of the length (front, middle, back) and
/// the side, as a delta number (AmiGTA1 `gta_car_panel_delta`).
pub fn panel_delta(ci: &CarInfo, cx: i64, cy: i64, face: i32, hx: i64, hy: i64) -> u32 {
    const PANEL: [u32; 6] = [DELTA_FL, DELTA_ML, DELTA_BL, DELTA_FR, DELTA_MR, DELTA_BR];
    let (fx, fy) = (i64::from(sin(face)), -i64::from(cos(face)));
    let (rx, ry) = (i64::from(cos(face)), i64::from(sin(face)));
    let (dx, dy) = ((hx - cx) >> 16, (hy - cy) >> 16);
    let along = (dx * fx + dy * fy) >> 14;
    let across = (dx * rx + dy * ry) >> 14;
    let half = (i64::from(ci.length >> 1) / 2).max(3);
    let third = if along > half / 3 {
        0
    } else if along < -half / 3 {
        2
    } else {
        1
    };
    let side = usize::from(across >= 0);
    PANEL[side * 3 + third]
}

/// Which flank the door is on, -1 for the body's left and +1 for its right:
/// the sign of the first door record's `rpx` (lateral, `+` the driver's
/// left). Every base-game record is positive, so its cars are left-hand
/// drive; every record in London's G24 styles is negative, and their door
/// deltas and get-in/get-out frames are mirrored to match (right-hand
/// drive). `gta8_uk.exe`, whose GRY carries the base car table, gets in on
/// the left, so the side comes from the table, not the build. A model with
/// no door record gets +1.
pub fn door_side(ci: &CarInfo) -> i64 {
    match ci.doors.first() {
        Some(d) if d.rpx < 0 => 1,
        Some(_) => -1,
        None => 1,
    }
}

/// A body's half length and half width in world px.
pub fn half_size(ci: &CarInfo) -> (i32, i32) {
    (i32::from(ci.length >> 1) / 2, i32::from(ci.width >> 1) / 2)
}

/// Can the player go over this vehicle's roof? Anything lower than
/// [`VAULT_MAX_VERT`]; a taller one is slid under.
pub fn vaultable(ci: &CarInfo) -> bool {
    ci.vert < VAULT_MAX_VERT
}

/// Getting in from the far side. When the player stands on the flank away
/// from the door, clear of the body and no more than 59 degrees off
/// square-on (tan 59° is 5/3), and his straight line to the door crosses
/// the body, he runs at that crossing and goes over the roof. Returns the
/// point 2 px short of the near flank where his line meets it, and the
/// heading straight across the car. AmiGTA1 reads the original's vault
/// trigger off the geometry this way, once, at RETURN.
pub fn far_side(
    ci: &CarInfo,
    car: (i64, i64, i32),
    player: (i64, i64),
    door: (i64, i64),
) -> Option<((i64, i64), i32)> {
    let (cx, cy, face) = car;
    let (fx, fy) = (i64::from(sin(face)), -i64::from(cos(face)));
    let (rx, ry) = (i64::from(cos(face)), i64::from(sin(face)));
    // Along and across the body, in whole px from its centre.
    let local = |x: i64, y: i64| {
        let (dx, dy) = ((x - cx) >> 16, (y - cy) >> 16);
        ((dx * fx + dy * fy) >> 14, (dx * rx + dy * ry) >> 14)
    };
    let (along_p, across_p) = local(player.0, player.1);
    let (along_d, across_d) = local(door.0, door.1);
    let (hl, hw) = half_size(ci);
    let (hl, hw) = (i64::from(hl), i64::from(hw));
    let opposite = (across_p < 0) != (across_d < 0);
    if !opposite || across_p.abs() <= hw || along_p.abs() * 3 > across_p.abs() * 5 {
        return None;
    }
    let edge = if across_p < 0 { -hw } else { hw };
    // Integer division truncates toward zero, as C's does.
    let along_hit = along_p + ((along_d - along_p) * (across_p - edge)) / (across_p - across_d);
    if along_hit.abs() > hl {
        return None;
    }
    let out = if across_p < 0 { edge - 2 } else { edge + 2 };
    let point = (
        cx + (fx * along_hit + rx * out) * 4,
        cy + (fy * along_hit + ry * out) * 4,
    );
    let head = (if across_d < 0 { face - 64 } else { face + 64 }) & 255;
    Some((point, head))
}

/// Getting into a tall (non-vaultable) vehicle from the far flank: return
/// two-waypoint routes round the nose and round the tail, each paired with
/// its longitudinal travel cost in world px, or `None` when the player is
/// already on the door side or past the car's ends.
#[allow(clippy::type_complexity)]
pub fn far_side_around(
    ci: &CarInfo,
    car: (i64, i64, i32),
    player: (i64, i64),
    door: (i64, i64),
) -> Option<([(i64, i64); 2], i64, [(i64, i64); 2], i64)> {
    let (cx, cy, face) = car;
    let (fx, fy) = (i64::from(sin(face)), -i64::from(cos(face)));
    let (rx, ry) = (i64::from(cos(face)), i64::from(sin(face)));
    let local = |x: i64, y: i64| {
        let (dx, dy) = ((x - cx) >> 16, (y - cy) >> 16);
        ((dx * fx + dy * fy) >> 14, (dx * rx + dy * ry) >> 14)
    };
    let (along_p, across_p) = local(player.0, player.1);
    let (along_d, across_d) = local(door.0, door.1);
    let (hl, hw) = half_size(ci);
    let (hl, hw) = (i64::from(hl), i64::from(hw));
    let opposite = (across_p < 0) != (across_d < 0);
    if !opposite || along_p.abs() > hl + 4 {
        return None;
    }
    let end_along = hl + i64::from(PED_CAR_MARGIN) + 3;
    let near_across = if across_p < 0 { -(hw + 4) } else { hw + 4 };
    let door_across = door_side(ci) * (hw + 4);
    let to_world = |al: i64, ac: i64| (cx + (fx * al + rx * ac) * 4, cy + (fy * al + ry * ac) * 4);
    let nose = [
        to_world(end_along, near_across),
        to_world(end_along, door_across),
    ];
    let nose_cost = (end_along - along_p).abs() + (end_along - along_d).abs();
    let tail = [
        to_world(-end_along, near_across),
        to_world(-end_along, door_across),
    ];
    let tail_cost = (-end_along - along_p).abs() + (-end_along - along_d).abs();
    Some((nose, nose_cost, tail, tail_cost))
}

/// Where the player stands to get in: level with the hinge along the body
/// (the door record's `rpy`, halved, which is longitudinal on disk) and
/// outside the doorway on the door flank (`|rpx| / 2`, or width/2 + offset
/// when `rpx` is zero or on a bike).
pub fn door_point(ci: &CarInfo, cx: i64, cy: i64, face: i32) -> (i64, i64) {
    flank_point(ci, cx, cy, face, door_side(ci))
}

/// Mirror the driver's door position when firing through the opposite window.
pub(crate) fn flank_point(ci: &CarInfo, cx: i64, cy: i64, face: i32, side: i64) -> (i64, i64) {
    let (fx, fy) = (i64::from(sin(face)), -i64::from(cos(face)));
    let (rx, ry) = (i64::from(cos(face)), i64::from(sin(face)));
    let along = ci.doors.first().map_or(0, |d| i64::from(d.rpy) / 2);
    let out = match ci
        .doors
        .first()
        .filter(|d| d.rpx != 0 && ci.vtype != CLASS_BIKE)
    {
        Some(d) => i64::from(d.rpx.abs()) / 2,
        None => i64::from(ci.width >> 1) / 2 + if ci.vtype == CLASS_BIKE { 3 } else { 4 },
    };
    let across = side * out;
    (
        cx + (fx * along + rx * across) * 4,
        cy + (fy * along + ry * across) * 4,
    )
}

/// A point near the door: `along` px from the hinge along the body
/// (`d.rpy / 2` longitudinal), `lat` px outside the body's edge on the
/// door side (AmiGTA1 `car_door_pos`).
pub fn door_pos(ci: &CarInfo, cx: i64, cy: i64, face: i32, along: i64, lat: i64) -> (i64, i64) {
    let (fx, fy) = (i64::from(sin(face)), -i64::from(cos(face)));
    let (rx, ry) = (i64::from(cos(face)), i64::from(sin(face)));
    let along = ci.doors.first().map_or(0, |d| i64::from(d.rpy) / 2) + along;
    let across = door_side(ci) * (i64::from(ci.width >> 1) / 2 + lat);
    (
        cx + (fx * along + rx * across) * 4,
        cy + (fy * along + ry * across) * 4,
    )
}

/// Is the point inside a car body (half length `hl`, half width `hw`, whole
/// px) grown by `margin` px?
#[allow(clippy::too_many_arguments)]
pub fn body_hit(
    cx: i64,
    cy: i64,
    face: i32,
    hl: i32,
    hw: i32,
    px: i64,
    py: i64,
    margin: i32,
) -> bool {
    let (fx, fy) = (i64::from(sin(face)), -i64::from(cos(face)));
    let (rx, ry) = (i64::from(cos(face)), i64::from(sin(face)));
    let (dx, dy) = ((px - cx) >> 16, (py - cy) >> 16);
    let along = ((dx * fx + dy * fy) >> 14).abs();
    let across = ((dx * rx + dy * ry) >> 14).abs();
    along <= i64::from(hl + margin) && across <= i64::from(hw + margin)
}

/// `a + (b - a) * t / n`, exactly as AmiGTA1 rounds it.
pub fn lerp_fp(a: i64, b: i64, t: i32, n: i32) -> i64 {
    if n <= 0 || t >= n {
        return b;
    }
    if t <= 0 {
        return a;
    }
    let (d, t, n) = (b - a, i64::from(t), i64::from(n));
    a + (d / n) * t + ((d % n) * t) / n
}

/// The short way round from `a` to `b`, `t` of `n` of the way.
pub fn lerp_angle(a: i32, b: i32, t: i32, n: i32) -> i32 {
    if n <= 0 || t >= n {
        return b & 255;
    }
    if t <= 0 {
        return a & 255;
    }
    let mut d = (b - a) & 255;
    if d > 128 {
        d -= 256;
    }
    (a + (d * t) / n) & 255
}

/// A car in the air off a ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Air {
    /// Height above the layer it left, 16.16 px.
    pub z: i64,
    pub vz: i64,
    /// Ticks of climb left.
    pub lift: i32,
    /// Distance flown, 16.16 px (for the log).
    pub flown: i64,
}

/// The player's car while he is in it or getting out.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Driven {
    pub veh: Veh,
    pub layer: i32,
    pub air: Option<Air>,
    /// Ticks since the door began to open on the way in; -1 when shut.
    pub door_tick: i32,
    /// The fleet serial it had before he got in, given back when he
    /// leaves it (0 for a car that was never in the fleet), and whether a
    /// mission had marked it.
    pub serial: u64,
    pub mission: bool,
    /// The police car's, ambulance's or fire engine's siren and lights
    /// (the original's `car+0x113`, AmiGTA1's `g_pl_siren`).
    pub siren: Siren,
    /// The special key held down in a car without a siren: the horn (the
    /// original's `car+0x12d`).
    pub horn: bool,
    /// A tank's turret, against its hull (0..256, 0 straight ahead), so it
    /// turns with the hull as he steers (owner, under DOSBox-X). The special
    /// key held with left or right turns it ([`TURRET_STEP`]).
    pub turret: i32,
    /// Remaining bloody tyre-mark drops after running over a ped or driving
    /// through blood.
    pub blood_tyres: i32,
    /// Car position (16.16) where the last bloody tyre mark was dropped.
    pub blood_x: i64,
    pub blood_y: i64,
}

/// The tank's turret turns this much a game frame (23.333 Hz) while the
/// special key and left or right are held: a turn in 32 frames, 1.37 s,
/// either way, starting and reversing at once; the hull does not steer
/// meanwhile. Measured in M6b under DOSBox-X (`tank_turret_rate.probe`:
/// six turns in 8.26 s).
pub const TURRET_STEP: i32 = 8;

/// The player's siren (AmiGTA1 `special_key`, from the original's
/// routine): the first press of the special key puts it on and it stays
/// on until he leaves the car; a press after that sounds it (the yelp)
/// for as long as the key is held, and letting go goes back to on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Siren {
    #[default]
    Off,
    /// The lights flash and the siren wails.
    On,
    /// Held: the yelp.
    Sounding,
}

/// The models with a siren: the police car, the ambulance and the fire
/// engine (AmiGTA1 `special_key`; their horn byte, 60 and over, is a
/// siren's).
pub fn has_siren(model_id: u8) -> bool {
    matches!(model_id, 4 | 5 | 0x2a)
}

/// The first of the two lighting deltas a siren car flashes, turn about
/// ten ticks each (AmiGTA1 `GTA_DELTA_LIGHT0`: the police car and the
/// ambulance carry them).
pub const DELTA_LIGHT0: u32 = 15;
/// Ticks each light shows.
pub const LIGHT_FLASH_TICKS: u32 = 10;

impl SimHash for Driven {
    fn sim_hash(&self, h: &mut StateHasher) {
        self.veh.sim_hash(h);
        h.i32(self.layer);
        h.i32(self.door_tick);
        h.bytes(&self.serial.to_le_bytes());
        h.bool(self.mission);
        h.u8(self.siren as u8);
        h.bool(self.horn);
        h.i32(self.turret);
        if self.blood_tyres > 0 {
            h.i32(self.blood_tyres);
            h.bytes(&self.blood_x.to_le_bytes());
            h.bytes(&self.blood_y.to_le_bytes());
        }
        match self.air {
            Some(a) => {
                h.bytes(&a.z.to_le_bytes());
                h.bytes(&a.vz.to_le_bytes());
                h.i32(a.lift);
                h.bytes(&a.flown.to_le_bytes());
            }
            None => h.u8(0),
        }
    }
}

impl Driven {
    /// One tick of driving: the physics, a take-off or the flight, the
    /// layer from the nose, then the walls and their damage. Lines for the
    /// run log go to `say`. Returns the layer of the water the car fell
    /// into, if a jump fell short over water.
    pub fn tick(
        &mut self,
        map: &SimMap,
        ci: &CarInfo,
        pedals: Pedals,
        dos_frame: bool,
        say: &mut impl FnMut(String),
    ) -> Option<i32> {
        let mut water = None;
        let v = &mut self.veh;
        let on_road = map.nav_ground((v.ox >> 21) as i32, (v.oy >> 21) as i32, self.layer) == 2;
        let (x0, y0, ox0, oy0, ang0) = (v.x, v.y, v.ox, v.oy, v.ang16);
        v.step(pedals, on_road, dos_frame);

        if self.air.is_none() {
            self.take_off(map, say);
        }
        if let Some(air) = self.air.as_mut() {
            let v = &self.veh;
            let base = i64::from(self.layer) << 21;
            let previous_z = base + air.z;
            air.z += air.vz;
            air.flown += (v.ox - ox0).abs() + (v.oy - oy0).abs();
            if air.lift > 0 {
                air.lift -= 1;
            } else {
                air.vz -= GRAVITY;
            }
            if air.z > Z_MAX {
                air.z = Z_MAX;
                air.vz = 0;
            }
            if air.vz <= 0 {
                let (bx, by) = ((v.ox >> 21) as i32, (v.oy >> 21) as i32);
                let z = base + air.z;
                for layer in (0..LAYERS).rev() {
                    let g = map.nav_ground(bx, by, layer);
                    if !ground::walkable(g) && g != ground::WATER {
                        continue;
                    }
                    let surface = if g == ground::WATER {
                        i64::from(layer) << 21
                    } else {
                        car_surface(map, v, layer)
                    };
                    if z > surface || previous_z < surface {
                        continue;
                    }
                    if g == ground::WATER {
                        say(format!("car: jump fell short at ({bx},{by})"));
                        say(format!("car: into the water at ({bx},{by}) layer {layer}"));
                        water = Some(layer);
                    } else {
                        say(format!(
                            "car: landed at ({bx},{by}) layer {layer} after {} px",
                            air.flown >> 16
                        ));
                        self.layer = layer;
                    }
                    self.air = None;
                    break;
                }
                if z < 0 && self.air.is_some() {
                    say(format!("car: jump fell short at ({bx},{by})"));
                    self.air = None;
                }
            }
        }

        if water.is_none() && self.air.is_none() {
            let v = &self.veh;
            let (nx0, ny0) = v.nose(ox0, oy0, ang0);
            let (nx1, ny1) = v.nose(v.ox, v.oy, v.ang16);
            let blk = |p: i64| (p >> 21) as i32;
            let nz = veh_layer(
                map,
                self.layer,
                blk(nx0),
                blk(ny0),
                blk(nx1),
                blk(ny1),
                nx1 - nx0,
                ny1 - ny0,
            );
            if nz != self.layer {
                say(format!(
                    "car: layer {} -> {nz} at ({},{})",
                    self.layer,
                    blk(v.ox),
                    blk(v.oy)
                ));
                self.layer = nz;
            }
            let hit = self.veh.wall(map, self.layer, x0, y0, ox0, oy0, ang0);
            // A wall costs the impact speed less a grace pixel, and dents
            // the panel that met it.
            let dmg = hit - 1;
            if dmg > 0 {
                let v = &mut self.veh;
                v.damage += dmg;
                let (hx, hy) = (v.ox + v.hit_vx * 4, v.oy + v.hit_vy * 4);
                v.dmg_bits |= 1 << panel_delta(ci, v.ox, v.oy, v.angle(), hx, hy);
                say(format!(
                    "car: wall hit at {hit} px/step - damage {}",
                    v.damage
                ));
            }
        }
        water
    }

    /// Leave the ground if the car is driving up a ramp, fast enough, into
    /// a block with nothing to drive on that is not more ramp.
    fn take_off(&mut self, map: &SimMap, say: &mut impl FnMut(String)) {
        let v = &self.veh;
        let (bx, by) = ((v.ox >> 21) as i32, (v.oy >> 21) as i32);
        let Some(up) = map.slope_up_dir(bx, by, self.layer) else {
            return;
        };
        const DX: [i32; 4] = [0, 1, 0, -1];
        const DY: [i32; 4] = [-1, 0, 1, 0];
        let q = ((up >> 6) & 3) as usize;
        let speed = (v.vx.abs().max(v.vy.abs()) >> 16) as i32;
        let going = (DX[q] > 0 && v.vx > 0)
            || (DX[q] < 0 && v.vx < 0)
            || (DY[q] > 0 && v.vy > 0)
            || (DY[q] < 0 && v.vy < 0);
        let (ax, ay) = (bx + DX[q], by + DY[q]);
        let solid =
            (self.layer..=self.layer + 1).any(|z| ground::walkable(map.nav_ground(ax, ay, z)));
        let ahead_ramp = map.slope_up_dir(ax, ay, self.layer).is_some();
        if going && !solid && !ahead_ramp && speed >= 4 {
            self.air = Some(Air {
                z: car_surface(map, v, self.layer) - (i64::from(self.layer) << 21),
                vz: LIFT,
                lift: speed * 2,
                flown: 0,
            });
            say(format!(
                "car: jump from ({bx},{by}) layer {} at {speed} px/step",
                self.layer
            ));
        }
    }

    /// Height of the car's base in 16.16 world pixels.
    pub fn z(&self, map: &SimMap) -> i64 {
        match self.air {
            Some(air) => (i64::from(self.layer) << 21) + air.z,
            None => car_surface(map, &self.veh, self.layer),
        }
    }
}

// Car sprites are level quads. Support the uphill end on the ramp even
// while the centre or one of the corners is over the adjoining tile.
fn car_surface(map: &SimMap, v: &Veh, layer: i32) -> i64 {
    body_surface(
        map,
        (v.ox, v.oy),
        v.angle(),
        (i64::from(v.len), i64::from(v.wid)),
        layer,
    )
}

/// Height (16.16) a level car body at `centre` facing `angle` (0..256)
/// rests at on `layer`: the highest ground under its centre and its
/// walkable corners. `half` is half its length and width, as `Veh`'s
/// `len` and `wid`. On a ramp the uphill end rests on the slope instead of
/// sinking into it.
pub fn body_surface(
    map: &SimMap,
    centre: (i64, i64),
    angle: i32,
    half: (i64, i64),
    layer: i32,
) -> i64 {
    body_height(map, centre, angle, half, layer, false)
}

/// `body_surface`, and with `crest` a corner past the top of the ramp
/// under the centre stands on the road the ramp climbs to, a layer up:
/// that block is not ground on the ramp's own layer.
fn body_height(
    map: &SimMap,
    centre: (i64, i64),
    angle: i32,
    half: (i64, i64),
    layer: i32,
    crest: bool,
) -> i64 {
    let height = |x: i64, y: i64, z: i32| i64::from(map.ground_z(x as i32, y as i32, z));
    let (s, c) = (i64::from(sin(angle)), i64::from(cos(angle)));
    let (ox, oy) = centre;
    let (cbx, cby) = ((ox >> 21) as i32, (oy >> 21) as i32);
    let crest = crest && map.slope_is_top(cbx, cby, layer);
    let mut highest = height(ox, oy, layer);
    for along in [-half.0, half.0] {
        for across in [-half.1, half.1] {
            // Q14 axes times half the dimensions, converted to 16.16.
            let x = ox + (s * along + c * across) * 2;
            let y = oy + (s * across - c * along) * 2;
            let (bx, by) = ((x >> 21) as i32, (y >> 21) as i32);
            if ground::walkable(map.nav_ground(bx, by, layer)) {
                highest = highest.max(height(x, y, layer));
            } else if crest
                && (bx, by) != (cbx, cby)
                && ground::walkable(map.nav_ground(bx, by, layer + 1))
            {
                highest = highest.max(height(x, y, layer + 1));
            }
        }
    }
    highest
}

/// Where a car of the style's `ci` at `(x, y)` facing `angle` is drawn on
/// `layer` (16.16): as `body_surface`, with the half dimensions `Veh`
/// takes, and resting on the road over a ramp's crest. For drawing only.
pub fn rest_height(
    map: &SimMap,
    ci: Option<&CarInfo>,
    x: i64,
    y: i64,
    angle: i32,
    layer: i32,
) -> i32 {
    let half = ci.map_or((8, 0), |ci| {
        (i64::from(ci.length >> 1).max(8), i64::from(ci.width >> 1))
    });
    body_height(map, (x, y), angle, half, layer, true) as i32
}

/// The get-out speed limit, for callers that want to say why.
pub fn too_fast_to_exit(v: &Veh) -> bool {
    v.exit_speed() >= EXIT_MAX_SPEED
}

/// Exit step `s`'s offsets from the hinge.
pub fn exit_offsets(s: i32) -> (i64, i64) {
    let s = s.clamp(0, EXIT_FRAMES - 1) as usize;
    (EXIT_ALONG[s], EXIT_LAT[s])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerps() {
        assert_eq!(lerp_fp(0, 100, 1, 3), 33);
        assert_eq!(lerp_fp(0, -100, 2, 3), -66);
        assert_eq!(lerp_fp(5, 9, 0, 4), 5);
        assert_eq!(lerp_fp(5, 9, 7, 4), 9);
        assert_eq!(lerp_angle(250, 6, 1, 2), 0);
        assert_eq!(lerp_angle(6, 250, 1, 2), 0);
        assert_eq!(lerp_angle(0, 128, 1, 2), 64);
    }

    #[test]
    fn angle_from_1024_maps_south_zero_anticlockwise_to_sim_headings() {
        assert_eq!(angle_from_1024(0), 128);
        assert_eq!(angle_from_1024(128), 96);
        assert_eq!(angle_from_1024(256), 64);
        assert_eq!(angle_from_1024(384), 32);
        assert_eq!(angle_from_1024(512), 0);
        assert_eq!(angle_from_1024(768), 192);
        assert_eq!(angle_from_1024(1024), 128);
        assert_eq!(angle_from_1024(-256), 192);
        assert_eq!(angle_from_1024(1280), 64);
    }

    #[test]
    fn parked_from_map_converts_startup_car_rotations() {
        use crate::map::WallTiles;
        use ppc_formats::cmp::{Cmp, CmpBuilder, StartupObject};
        let mut b = CmpBuilder::new(1);
        for (i, rot) in [(0i16, 0i16), (1, 128), (2, 256), (3, 512), (4, 768)] {
            b.object(StartupObject {
                x: (10 + i) * 64 + 32,
                y: 10 * 64 + 32,
                z: 255,
                kind: 0,
                remap: 128,
                rotation: rot,
                pitch: 0,
                roll: 0,
            });
        }
        let map = SimMap::new(Cmp::parse(&b.build()).unwrap(), WallTiles::NONE);
        let cars = vec![CarInfo {
            width: 30,
            length: 62,
            vert: 10,
            sprite: 0,
            weight: 0,
            max_speed: 30,
            min_speed: -10,
            accel: 0,
            braking: 0,
            grip: 0,
            handling: 0,
            hls_remaps: [[0; 3]; ppc_formats::style::CAR_REMAPS],
            remap8: [0; ppc_formats::style::CAR_REMAPS],
            vtype: 4,
            model: 0,
            turning: 0,
            damagable: 1,
            value: [0; 4],
            cx: 0,
            cy: 0,
            moment: 1360,
            mass: 10 << 16,
            thrust: 15 << 16,
            tyre_adhesion_x: 9175,
            tyre_adhesion_y: 60000,
            handbrake_friction: 30000,
            footbrake_friction: 0,
            front_brake_bias: 0,
            turn_ratio: 12,
            drive_wheel_offset: -25,
            steering_wheel_offset: 25,
            back_end_slide: 0,
            handbrake_slide: 0,
            convertible: 0,
            engine: 0,
            radio: 0,
            horn: 0,
            sound_function: 0,
            fast_change: 0,
            doors: Vec::new(),
        }];
        let parked = parked_from_map(&map, &cars);
        let faces: Vec<i32> = parked.iter().map(|p| p.face).collect();
        assert_eq!(faces, [128, 96, 64, 0, 192]);
    }
}
