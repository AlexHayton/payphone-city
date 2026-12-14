//! The simulation inside the app: paced by the wall clock, fed from the
//! keyboard, and drawn between ticks.
//!
//! The simulation itself never sees the clock (Principle 4): the [`Pacer`]
//! turns elapsed wall time into a whole number of `140/3 Hz` (`46.667 Hz`)
//! ticks, and the renderer interpolates `46.667 Hz` entities between the last
//! two ticks by the leftover fraction. Subsystems that step on the `23.333 Hz`
//! DOS game-frame beat (the player's car and the DOS camera) interpolate
//! linearly across their exact 2-tick window.

use crate::impact::{ImpactParticles, ImpactSprite};
use ppc_assets::Dataset;
use ppc_assets::level::Level;
use ppc_render::glam::Vec3;
use ppc_sim::clock::{SIM_HZ_F32, TICK_DEN, TICK_NUM_US, is_dos_frame};
use ppc_sim::input::{InputLog, TickInput};
use ppc_sim::map::{SimMap, WallTiles, ground};
use ppc_sim::traffic::roads::{Lamp, Light, heading_step};
use ppc_sim::view::{SimCamera, SimView, ZOOM_ONE};
use ppc_sim::world::{Doing, Start, World};

/// Most ticks run for one frame. A frame that took longer (a stall, a
/// debugger stop) drops the rest rather than paying it back, which would
/// make the next frame slower still.
pub const MAX_CATCHUP: u32 = 6;

/// Turns wall time into exact `140/3 Hz` (`46.667 Hz`) ticks with zero drift.
#[derive(Debug, Default)]
pub struct Pacer {
    /// Time owed to the simulation in `1 / TICK_DEN` microsecond units.
    /// One tick costs `TICK_NUM_US` (`3_000_000`) units (`3_000_000 / 140 µs`).
    owed: u64,
}

impl Pacer {
    /// Ticks to run after `elapsed_us` more microseconds of wall time.
    pub fn ticks(&mut self, elapsed_us: u64) -> u32 {
        let max_owed = TICK_NUM_US * u64::from(MAX_CATCHUP);
        let add = elapsed_us.saturating_mul(TICK_DEN);
        self.owed = self.owed.saturating_add(add).min(max_owed);
        let n = self.owed / TICK_NUM_US;
        self.owed -= n * TICK_NUM_US;
        n as u32
    }

    /// Return unused ticks to the accumulator (e.g. on an early break).
    pub fn refund(&mut self, ticks: u32) {
        self.owed = self.owed.saturating_add(u64::from(ticks) * TICK_NUM_US);
    }

    /// How far into the next tick wall time is, `0..1`: for interpolation.
    pub fn alpha(&self) -> f32 {
        (self.owed as f32 / TICK_NUM_US as f32).min(1.0)
    }
}

/// Something drawn between two ticks.
#[derive(Debug, Clone, Copy)]
pub struct Pose {
    /// Render pixels (64 to a block).
    pub pos: Vec3,
    /// Radians clockwise, for the sprite (the art faces south).
    pub draw_angle: f32,
    /// Render pixels per second, for the camera's lead.
    pub velocity: Vec3,
}

/// What to draw of the simulation this frame, and what the camera follows.
#[derive(Debug, Clone, Copy)]
pub struct Frame {
    /// The player and his ped sprite frame, unless he is hidden in a car.
    pub player: Option<(Pose, u16)>,
    /// The player's car: pose, car table record and colour remap.
    pub car: Option<(Pose, usize, u8)>,
    /// What the camera centres on: the player (or his car) as drawn, plus
    /// the simulation's lead.
    pub follow: Pose,
    /// The simulation's speed zoom between the last two ticks: 1.0 at rest.
    pub zoom: f32,
    /// The simulation's view now: half-extents in blocks. The camera shows
    /// no more than this.
    pub view: (i32, i32),
}

/// The short way round from `a` to `b`, in `ang16` units (16.16 of 256).
fn ang16_turn(a: i64, b: i64) -> i64 {
    let d = (b - a) & 0xFF_FFFF;
    if d > 0x80_0000 { d - 0x100_0000 } else { d }
}

/// The `23.333 Hz` DOS-frame state (driven car `(ox, oy, ang16)` and camera)
/// at a DOS frame, for exact 2-tick linear interpolation.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct DosSnapshot {
    car: Option<(i64, i64, i64)>,
    camera: SimCamera,
}

impl DosSnapshot {
    fn of(world: &World) -> Self {
        DosSnapshot {
            car: world
                .driven
                .as_ref()
                .map(|d| (d.veh.ox, d.veh.oy, d.veh.ang16)),
            camera: world.camera,
        }
    }
}

/// Positions (16.16, z included) and headings (256 steps) at a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Snapshot {
    player: ([i32; 3], i32),
    car: Option<([i32; 3], i32)>,
    camera: SimCamera,
}

impl Snapshot {
    fn of(world: &World) -> Self {
        Snapshot {
            camera: world.camera,
            player: (world.player_pos(), world.player.angle),
            car: world.driven.as_ref().map(|d| {
                let v = &d.veh;
                (
                    [v.ox as i32, v.oy as i32, d.z(&world.map) as i32],
                    v.angle(),
                )
            }),
        }
    }
}

/// Between `before` and `now`, `alpha` of the way, turning the short way.
fn between(before: ([i32; 3], i32), now: ([i32; 3], i32), alpha: f32) -> Pose {
    let b = Vec3::from(ppc_render::sprites::from_sim(before.0));
    let n = Vec3::from(ppc_render::sprites::from_sim(now.0));
    let turn = ((now.1 - before.1 + 128) & 255) - 128;
    let angle = before.1 as f32 + turn as f32 * alpha;
    Pose {
        pos: b.lerp(n, alpha),
        // The art faces south: draw half a turn round from the heading.
        draw_angle: (angle + 128.0) * std::f32::consts::TAU / 256.0,
        velocity: (n - b) * SIM_HZ_F32,
    }
}

/// Each traffic car's serial, position (16.16, with the height its body
/// rests at) and face.
fn traffic_poses(world: &World) -> Vec<(u64, ([i32; 3], i32))> {
    world
        .traffic
        .live()
        .map(|c| {
            let (x, y) = (c.x as i32, c.y as i32);
            (
                c.serial,
                (
                    [x, y, world.car_rest_z(c.model, c.x, c.y, c.face, c.layer)],
                    c.face,
                ),
            )
        })
        .collect()
}

/// Each ped slot's position (16.16, with the ground's height) and heading,
/// or `None` when nobody there is shown.
fn ped_poses(world: &World) -> Vec<Option<([i32; 3], i32)>> {
    world
        .peds
        .p
        .iter()
        .map(|p| {
            p.shown().then(|| {
                let (x, y) = (p.x as i32, p.y as i32);
                ([x, y, world.map.ground_z(x, y, p.layer)], p.angle)
            })
        })
        .collect()
}

/// A person to draw: pose between the last two ticks, sprite frame, the
/// GRY remap table he wears, and the fire's frame if he is alight.
#[derive(Debug, Clone, Copy)]
pub struct PedLook {
    pub slot: usize,
    pub pose: Pose,
    pub frame: u16,
    pub table: u8,
    pub burning: Option<usize>,
}

/// A fleet car to draw: its pose between the last two ticks, car table
/// record, colour remap (0 for its own colours), dents and fire.
#[derive(Debug, Clone, Copy)]
pub struct TrafficCar {
    pub serial: u64,
    pub pose: Pose,
    pub model: usize,
    pub remap: u8,
    pub deltas: u32,
    /// Ticks left before a burning write-off or wreck burns out; 0 when not alight.
    pub fuse: i32,
    pub wrecked: bool,
    /// True when actively driven (false for parked, abandoned, or wrecked cars).
    pub has_driver: bool,
    /// Horizontal velocity in world pixels per second (for render-only effects like splashes).
    pub vel_xy: [f32; 2],
    pub cop: u8,
    pub face: i32,
    pub layer: i32,
    pub x: i64,
    pub y: i64,
}

/// A running level.
pub struct Game {
    pub world: World,
    pacer: Pacer,
    /// Where things were before the last tick.
    prev: Snapshot,
    /// The fleet before the last tick: serial, position and face.
    prev_traffic: Vec<(u64, ([i32; 3], i32))>,
    /// The crowd before the last tick, by slot.
    prev_peds: Vec<Option<([i32; 3], i32)>>,
    /// Cosmetic impact particles, kept outside the authoritative simulation.
    impact_particles: ImpactParticles,
    /// The `23.333 Hz` DOS-frame state before and at the last DOS frame, for
    /// exact 2-tick interpolation of the driven car and camera.
    prev_dos: DosSnapshot,
    now_dos: DosSnapshot,
    /// Every tick's input since the level started.
    pub recording: InputLog,
    /// The city's traffic lights, found once.
    lamps: Vec<Lamp>,
    /// Overhead mast-arm gantries (Windy City only, deduplicated per crossing approach).
    windy_gantries: Vec<WindyGantry>,
}

/// One Windy City cantilever mast-arm gantry spanning an approach into a crossing.
#[derive(Debug, Clone, Copy)]
struct WindyGantry {
    lamp: Lamp,
    pos: [f32; 3],
    angle: f32,
    sprite_offset: usize,
}

/// Draw descriptor for a visible traffic light or overhead gantry.
#[derive(Debug, Clone, Copy)]
pub struct LampDraw {
    pub light: Light,
    pub pos: [f32; 3],
    pub angle: f32,
    pub sprite_offset: usize,
}

fn build_windy_gantries(lamps: &[Lamp], map: &SimMap) -> Vec<WindyGantry> {
    use std::collections::BTreeMap;

    let mut groups: BTreeMap<((i32, i32), i32), Vec<Lamp>> = BTreeMap::new();
    for &l in lamps {
        groups.entry((l.key, l.toward)).or_default().push(l);
    }

    groups
        .into_values()
        .map(|group| {
            let lamp = group
                .iter()
                .copied()
                .find(|l| {
                    let (dx, dy) = (l.road.0 - l.bx, l.road.1 - l.by);
                    let (tx, ty) = heading_step(l.toward);
                    dx * ty - dy * tx == 1
                })
                .unwrap_or(group[0]);

            let (dx, dy) = (lamp.road.0 - lamp.bx, lamp.road.1 - lamp.by);
            let (tx, ty) = heading_step(lamp.toward);
            let cw_pole = dx * ty - dy * tx == 1;
            let two_lane =
                map.nav_ground(lamp.road.0 + dx, lamp.road.1 + dy, lamp.z) == ground::ROAD;

            let pole_x = lamp.bx * 64 + 32 + dx * 32 + tx * 32;
            let pole_y = lamp.by * 64 + 32 + dy * 32 + ty * 32;
            let span_offset = if two_lane { 52.0 } else { 26.0 };

            let gz = map.ground_z(
                (lamp.road.0 * 32 + 16) << 16,
                (lamp.road.1 * 32 + 16) << 16,
                lamp.z,
            );
            let ground_z_px = ppc_render::sprites::from_sim([0, 0, gz])[2];

            let sprite_offset = match (two_lane, cw_pole) {
                (true, true) => 0,
                (true, false) => 4,
                (false, true) => 8,
                (false, false) => 12,
            };

            WindyGantry {
                lamp,
                pos: [
                    pole_x as f32 + dx as f32 * span_offset,
                    pole_y as f32 + dy as f32 * span_offset,
                    ground_z_px + 49.5,
                ],
                angle: ppc_render::sprites::sim_angle(lamp.toward),
                sprite_offset,
            }
        })
        .collect()
}

impl Game {
    /// The level's world, with the player at the section's `PLAYER`.
    pub fn new(level: &Level) -> Self {
        let start = Start::from_section(&level.files.mission).unwrap_or_else(|| {
            log::warn!(
                "section [{}] has no PLAYER; starting mid-map",
                level.files.section
            );
            Start {
                bx: 128,
                by: 128,
                angle: None,
            }
        });
        let walls = WallTiles::for_map(level.map.style_number, level.files.dataset == Dataset::Gta);
        let mut world = World::new(
            SimMap::new(level.map.clone(), walls),
            level.style.cars.clone(),
            SimView::GAME,
            start,
        );
        world.load_section(&level.files.mission);
        // The script makes the crates, as in GTA8.EXE: its loader only
        // keeps each POWERUP's numbers, and the script's POWERUP_ONs put
        // them out (docs/MISSION_VM.md). The ones the level declares for
        // its jobs, kill frenzies among them, stay away until a job asks.
        world.start_mission();
        for line in world.drain_log() {
            log::info!("{}", line.text);
        }
        let mut game = Game::of(world);
        if level.files.dataset == Dataset::WindyCity {
            game.windy_gantries = build_windy_gantries(&game.lamps, &game.world.map);
        }
        game
    }

    /// A running level from a world already made.
    pub(crate) fn of(world: World) -> Self {
        let dos = DosSnapshot::of(&world);
        Game {
            prev: Snapshot::of(&world),
            prev_traffic: traffic_poses(&world),
            prev_peds: ped_poses(&world),
            impact_particles: ImpactParticles::new(),
            lamps: world.traffic.lamps(&world.map),
            windy_gantries: Vec::new(),
            world,
            pacer: Pacer::default(),
            prev_dos: dos,
            now_dos: dos,
            recording: InputLog::default(),
        }
    }

    /// Whether this city uses overhead mast-arm gantries rather than corner posts.
    pub fn has_overhead_lamps(&self) -> bool {
        !self.windy_gantries.is_empty()
    }

    /// The traffic lights near the simulation's view (two blocks past it)
    /// and what each shows: the lamp, where it is drawn (map pixels),
    /// its heading, and its variant sprite offset.
    pub fn lamps(&self) -> Vec<LampDraw> {
        let w = &self.world;
        let view = w.view_now();
        let (cx, cy) = w.view_centre();
        let (cbx, cby) = ((cx >> 21) as i32, (cy >> 21) as i32);
        if !self.windy_gantries.is_empty() {
            return self
                .windy_gantries
                .iter()
                .filter(|g| {
                    (g.lamp.bx - cbx).abs() <= view.half_w + 3
                        && (g.lamp.by - cby).abs() <= view.half_h + 3
                })
                .map(|g| LampDraw {
                    light: w.traffic.lamp_light(&g.lamp),
                    pos: g.pos,
                    angle: g.angle,
                    sprite_offset: g.sprite_offset,
                })
                .collect();
        }
        self.lamps
            .iter()
            .filter(move |l| {
                (l.bx - cbx).abs() <= view.half_w + 2 && (l.by - cby).abs() <= view.half_h + 2
            })
            .map(move |l| {
                let (x, y) = l.pos();
                let z = w.map.ground_z(x, y, l.z);
                let pos = ppc_render::sprites::from_sim([x, y, z]);
                // The sprite's front is its lens: it faces the drivers
                // coming the other way (see `Pose::draw_angle`).
                let angle = ppc_render::sprites::sim_angle(l.toward);
                LampDraw {
                    light: w.traffic.lamp_light(l),
                    pos,
                    angle,
                    sprite_offset: 0,
                }
            })
            .collect()
    }

    /// Run the ticks due after `elapsed_us` of wall time, all with `input`.
    /// Returns how many ran.
    pub fn advance(&mut self, elapsed_us: u64, input: TickInput) -> u32 {
        let n = self.pacer.ticks(elapsed_us);
        for i in 0..n {
            self.prev = Snapshot::of(&self.world);
            self.prev_traffic = traffic_poses(&self.world);
            self.prev_peds = ped_poses(&self.world);
            let impact_before = ImpactParticles::snapshot(&self.world);
            let audio_start = self.world.pending_audio().len();
            self.recording.record(self.world.tick, input);
            self.world.step(input);
            let new_audio = self
                .world
                .pending_audio()
                .get(audio_start..)
                .unwrap_or_default();
            self.impact_particles
                .after_tick(&self.world, &impact_before, new_audio);
            let cur_dos = DosSnapshot::of(&self.world);
            if is_dos_frame(self.world.tick) {
                self.prev_dos = self.now_dos;
                self.now_dos = cur_dos;
            } else if let (Some(prev), Some(last), Some(cur)) =
                (self.prev_dos.car, self.now_dos.car, cur_dos.car)
            {
                // Pushed by traffic or eased off a wall on an off-beat tick:
                // shift both endpoints by the delta so interpolation stays smooth.
                let (dx, dy) = (cur.0 - last.0, cur.1 - last.1);
                let da = ang16_turn(last.2, cur.2);
                self.now_dos.car = Some(cur);
                self.prev_dos.car = Some((prev.0 + dx, prev.1 + dy, prev.2 + da));
            } else if cur_dos.car != self.now_dos.car {
                self.prev_dos.car = cur_dos.car;
                self.now_dos.car = cur_dos.car;
            }
            for line in self.world.drain_log() {
                log::debug!("[{}] {}", line.tick, line.text);
            }
            if self.world.completed_job.is_some() || self.world.chapter_result.is_some() {
                self.pacer.refund(n - i - 1);
                return i + 1;
            }
        }
        n
    }

    /// Visible impact particles interpolated between simulation ticks.
    pub(crate) fn impact_sprites(&self) -> Vec<ImpactSprite> {
        self.impact_particles.sprites(self.pacer.alpha())
    }

    /// Horizontal velocity of the player's driven car in world pixels per second
    /// (zero when on foot). Render-only helper for wet-road tyre splashes.
    pub fn player_car_vel_xy(&self) -> [f32; 2] {
        let (Some((prev_pos, _)), Some(d)) = (self.prev.car, self.world.driven.as_ref()) else {
            return [0.0, 0.0];
        };
        let p0 = ppc_render::sprites::from_sim(prev_pos);
        let p1 = ppc_render::sprites::from_sim([
            d.veh.ox as i32,
            d.veh.oy as i32,
            d.z(&self.world.map) as i32,
        ]);
        [(p1[0] - p0[0]) * SIM_HZ_F32, (p1[1] - p0[1]) * SIM_HZ_F32]
    }

    /// The fleet between the last two ticks. A car added this tick is drawn
    /// where it is.
    pub fn traffic(&self) -> Vec<TrafficCar> {
        let alpha = self.pacer.alpha();
        let now = traffic_poses(&self.world);
        self.world
            .traffic
            .live()
            .zip(now)
            .map(|(c, (serial, pose))| {
                let before = self
                    .prev_traffic
                    .iter()
                    .find(|p| p.0 == serial)
                    .map_or(pose, |p| p.1);
                let lights = if c.cop >= 2 || c.svc == 2 {
                    1 << (ppc_sim::cars::DELTA_LIGHT0
                        + (self.world.tick / ppc_sim::cars::LIGHT_FLASH_TICKS) % 2)
                } else {
                    0
                };
                let p0 = ppc_render::sprites::from_sim(before.0);
                let p1 = ppc_render::sprites::from_sim(pose.0);
                TrafficCar {
                    serial,
                    pose: between(before, pose, alpha),
                    model: c.model,
                    remap: (c.remap + 1).clamp(0, 255) as u8,
                    deltas: c.dmg_bits | lights,
                    fuse: if c.fuse > 0 { c.fuse } else { c.fire_ticks },
                    wrecked: c.wrecked,
                    has_driver: (!c.abandoned || c.driver) && !c.wrecked,
                    vel_xy: [(p1[0] - p0[0]) * SIM_HZ_F32, (p1[1] - p0[1]) * SIM_HZ_F32],
                    cop: c.cop,
                    face: c.face,
                    layer: c.layer,
                    x: c.x,
                    y: c.y,
                }
            })
            .collect()
    }

    /// The crowd between the last two ticks. Somebody new in a slot (a
    /// spawn, or a jump no walk makes in a tick) is drawn where he is.
    pub fn peds(&self) -> Vec<PedLook> {
        const JUMP: i32 = 8 << 16;
        let alpha = self.pacer.alpha();
        let now = ped_poses(&self.world);
        self.world
            .peds
            .p
            .iter()
            .zip(now)
            .enumerate()
            .filter_map(|(i, (p, pose))| {
                let pose = pose?;
                let before = self
                    .prev_peds
                    .get(i)
                    .copied()
                    .flatten()
                    .filter(|b| {
                        (b.0[0] - pose.0[0]).abs() < JUMP && (b.0[1] - pose.0[1]).abs() < JUMP
                    })
                    .unwrap_or(pose);
                Some(PedLook {
                    slot: i,
                    pose: between(before, pose, alpha),
                    frame: p.sprite_frame(),
                    table: p.remap.clamp(0, 255) as u8,
                    burning: (p.burn > 0).then_some(p.burn_frame.max(0) as usize),
                })
            })
            .collect()
    }

    /// The player and his car between the last two ticks.
    pub fn frame(&self) -> Frame {
        let alpha = self.pacer.alpha();
        // Progress through the 2-tick `23.333 Hz` DOS-frame window (`0..1`).
        let sub_tick = u32::from(!is_dos_frame(self.world.tick));
        let alpha_dos = (sub_tick as f32 + alpha) * 0.5;
        let now = Snapshot::of(&self.world);
        let player = between(self.prev.player, now.player, alpha);
        let car = now.car.map(|c| {
            // Just got in: no previous car pose to come from.
            let before = self.prev.car.unwrap_or(c);
            let d = self
                .world
                .driven
                .as_ref()
                .map(|d| (d.veh.model, d.veh.remap.unwrap_or(0)));
            let (model, remap) = d.unwrap_or_default();
            // Height between ticks; place, heading and velocity linearly across
            // the 2-tick `23.333 Hz` DOS-frame window.
            let mut pose = between(before, c, alpha);
            if let Some(cur) = self.now_dos.car {
                let prev = self.prev_dos.car.unwrap_or(cur);
                let (vx, vy) = (cur.0 - prev.0, cur.1 - prev.1);
                if vx.abs().max(vy.abs()) <= 64 << 16 {
                    let turn = ang16_turn(prev.2, cur.2) as f64;
                    let k = f64::from(alpha_dos);
                    let at = |v: f64| (v / 65536.0) as f32 * ppc_render::sprites::SIM_SCALE;
                    pose.pos.x = at(prev.0 as f64 + vx as f64 * k);
                    pose.pos.y = at(prev.1 as f64 + vy as f64 * k);
                    let angle = (prev.2 as f64 + turn * k) / 65536.0;
                    pose.draw_angle = (angle as f32 + 128.0) * std::f32::consts::TAU / 256.0;
                    let dos_hz = SIM_HZ_F32 * 0.5;
                    pose.velocity = Vec3::new(at(vx as f64) * dos_hz, at(vy as f64) * dos_hz, 0.0);
                }
            }
            (pose, model, remap)
        });
        // A rider on his bike, or a driver seen in a convertible, sits at
        // the car's origin in the simulation: drawn with the car, on its
        // clock, or he trails the seat by up to a step (and stays on the
        // ground under a jump).
        let player = match (self.world.doing, car) {
            (Doing::Driving, Some((pose, _, _))) => pose,
            _ => player,
        };
        // The view's lead and zoom step on the DOS frame: interpolate across 2 ticks.
        let (was, cam) = (self.prev_dos.camera, self.now_dos.camera);
        let lerp = |a: i64, b: i64| a as f32 + (b - a) as f32 * alpha_dos;
        let lead = Vec3::new(
            lerp(was.lead.0, cam.lead.0) / 65536.0 * ppc_render::sprites::SIM_SCALE,
            lerp(was.lead.1, cam.lead.1) / 65536.0 * ppc_render::sprites::SIM_SCALE,
            0.0,
        );
        let mut follow = car.map_or(player, |c| c.0);
        follow.pos += lead;
        let view = self.world.view_now();
        Frame {
            player: self.world.player_frame().map(|f| (player, f)),
            car,
            follow,
            zoom: lerp(i64::from(was.zoom), i64::from(cam.zoom)) / ZOOM_ONE as f32,
            view: (view.half_w, view.half_h),
        }
    }

    /// The height of the lowest ground anything stands on (map pixels): the
    /// camera's cap is measured there.
    pub fn floor_z(&self) -> f32 {
        self.world.map.floor_layer() as f32 * ppc_render::city_mesh::BLOCK_PX as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppc_formats::cmp::{Block, Cmp, CmpBuilder};
    use ppc_formats::style::{CarDoor, CarInfo};
    use ppc_sim::input::Buttons;

    /// A saloon like the style's model 0, enough to drive.
    fn saloon() -> CarInfo {
        CarInfo {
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
            hls_remaps: [[0; 3]; 12],
            remap8: [0; 12],
            vtype: 4,
            model: 0,
            turning: 0,
            damagable: 1,
            value: [0; 4],
            cx: 0,
            cy: -5,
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
            doors: vec![CarDoor {
                rpy: -6,
                rpx: 0,
                object: 0,
                delta: 6,
            }],
        }
    }

    /// A long straight road running south, and the player in `car` at its
    /// top, facing down it.
    fn south_road(car: CarInfo) -> World {
        let mut b = CmpBuilder::new(1);
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        let road = Block {
            type_map: 0x20,
            ..Block::default()
        };
        for x in 10..14u8 {
            for y in 5..250u8 {
                b.set(x, y, 1, floor).set(x, y, 2, road);
            }
        }
        let cmp = Cmp::parse(&b.build()).unwrap();
        let start = Start {
            bx: 12,
            by: 8,
            angle: Some(128),
        };
        let mut world = World::new(
            SimMap::new(cmp, WallTiles::gta(1)),
            vec![car],
            SimView::GAME,
            start,
        );
        world.put_in_car(0, 12, 8, 128);
        world
    }

    #[test]
    fn mission_completion_checkpoint_keeps_the_reward_once() {
        let section = ppc_formats::mission::parse(b"[1]\nTest, 22, nyc.cmp, 0,\n1 1\n1 1 (12,8,4) TRIGGER 100 4\n-1\n0 DONOWT 0 0 0 0 0\n100 MISSION_END 0 101 101 0 250\n101 DONOWT 0 0 0 0 0\n-1\n").unwrap();
        let mut world = south_road(saloon());
        world.load_section(&section[0]);
        world.start_mission();
        let idle = TickInput::new(Buttons::NONE);
        for _ in 0..100 {
            world.step(idle);
            if world.completed_job.is_some() {
                break;
            }
        }
        assert_eq!(world.completed_job.take(), Some(100));
        assert_eq!(world.score.score, 500);
        let saved = world.checkpoint().unwrap();
        let mut restored = south_road(saloon());
        restored.load_section(&section[0]);
        restored.restore_checkpoint(&saved).unwrap();
        for _ in 0..150 {
            world.step(idle);
            restored.step(idle);
            assert_eq!(world.hash(), restored.hash());
            assert!(restored.completed_job.is_none());
        }
        assert_eq!(restored.score.score, 500);
    }

    #[test]
    fn driving_checkpoint_replays_the_same_future_ticks() {
        let mut live = south_road(saloon());
        let up = TickInput::new(Buttons::UP);
        for _ in 0..113 {
            live.step(up);
        }
        let bytes = live.checkpoint().unwrap();
        let mut loaded = south_road(saloon());
        loaded.restore_checkpoint(&bytes).unwrap();
        assert_eq!(live.hash(), loaded.hash());
        for n in 0..240 {
            let input = if n % 13 < 5 {
                TickInput::new(Buttons::LEFT)
            } else {
                up
            };
            live.step(input);
            loaded.step(input);
            assert_eq!(live.hash(), loaded.hash(), "tick {n}");
        }
    }

    /// The driven car's drawn y on every frame of a 60 Hz display, the old
    /// way (between ticks) and with 2-tick DOS-frame interpolation, while it
    /// drives south down a long straight road at speed.
    fn drawn_ys() -> (Vec<f32>, Vec<f32>) {
        let mut game = Game::of(south_road(saloon()));
        let up = TickInput::new(Buttons::UP);
        // Up to speed first.
        for _ in 0..150 {
            game.advance(21_429, up);
        }
        let (mut old, mut new) = (Vec::new(), Vec::new());
        for _ in 0..120 {
            game.advance(16_667, up);
            let alpha = game.pacer.alpha();
            let now = Snapshot::of(&game.world);
            old.push(
                between(game.prev.car.unwrap(), now.car.unwrap(), alpha)
                    .pos
                    .y,
            );
            new.push(game.frame().car.unwrap().0.pos.y);
        }
        (old, new)
    }

    /// Smallest and largest move from one frame to the next.
    fn steps(ys: &[f32]) -> (f32, f32) {
        let d: Vec<f32> = ys.windows(2).map(|w| w[1] - w[0]).collect();
        let lo = d.iter().copied().fold(f32::MAX, f32::min);
        let hi = d.iter().copied().fold(f32::MIN, f32::max);
        (lo, hi)
    }

    #[test]
    fn the_car_moves_on_every_frame() {
        let (old, new) = drawn_ys();
        let (lo, hi) = steps(&old);
        // Between ticks it stood still on some frames: the stutter.
        assert!(lo < 0.05 * hi, "between ticks: {lo} .. {hi}");
        let (lo, hi) = steps(&new);
        assert!(lo > 0.0, "it never stops");
        assert!(lo > 0.9 * hi, "on the physics clock, even: {lo} .. {hi}");
    }

    /// A bike: the saloon, narrow, in the bike class.
    fn bike() -> CarInfo {
        CarInfo {
            width: 12,
            length: 40,
            vtype: ppc_sim::vehicle::CLASS_BIKE,
            ..saloon()
        }
    }

    /// Reported from play: riding a bike, the rider trailed the seat by a
    /// frame. He was drawn between ticks and the bike on its physics clock.
    #[test]
    fn the_rider_sits_on_his_bike_on_every_frame() {
        let mut game = Game::of(south_road(bike()));
        let up = TickInput::new(Buttons::UP);
        let mut worst_between = 0.0f32;
        for i in 0..270 {
            game.advance(16_667, up);
            if i < 150 {
                // Up to speed first.
                continue;
            }
            let f = game.frame();
            let ((rider, sprite), (car, _, _)) = (f.player.unwrap(), f.car.unwrap());
            assert_eq!(sprite, ppc_sim::cars::BIKE_SIT);
            assert_eq!(rider.pos, car.pos, "frame {i}");
            assert_eq!(rider.draw_angle, car.draw_angle, "frame {i}");
            // How far off the seat he was drawn the old way.
            let old = between(
                game.prev.player,
                Snapshot::of(&game.world).player,
                game.pacer.alpha(),
            );
            worst_between = worst_between.max(old.pos.distance(car.pos));
        }
        // The old way was off the seat: the test would have caught it.
        assert!(worst_between > 0.5, "between ticks, off by {worst_between}");
    }

    /// On a street (layer 2) the default camera fits the simulation's view
    /// at 21:9 measured on layer 1, at rest and at full speed, so the cap
    /// only bites when the player zooms out or climbs.
    #[test]
    fn the_default_camera_fits_the_view() {
        use ppc_render::camera::{FollowCamera, MAX_ASPECT, max_depth};
        let block = ppc_render::city_mesh::BLOCK_PX as f32;
        for zoom in [ZOOM_ONE, ppc_sim::view::ZOOM_MAX] {
            let v = SimView::GAME.at(zoom);
            let cap = block + max_depth(v.half_w, v.half_h, MAX_ASPECT);
            let eye = 2.0 * block + FollowCamera::DEFAULT_HEIGHT * zoom as f32 / ZOOM_ONE as f32;
            assert!(eye <= cap, "zoom {zoom}: eye {eye} over the cap {cap}");
        }
    }

    #[test]
    fn pacer() {
        let mut p = Pacer::default();
        assert_eq!(p.ticks(10_714), 0);
        assert!((p.alpha() - 0.5).abs() < 1e-3);
        assert_eq!(p.ticks(10_715), 1);
        assert_eq!(p.ticks(45_000), 2);
        // 3 seconds is exactly 140 ticks with zero drift.
        let mut exact = Pacer::default();
        let total: u32 = (0..300).map(|_| exact.ticks(10_000)).sum();
        assert_eq!(total, 140);
        assert_eq!(exact.alpha(), 0.0);
        // A long stall pays at most MAX_CATCHUP ticks.
        assert_eq!(p.ticks(10_000_000), MAX_CATCHUP);
        assert_eq!(p.ticks(0), 0);
    }

    #[test]
    fn windy_gantries_deduplicate_per_approach_and_align_pole_corner() {
        let mut b = CmpBuilder::new(1);
        let road = Block {
            type_map: 0x20,
            ..Block::default()
        };
        let pav = Block {
            type_map: 0x30,
            ..Block::default()
        };
        let floor = Block {
            faces: [0, 0, 0, 0, 1],
            ..Block::default()
        };
        // 2x2 junction (20..21, 20..21), two-lane N approach (20..21, 19), 1-lane W approach (19, 20..21)
        for y in 18..=22u8 {
            for x in 18..=22u8 {
                b.set(x, y, 2, floor);
                let is_road = (20..=21).contains(&x) || (20..=21).contains(&y);
                let mut blk = if is_road { road } else { pav };
                if is_road {
                    if (20..=21).contains(&x) {
                        blk.type_map |= 0x03; // N|S
                    }
                    if (20..=21).contains(&y) {
                        blk.type_map |= 0x0C; // E|W
                    }
                }
                b.set(x, y, 3, blk);
            }
        }
        let cmp = Cmp::parse(&b.build()).unwrap();
        let map = SimMap::new(cmp, WallTiles::NONE);
        let lamps = vec![
            // Two corners for N approach into crossing (20,20): NW CW pole + NE CCW pole
            Lamp {
                bx: 19,
                by: 19,
                z: 3,
                road: (20, 19),
                along_x: false,
                toward: 128,
                key: (20, 20),
            },
            Lamp {
                bx: 22,
                by: 19,
                z: 3,
                road: (21, 19),
                along_x: false,
                toward: 128,
                key: (20, 20),
            },
            // Only CCW corner for E approach into crossing (20,20): SE corner
            Lamp {
                bx: 22,
                by: 22,
                z: 3,
                road: (22, 21),
                along_x: true,
                toward: 192,
                key: (20, 20),
            },
        ];
        let gantries = build_windy_gantries(&lamps, &map);
        assert_eq!(gantries.len(), 2, "one gantry per crossing approach");

        // N approach picks CW NW pole (two_lane=true, cw_pole=true -> sprite_offset 0)
        let n_g = gantries.iter().find(|g| g.lamp.toward == 128).unwrap();
        assert_eq!(n_g.sprite_offset, 0);
        // NW pole corner sits at (x=20*64=1280, y=20*64=1280); dx=+1 shifts center +52px across road
        assert_eq!(n_g.pos, [1280.0 + 52.0, 1280.0, 192.0 + 49.5]);

        // E approach falls back to CCW SE pole (two_lane=true, cw_pole=false -> sprite_offset 4)
        let e_g = gantries.iter().find(|g| g.lamp.toward == 192).unwrap();
        assert_eq!(e_g.sprite_offset, 4);
        assert_eq!(e_g.pos, [1408.0, 1408.0 - 52.0, 192.0 + 49.5]);
    }
}
